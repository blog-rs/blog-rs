use std::time::Duration;

use super::{BoxFuture, KvError, KvStore, RotationOutcome, SessionRotation};

/// 基于 Valkey（RESP 兼容）的实现。
///
/// `ConnectionManager` 内部是 `Arc`，克隆很便宜，且自带重连；每个命令克隆一份即可。
pub struct RedisKv {
    conn: redis::aio::ConnectionManager,
}

impl RedisKv {
    /// 包装一个连接管理器。
    #[must_use]
    pub const fn new(conn: redis::aio::ConnectionManager) -> Self {
        Self { conn }
    }

    fn conn(&self) -> redis::aio::ConnectionManager {
        self.conn.clone()
    }
}

impl std::fmt::Debug for RedisKv {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RedisKv").finish_non_exhaustive()
    }
}

fn backend_error(error: redis::RedisError) -> KvError {
    // 只保留错误描述，不带连接串
    KvError::Backend(error.to_string())
}

impl KvStore for RedisKv {
    fn rotate_session<'a>(
        &'a self,
        op: SessionRotation<'a>,
    ) -> BoxFuture<'a, Result<RotationOutcome, KvError>> {
        Box::pin(async move {
            // RENAME preserves the original expiry. The old owner index also
            // keeps its original TTL so authenticated replays remain detectable.
            const SCRIPT: &str = r"
                if redis.call('GET', KEYS[1]) == ARGV[1] then
                    redis.call('RENAME', KEYS[1], KEYS[2])
                    redis.call('SREM', KEYS[3], ARGV[2])
                    redis.call('SET', KEYS[4], ARGV[3], 'PX', ARGV[4])
                    redis.call('SET', KEYS[5], ARGV[5], 'PX', ARGV[4])
                    redis.call('SADD', KEYS[3], ARGV[6])
                    return 1
                end
                if redis.call('GET', KEYS[2]) ~= ARGV[1] then return 0 end
                -- A stale replay must not kill sessions created after logout-all.
                for _,id in ipairs(redis.call('SMEMBERS', KEYS[3])) do
                    local key = ARGV[7] .. id
                    local record = redis.call('GET', key)
                    if not record or (string.match(record, ':(%d+)$') or '0') == ARGV[8] then
                        redis.call('DEL', key, 'auth:rt_owner:' .. id)
                        redis.call('SREM', KEYS[3], id)
                    end
                end
                return 2
            ";
            let prefix = format!("auth:rt:{}:", op.user);
            let result: i32 = redis::Script::new(SCRIPT)
                .key(format!("{prefix}{}", op.old_id))
                .key(format!("auth:rt_used:{}:{}", op.user, op.old_id))
                .key(format!("auth:sessions:{}", op.user))
                .key(format!("{prefix}{}", op.new_id))
                .key(format!("auth:rt_owner:{}", op.new_id))
                .arg(op.expected)
                .arg(op.old_id)
                .arg(op.replacement)
                .arg(u64::try_from(op.ttl.as_millis()).unwrap_or(u64::MAX))
                .arg(op.user)
                .arg(op.new_id)
                .arg(prefix)
                .arg(op.version)
                .invoke_async(&mut self.conn())
                .await
                .map_err(backend_error)?;
            Ok(match result {
                1 => RotationOutcome::Rotated,
                2 => RotationOutcome::Reused,
                _ => RotationOutcome::Missing,
            })
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>, KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            redis::cmd("GET")
                .arg(key)
                .query_async::<Option<String>>(&mut conn)
                .await
                .map_err(backend_error)
        })
    }

    fn take<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>, KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            redis::cmd("GETDEL")
                .arg(key)
                .query_async::<Option<String>>(&mut conn)
                .await
                .map_err(backend_error)
        })
    }

    fn compare_exchange<'a>(
        &'a self,
        key: &'a str,
        expected: &'a str,
        replacement: &'a str,
    ) -> BoxFuture<'a, Result<bool, KvError>> {
        Box::pin(async move {
            const SCRIPT: &str = r"
                if redis.call('GET', KEYS[1]) ~= ARGV[1] then return 0 end
                redis.call('SET', KEYS[1], ARGV[2], 'KEEPTTL')
                return 1
            ";
            redis::Script::new(SCRIPT)
                .key(key)
                .arg(expected)
                .arg(replacement)
                .invoke_async(&mut self.conn())
                .await
                .map_err(backend_error)
        })
    }

    fn set_ex<'a>(
        &'a self,
        key: &'a str,
        value: &'a str,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            // 用 PX 而不是 EX：秒级粒度对短 TTL（限流窗口、CSRF 宽限期）太粗
            let millis = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);
            redis::cmd("SET")
                .arg(key)
                .arg(value)
                .arg("PX")
                .arg(millis)
                .query_async::<redis::Value>(&mut conn)
                .await
                .map(|_| ())
                .map_err(backend_error)
        })
    }

    fn del<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            redis::cmd("DEL")
                .arg(key)
                .query_async::<redis::Value>(&mut conn)
                .await
                .map(|_| ())
                .map_err(backend_error)
        })
    }

    fn set_add<'a>(&'a self, key: &'a str, member: &'a str) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            redis::cmd("SADD")
                .arg(key)
                .arg(member)
                .query_async::<redis::Value>(&mut conn)
                .await
                .map(|_| ())
                .map_err(backend_error)
        })
    }

    fn set_remove<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            redis::cmd("SREM")
                .arg(key)
                .arg(member)
                .query_async::<redis::Value>(&mut conn)
                .await
                .map(|_| ())
                .map_err(backend_error)
        })
    }

    fn set_members<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<String>, KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            redis::cmd("SMEMBERS")
                .arg(key)
                .query_async::<Vec<String>>(&mut conn)
                .await
                .map_err(backend_error)
        })
    }

    fn set_clear<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), KvError>> {
        self.del(key)
    }

    fn incr_by<'a>(
        &'a self,
        key: &'a str,
        delta: i64,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<i64, KvError>> {
        Box::pin(async move {
            let mut conn = self.conn();
            let millis = u64::try_from(ttl.as_millis()).unwrap_or(u64::MAX);

            // 用 Lua 保证「自增 + 首次设置过期」是原子的。
            // 分开两条命令会有竞态：自增成功但 EXPIRE 没执行，计数器就永久留下了。
            const SCRIPT: &str = r"
                local v = redis.call('INCRBY', KEYS[1], ARGV[1])
                if tonumber(ARGV[2]) > 0 and redis.call('PTTL', KEYS[1]) < 0 then
                    redis.call('PEXPIRE', KEYS[1], ARGV[2])
                end
                return v
            ";

            redis::Script::new(SCRIPT)
                .key(key)
                .arg(delta)
                .arg(millis)
                .invoke_async::<i64>(&mut conn)
                .await
                .map_err(backend_error)
        })
    }
}
