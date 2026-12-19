//! 两步验证与邮箱验证时间。

use chrono::{DateTime, Utc};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool, Row};
use uuid::Uuid;

use super::{RepoError, map_sqlx};

/// 已确认的 TOTP 记录。
#[derive(Debug, Clone)]
pub struct FactorRow {
    /// 加密后的密钥。
    pub totp_secret_enc: Option<String>,
    /// 确认时间。未确认则登录不算已启用。
    pub totp_confirmed_at: Option<DateTime<Utc>>,
    /// 是否允许邮箱验证码。
    pub email_enabled: bool,
}

/// 读取两步验证状态。
///
/// # Errors
/// 数据库错误。
pub async fn load(pool: &PgPool, user_id: Uuid) -> Result<Option<FactorRow>, RepoError> {
    let row = sqlx::query(
        r"
        SELECT totp_secret_enc, totp_confirmed_at, email_enabled
        FROM user_two_factor
        WHERE user_id = $1
        ",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(row.map(|row| FactorRow {
        totp_secret_enc: row.get("totp_secret_enc"),
        totp_confirmed_at: row.get("totp_confirmed_at"),
        email_enabled: row.get("email_enabled"),
    }))
}

/// 确认 TOTP，并换掉旧恢复码。
///
/// # Errors
/// 数据库错误。
pub async fn confirm_totp(
    conn: &mut PgConnection,
    user_id: Uuid,
    secret_enc: &str,
    recovery_hashes: &[String],
) -> Result<(), RepoError> {
    sqlx::query(
        r"
        INSERT INTO user_two_factor (user_id, totp_secret_enc, totp_confirmed_at)
        VALUES ($1, $2, now())
        ON CONFLICT (user_id) DO UPDATE
        SET totp_secret_enc = EXCLUDED.totp_secret_enc,
            totp_confirmed_at = now()
        ",
    )
    .bind(user_id)
    .bind(secret_enc)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    replace_codes(conn, user_id, recovery_hashes).await
}

/// 关闭 TOTP。
///
/// # Errors
/// 数据库错误。
pub async fn disable(conn: &mut PgConnection, user_id: Uuid) -> Result<(), RepoError> {
    sqlx::query("DELETE FROM user_recovery_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    sqlx::query("DELETE FROM user_two_factor WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// 换一批恢复码。
///
/// # Errors
/// 数据库错误。
pub async fn replace_codes(
    conn: &mut PgConnection,
    user_id: Uuid,
    hashes: &[String],
) -> Result<(), RepoError> {
    sqlx::query("DELETE FROM user_recovery_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *conn)
        .await
        .map_err(map_sqlx)?;
    for hash in hashes {
        sqlx::query("INSERT INTO user_recovery_codes (user_id, code_hash) VALUES ($1, $2)")
            .bind(user_id)
            .bind(hash)
            .execute(&mut *conn)
            .await
            .map_err(map_sqlx)?;
    }
    Ok(())
}

/// 用掉一个恢复码。返回是否确实用掉了一条未使用的码。
///
/// # Errors
/// 数据库错误。
pub async fn consume_recovery(
    conn: &mut PgConnection,
    user_id: Uuid,
    code: &str,
) -> Result<bool, RepoError> {
    let hash = sha256_hex(code.trim());
    let result = sqlx::query(
        r"
        UPDATE user_recovery_codes
        SET used_at = now()
        WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL
        ",
    )
    .bind(user_id)
    .bind(hash)
    .execute(conn)
    .await
    .map_err(map_sqlx)?;
    Ok(result.rows_affected() == 1)
}

/// 标记邮箱已验证。
///
/// # Errors
/// 数据库错误。
pub async fn mark_email_verified(conn: &mut PgConnection, user_id: Uuid) -> Result<(), RepoError> {
    sqlx::query(
        "UPDATE users SET email_verified_at = COALESCE(email_verified_at, now()) WHERE id = $1",
    )
    .bind(user_id)
    .execute(&mut *conn)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// 按邮箱找用户 id。
///
/// # Errors
/// 数据库错误。
pub async fn user_id_by_email(pool: &PgPool, email: &str) -> Result<Option<Uuid>, RepoError> {
    let id = sqlx::query_scalar("SELECT id FROM users WHERE email = $1 AND deleted_at IS NULL")
        .bind(email)
        .fetch_optional(pool)
        .await
        .map_err(map_sqlx)?;
    Ok(id)
}

/// 恢复码与验证令牌共用的十六进制 SHA-256。
#[must_use]
pub fn sha256_hex(raw: &str) -> String {
    let digest = Sha256::digest(raw.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}
