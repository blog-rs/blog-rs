//! Transactional replay of successfully committed POST results.

use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, PgPool};

use super::{RepoError, map_sqlx};

pub(crate) struct Request {
    scope: String,
    key: String,
    digest: [u8; 32],
}

pub(crate) enum Claim {
    First,
    Replay(Value),
    Conflict,
}

impl Request {
    pub(crate) fn new(scope: String, key: String, body: &[u8]) -> Self {
        Self::with_digest(scope, key, Sha256::digest(body).into())
    }

    pub(crate) fn with_digest(scope: String, key: String, digest: [u8; 32]) -> Self {
        Self { scope, key, digest }
    }

    pub(crate) async fn claim(&self, tx: &mut PgConnection) -> Result<Claim, RepoError> {
        let inserted = sqlx::query(
            "INSERT INTO post_idempotency (scope, key, request_hash, expires_at)
             VALUES ($1, $2, $3, clock_timestamp() + interval '24 hours')
             ON CONFLICT (scope, key) DO UPDATE SET
                request_hash = EXCLUDED.request_hash, response = NULL,
                expires_at = EXCLUDED.expires_at
             WHERE post_idempotency.expires_at <= clock_timestamp()",
        )
        .bind(&self.scope)
        .bind(&self.key)
        .bind(self.digest.as_slice())
        .execute(&mut *tx)
        .await
        .map_err(map_sqlx)?;

        if inserted.rows_affected() == 1 {
            return Ok(Claim::First);
        }

        // INSERT ON CONFLICT holds the row lock until the transaction finishes. Concurrent
        // requests either see the committed response or acquire the claim after rollback.
        let (digest, response): (Vec<u8>, Value) = sqlx::query_as(
            "SELECT request_hash, response FROM post_idempotency WHERE scope = $1 AND key = $2",
        )
        .bind(&self.scope)
        .bind(&self.key)
        .fetch_one(tx)
        .await
        .map_err(map_sqlx)?;
        Ok(if digest == self.digest {
            Claim::Replay(response)
        } else {
            Claim::Conflict
        })
    }

    pub(crate) async fn finish(
        &self,
        tx: &mut PgConnection,
        response: &Value,
    ) -> Result<(), RepoError> {
        sqlx::query(
            "UPDATE post_idempotency SET response = $3, expires_at = clock_timestamp() + interval '24 hours'
             WHERE scope = $1 AND key = $2",
        )
        .bind(&self.scope)
        .bind(&self.key)
        .bind(response)
        .execute(tx)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    pub(crate) async fn replay<'e>(
        &self,
        executor: impl sqlx::PgExecutor<'e>,
    ) -> Result<Option<Value>, RepoError> {
        sqlx::query_scalar(
            "SELECT response FROM post_idempotency
             WHERE scope = $1 AND key = $2 AND request_hash = $3 AND expires_at > clock_timestamp()",
        )
        .bind(&self.scope)
        .bind(&self.key)
        .bind(self.digest.as_slice())
        .fetch_optional(executor)
        .await
        .map_err(map_sqlx)
    }
}

pub(crate) async fn clear_setup(tx: &mut PgConnection) -> Result<(), RepoError> {
    sqlx::query("DELETE FROM post_idempotency WHERE scope = 'setup'")
        .execute(tx)
        .await
        .map_err(map_sqlx)?;
    Ok(())
}

/// Removes expired responses in small batches without waiting for active requests.
pub async fn purge_expired(pool: &PgPool) -> Result<(), RepoError> {
    sqlx::query(
        "DELETE FROM post_idempotency WHERE (scope, key) IN (
            SELECT scope, key FROM post_idempotency WHERE expires_at <= clock_timestamp()
            ORDER BY expires_at LIMIT 100 FOR UPDATE SKIP LOCKED
         )",
    )
    .execute(pool)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires PostgreSQL"]
    async fn concurrent_claim_replays_committed_response_and_rejects_changed_body(pool: PgPool) {
        let request = Request::new("actor".to_owned(), "key".to_owned(), b"one");
        let mut tx = pool.begin().await.unwrap();
        assert!(matches!(
            request.claim(&mut tx).await.unwrap(),
            Claim::First
        ));
        let response = json!({"id": 42});
        request.finish(&mut tx, &response).await.unwrap();

        let waiting = tokio::spawn(async move {
            let mut retry = pool.begin().await.unwrap();
            let replayed = request.claim(&mut retry).await.unwrap();
            retry.rollback().await.unwrap();
            let mut conflict = pool.begin().await.unwrap();
            let other = Request::new("actor".to_owned(), "key".to_owned(), b"two");
            assert!(matches!(
                other.claim(&mut conflict).await.unwrap(),
                Claim::Conflict
            ));
            replayed
        });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        tx.commit().await.unwrap();
        assert!(matches!(waiting.await.unwrap(), Claim::Replay(result) if result == response));
    }

    #[sqlx::test(migrations = "./migrations")]
    #[ignore = "requires PostgreSQL"]
    async fn rejected_transaction_leaves_key_available_for_retry(pool: PgPool) {
        let request = Request::new("actor".to_owned(), "key".to_owned(), b"one");
        let mut first = pool.begin().await.unwrap();
        assert!(matches!(
            request.claim(&mut first).await.unwrap(),
            Claim::First
        ));
        first.rollback().await.unwrap();
        let mut retry = pool.begin().await.unwrap();
        assert!(matches!(
            request.claim(&mut retry).await.unwrap(),
            Claim::First
        ));
        request.finish(&mut retry, &json!("saved")).await.unwrap();
        retry.commit().await.unwrap();
        sqlx::query("UPDATE post_idempotency SET expires_at = now() - interval '1 second'")
            .execute(&pool)
            .await
            .unwrap();
        assert!(request.replay(&pool).await.unwrap().is_none());
        purge_expired(&pool).await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM post_idempotency")
                .fetch_one(&pool)
                .await
                .unwrap(),
            0
        );
    }
}
