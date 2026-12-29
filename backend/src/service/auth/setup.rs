use super::{
    AuthError, AuthService, LOGIN_WINDOW, SetupInput, SetupOutcome, validate_registration,
};
use crate::repo::{self, audit::AuditEntry};

async fn setup_replay<'e>(
    request: Option<&repo::idempotency::Request>,
    executor: impl sqlx::PgExecutor<'e>,
) -> Result<Option<SetupOutcome>, AuthError> {
    let Some(request) = request else {
        return Ok(None);
    };
    request
        .replay(executor)
        .await?
        .map(serde_json::from_value)
        .transpose()
        .map_err(|error| AuthError::Internal(error.to_string()))
}

impl AuthService {
    /// 站点初始化状态。
    ///
    /// # Errors
    /// 数据库错误。
    pub async fn setup_status(&self) -> Result<repo::bootstrap::BootstrapStatus, AuthError> {
        Ok(repo::bootstrap::status(self.repo.pool()).await?)
    }

    /// Start the one-time token task only for a site that still needs setup.
    ///
    /// # Errors
    /// A database failure must never be treated as an uninitialized site.
    pub async fn start_bootstrap_rotation(
        &self,
    ) -> Result<Option<tokio::task::JoinHandle<()>>, AuthError> {
        if self.setup_status().await?.setup_completed {
            if let Err(error) = self.bootstrap.complete() {
                tracing::error!(%error, "could not remove stale bootstrap token");
            }
            return Ok(None);
        }
        Ok(Some(crate::auth::bootstrap::spawn_rotation(
            self.bootstrap.clone(),
        )))
    }

    /// Create the single root account and commit a replayable setup response atomically.
    pub(crate) async fn setup(
        &self,
        input: SetupInput<'_>,
        request: Option<&repo::idempotency::Request>,
        ip: Option<String>,
        request_id: Option<String>,
    ) -> Result<SetupOutcome, AuthError> {
        let SetupInput {
            token,
            username,
            email,
            password,
        } = input;
        if self.setup_status().await?.setup_completed {
            return setup_replay(request, self.repo.pool())
                .await?
                .ok_or(AuthError::AlreadyInitialised);
        }

        let fail_key = format!("bootstrap:invalid:{}", ip.as_deref().unwrap_or("unknown"));
        self.check_attempt_limit(&fail_key, 10).await?;
        if !self.bootstrap.verify(token) {
            // A successful concurrent request may have invalidated this token after our first read.
            if self.setup_status().await?.setup_completed {
                return setup_replay(request, self.repo.pool())
                    .await?
                    .ok_or(AuthError::AlreadyInitialised);
            }
            self.kv.incr_by(&fail_key, 1, LOGIN_WINDOW).await?;
            return Err(AuthError::InvalidBootstrapToken);
        }
        self.kv.del(&fail_key).await?;

        validate_registration(username, email, password)?;
        let mut tx = self
            .repo
            .pool()
            .begin()
            .await
            .map_err(|error| AuthError::Internal(error.to_string()))?;
        if repo::bootstrap::lock_status(&mut tx).await? {
            return setup_replay(request, &mut *tx)
                .await?
                .ok_or(AuthError::SetupRace);
        }
        let password_hash = self.hash_password(password).await?;
        // A manually reset setup starts a new bootstrap, even with a reused key.
        repo::idempotency::clear_setup(&mut tx).await?;
        if let Some(request) = request {
            request.claim(&mut tx).await?;
        }

        // 先建用户再翻状态：翻状态需要 completed_by，而它引用用户 id
        let user_id =
            repo::users::insert_user(&mut tx, username, email, &password_hash, username, "root")
                .await?;
        // 引导创建的 root 是内置管理员，拥有全部内容权限。
        repo::users::make_admin(&mut tx, user_id).await?;
        // 引导创建的 root 不走公开注册，邮箱视为已验证，避免后台误报「未验证」。
        repo::factors::mark_email_verified(&mut tx, user_id).await?;

        let flipped = repo::bootstrap::try_complete(&mut tx, user_id).await?;
        if !flipped {
            // 有人在我们读取状态之后抢先完成了初始化
            return Err(AuthError::SetupRace);
        }

        // 审计与业务同事务：这里失败会让整笔初始化回滚
        repo::audit::append(
            &mut tx,
            AuditEntry {
                actor_id: None, // 此刻 root 刚创建，但语义上这是"运维通过 bootstrap 完成"
                action: "bootstrap.completed",
                target_type: "user",
                target_id: Some(user_id.to_string()),
                before: None,
                after: Some(serde_json::json!({
                    "setup_completed": true,
                    "root_username": username,
                })),
                ip,
                request_id,
            },
        )
        .await?;

        let outcome = SetupOutcome {
            user_id,
            username: username.to_owned(),
            group: "root".to_owned(),
        };
        if let Some(request) = request {
            let response = serde_json::to_value(&outcome)
                .map_err(|error| AuthError::Internal(error.to_string()))?;
            request.finish(&mut tx, &response).await?;
        }

        tx.commit()
            .await
            .map_err(|e| AuthError::Internal(e.to_string()))?;

        // 初始化完成：令牌永久失效、文件删除、轮转停止
        if let Err(error) = self.bootstrap.complete() {
            // 删除文件失败不影响正确性（completed 标志已置位），但必须留痕
            tracing::error!(error = %error, "failed to remove bootstrap token file");
        }

        tracing::info!(%user_id, username, "bootstrap completed");
        Ok(outcome)
    }
}
