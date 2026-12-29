//! 初始化引导（bootstrap）的一次性令牌。
//!
//! 规格书 §9 的语义，逐条落到实现：
//!
//! | 要求 | 实现 |
//! |---|---|
//! | 32 字节 CSPRNG，Base32 编码 | [`BootstrapTokenStore::generate`] |
//! | 每 300 秒轮转一次，**旧值立即失效** | [`BootstrapTokenStore::verify`] 按单调时钟判断是否仍在同一轮 |
//! | 用**单调时钟**，避免时钟回拨被绕过 | 用 `std::time::Instant` 而不是 `SystemTime` |
//! | 写入 `$BOOTSTRAP_TOKEN_FILE`，权限 `0600`，**原子写入** | [`write_token_file`] |
//! | 同时打印到 stdout（可关闭） | [`BootstrapTokenStore::announce`] |
//! | 初始化完成后删文件、停止轮转、`/setup` 永久 410 | [`BootstrapTokenStore::complete`] |
//!
//! # 为什么"通过 env 读取动态 token"做不到
//!
//! 需求方最初的描述是"轮转后通过读取环境变量查看"。进程启动后**无法从外部修改它自己的
//! 环境变量**，所以这在技术上讲不通。因此改为三者并存：文件（供 `blogctl` 与运维读取）、
//! stdout（供首次启动时人工获取）、以及 `blogctl bootstrap-token show`。
//! `env` 只承载**文件路径**与轮转周期，不承载 token 本身。

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::codec;

/// 令牌原始字节数（规格书要求 32 字节 CSPRNG）。
pub const TOKEN_BYTES: usize = 32;

/// 轮转周期默认值（规格书要求 300 秒）。
pub const DEFAULT_ROTATE_SECS: u64 = 300;

/// bootstrap token 相关错误。
#[derive(Debug, thiserror::Error)]
pub enum BootstrapError {
    /// No more tokens may be issued after initial setup.
    #[error("bootstrap has already completed")]
    Completed,
    /// 写 token 文件失败。
    #[error("failed to write bootstrap token file: {0}")]
    WriteFile(String),
    /// 令牌文件路径没有父目录，无法创建。
    #[error("bootstrap token path has no parent directory: {0}")]
    NoParent(String),
}

/// 一轮令牌。
#[derive(Debug, Clone)]
struct Round {
    token: String,
    /// 本轮开始时刻。用 `Instant`（单调）而不是 `SystemTime`，
    /// 否则把系统时间往回拨就能让"上一轮的旧 token"重新变成有效值。
    started_at: Instant,
}

/// bootstrap token 存储。
pub struct BootstrapTokenStore {
    rounds: RwLock<Option<Round>>,
    rotate_every: Duration,
    token_file: PathBuf,
    log_token: bool,
    /// 初始化是否已完成。完成后令牌永久失效（`/setup` 返回 410）。
    completed: AtomicBool,
}

impl std::fmt::Debug for BootstrapTokenStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // 绝不打印令牌本身
        f.debug_struct("BootstrapTokenStore")
            .field("rotate_every", &self.rotate_every)
            .field("token_file", &self.token_file)
            .field("log_token", &self.log_token)
            .field("completed", &self.completed.load(Ordering::Relaxed))
            .field(
                "has_active_round",
                &self.rounds.read().is_ok_and(|r| r.is_some()),
            )
            .finish()
    }
}

impl BootstrapTokenStore {
    /// 新建（尚未生成令牌）。
    #[must_use]
    pub fn new(token_file: PathBuf, rotate_every: Duration, log_token: bool) -> Self {
        Self {
            rounds: RwLock::new(None),
            rotate_every,
            token_file,
            log_token,
            completed: AtomicBool::new(false),
        }
    }

    /// 令牌文件路径。
    #[must_use]
    pub fn token_file(&self) -> &Path {
        &self.token_file
    }

    /// 轮转周期。
    #[must_use]
    pub const fn rotate_every(&self) -> Duration {
        self.rotate_every
    }

    /// 初始化是否已完成。
    #[must_use]
    pub fn is_completed(&self) -> bool {
        self.completed.load(Ordering::SeqCst)
    }

    /// 轮转一次：生成新令牌、原子写入文件、按配置打印到 stdout。
    ///
    /// 旧令牌**立即失效**——因为只保留"当前轮"，不保留历史。
    ///
    /// # Errors
    /// 写文件失败时返回错误。注意：**写文件失败不应导致启动失败**，
    /// 调用方应当记录 ERROR 并继续（否则运维连服务都起不来，更拿不到令牌）。
    pub fn rotate(&self) -> Result<String, BootstrapError> {
        // Serialize the file change with complete(). A late tick must not recreate
        // the token after the setup transaction has removed it.
        let mut guard = self.rounds.write().map_err(|_| {
            BootstrapError::WriteFile("bootstrap token lock is unavailable".to_owned())
        })?;
        if self.is_completed() {
            return Err(BootstrapError::Completed);
        }
        let token = Self::generate();
        let round = Round {
            token: token.clone(),
            started_at: Instant::now(),
        };

        write_token_file(&self.token_file, &token)?;

        *guard = Some(round);

        Ok(token)
    }

    /// 把当前令牌打印到 stdout。
    ///
    /// 这是**一次性机器可读输出**，不是日志，因此不受"禁止 println! 打日志"的约束；
    /// 但仍走 `stdout` 的显式写入，避免与日志混在一起。
    pub fn announce(&self) {
        if !self.log_token {
            return;
        }
        let Some(token) = self.current() else {
            return;
        };

        let mut stdout = std::io::stdout();
        // 忽略写失败：stdout 被关闭（如 `| head`）不应让启动失败
        let _ = writeln!(
            stdout,
            "bootstrap token (valid for {}s, file={}): {token}",
            self.rotate_every.as_secs(),
            self.token_file.display()
        );
        let _ = stdout.flush();
    }

    /// 取当前**有效**的令牌。
    ///
    /// 若本轮已超过轮转周期，返回 `None` —— 这是防御性设计：
    /// 即使后台轮转任务被拖慢或卡住，超期令牌也不会继续被接受。
    #[must_use]
    pub fn current(&self) -> Option<String> {
        if self.is_completed() {
            return None;
        }
        let guard = self.rounds.read().ok()?;
        let round = guard.as_ref()?;
        if round.started_at.elapsed() >= self.rotate_every {
            return None;
        }
        Some(round.token.clone())
    }

    /// 校验一个候选令牌。
    ///
    /// 用常量时间比较，且超期/已完成一律返回 `false`。
    #[must_use]
    pub fn verify(&self, candidate: &str) -> bool {
        match self.current() {
            Some(token) => codec::constant_time_eq(token.as_bytes(), candidate.as_bytes()),
            None => false,
        }
    }

    /// 标记初始化完成：令牌永久失效、删除令牌文件。
    ///
    /// 调用后 [`Self::verify`] 恒为 `false`，`/setup` 应当永久返回 410 Gone。
    ///
    /// # Errors
    /// 删除文件失败时返回错误；但即使删除失败，内存中的令牌也已经失效
    /// （`completed` 标志优先），不会出现"已初始化但旧令牌还能用"的窗口。
    pub fn complete(&self) -> Result<(), BootstrapError> {
        // 先置标志，再删文件：顺序反过来的话，删除成功与标志置位之间
        // 存在一个"文件已删但令牌仍有效"的窗口。
        self.completed.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.rounds.write() {
            *guard = None;
        }

        match std::fs::remove_file(&self.token_file) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(BootstrapError::WriteFile(error.to_string())),
        }
    }

    /// 生成一个新令牌（32 字节 → Base32，52 个字符）。
    #[must_use]
    pub fn generate() -> String {
        let bytes = codec::random_bytes::<TOKEN_BYTES>();
        codec::to_base32(&bytes)
    }
}

/// 原子写入令牌文件，权限 `0600`。
///
/// 原子性靠"写临时文件 + rename"实现：`rename` 在同一文件系统内是原子的，
/// 因此读者永远不会看到写了一半的令牌。
///
/// # Errors
/// 目录创建或写入失败时返回错误。
pub fn write_token_file(path: &Path, token: &str) -> Result<(), BootstrapError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| BootstrapError::NoParent(path.display().to_string()))?;

    std::fs::create_dir_all(parent)
        .map_err(|e| BootstrapError::WriteFile(format!("create_dir_all: {e}")))?;

    // 临时文件名带上进程 id，避免多个实例（多实例部署）互相覆盖临时文件
    let temp_path = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().map_or_else(
            || "bootstrap-token".into(),
            |n| n.to_string_lossy().into_owned()
        ),
        std::process::id()
    ));

    {
        let mut file = std::fs::File::create(&temp_path)
            .map_err(|e| BootstrapError::WriteFile(format!("create: {e}")))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            // 先设权限再写内容：反过来会有一个"内容已写入但权限还很宽"的窗口
            file.set_permissions(std::fs::Permissions::from_mode(0o600))
                .map_err(|e| BootstrapError::WriteFile(format!("chmod: {e}")))?;
        }

        file.write_all(token.as_bytes())
            .map_err(|e| BootstrapError::WriteFile(format!("write: {e}")))?;
        file.write_all(b"\n")
            .map_err(|e| BootstrapError::WriteFile(format!("write: {e}")))?;
        file.sync_all()
            .map_err(|e| BootstrapError::WriteFile(format!("fsync: {e}")))?;
    }

    std::fs::rename(&temp_path, path).map_err(|e| {
        let _ = std::fs::remove_file(&temp_path);
        BootstrapError::WriteFile(format!("rename: {e}"))
    })
}

/// 读取令牌文件里的当前值（供 `blogctl bootstrap-token show` 使用）。
///
/// # Errors
/// 文件不存在或读取失败时返回错误。
pub fn read_token_file(path: &Path) -> Result<String, BootstrapError> {
    let raw = std::fs::read_to_string(path)
        .map_err(|e| BootstrapError::WriteFile(format!("read: {e}")))?;
    Ok(raw.trim().to_owned())
}

/// 启动后台轮转任务。
///
/// 返回的 `JoinHandle` 由调用方持有；初始化完成时任务会自行退出。
#[must_use]
pub fn spawn_rotation(store: Arc<BootstrapTokenStore>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        // 首轮立即生成，保证文件在启动后马上可用
        match store.rotate() {
            Ok(_) => store.announce(),
            Err(BootstrapError::Completed) => return,
            Err(error) => tracing::error!(%error, "failed to write initial bootstrap token"),
        }

        let mut ticker = tokio::time::interval(store.rotate_every());
        // 第一次 tick 会立即触发，跳过它（上面已经轮转过一次）
        ticker.tick().await;

        loop {
            ticker.tick().await;
            if store.is_completed() {
                tracing::info!("bootstrap completed; stopping token rotation");
                return;
            }
            match store.rotate() {
                Ok(_) => store.announce(),
                Err(BootstrapError::Completed) => return,
                Err(error) => {
                    // 轮转失败不终止任务：可能是磁盘临时问题，下一轮会重试
                    tracing::error!(error = %error, "bootstrap token rotation failed; will retry");
                }
            }
        }
    })
}

#[cfg(test)]
mod tests;
