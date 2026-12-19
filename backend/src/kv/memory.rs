use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use super::{BoxFuture, KvError, KvStore, RotationOutcome, SessionRotation};

/// 内存 KV，仅用于单元测试。
#[derive(Default)]
pub struct MemoryKv {
    inner: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    values: HashMap<String, (String, Option<Instant>)>,
    sets: HashMap<String, Vec<String>>,
}

impl MemoryKv {
    /// 新建。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 取锁。锁中毒时恢复内部数据而不是 panic：内存实现只用于测试，
    /// 一个测试线程 panic 不该把其它用例连带炸掉。
    fn lock(&self) -> std::sync::MutexGuard<'_, MemoryState> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// 导出全部值（**仅供测试**：用于断言敏感内容没有以明文落进 KV）。
    #[must_use]
    pub fn dump_values(&self) -> Vec<String> {
        let state = self.lock();
        state.values.values().map(|(v, _)| v.clone()).collect()
    }

    fn purge_expired(state: &mut MemoryState) {
        let now = Instant::now();
        state
            .values
            .retain(|_, (_, expires)| expires.is_none_or(|e| e > now));
    }
}

impl KvStore for MemoryKv {
    fn rotate_session<'a>(
        &'a self,
        op: SessionRotation<'a>,
    ) -> BoxFuture<'a, Result<RotationOutcome, KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            Self::purge_expired(&mut state);
            let prefix = format!("auth:rt:{}:", op.user);
            let old = format!("{prefix}{}", op.old_id);
            let used = format!("auth:rt_used:{}:{}", op.user, op.old_id);
            let sessions = format!("auth:sessions:{}", op.user);
            if state
                .values
                .get(&old)
                .is_some_and(|(v, _)| v == op.expected)
            {
                if let Some(record) = state.values.remove(&old) {
                    state.values.insert(used, record);
                }
                let expiry = Some(Instant::now() + op.ttl);
                state.values.insert(
                    format!("{prefix}{}", op.new_id),
                    (op.replacement.into(), expiry),
                );
                state.values.insert(
                    format!("auth:rt_owner:{}", op.new_id),
                    (op.user.into(), expiry),
                );
                let members = state.sets.entry(sessions).or_default();
                members.retain(|id| id != op.old_id);
                members.push(op.new_id.into());
                return Ok(RotationOutcome::Rotated);
            }
            if !state
                .values
                .get(&used)
                .is_some_and(|(v, _)| v == op.expected)
            {
                return Ok(RotationOutcome::Missing);
            }
            let mut members = state.sets.remove(&sessions).unwrap_or_default();
            members.retain(|id| {
                let key = format!("{prefix}{id}");
                if state.values.get(&key).is_some_and(|(v, _)| {
                    v.split_once(':').map_or("0", |(_, version)| version) != op.version.to_string()
                }) {
                    return true;
                }
                state.values.remove(&key);
                state.values.remove(&format!("auth:rt_owner:{id}"));
                false
            });
            if !members.is_empty() {
                state.sets.insert(sessions, members);
            }
            Ok(RotationOutcome::Reused)
        })
    }

    fn get<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>, KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            Self::purge_expired(&mut state);
            Ok(state.values.get(key).map(|(v, _)| v.clone()))
        })
    }

    fn take<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Option<String>, KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            Self::purge_expired(&mut state);
            Ok(state.values.remove(key).map(|(value, _)| value))
        })
    }

    fn compare_exchange<'a>(
        &'a self,
        key: &'a str,
        expected: &'a str,
        replacement: &'a str,
    ) -> BoxFuture<'a, Result<bool, KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            Self::purge_expired(&mut state);
            if let Some((value, _)) = state.values.get_mut(key)
                && value == expected
            {
                *value = replacement.to_owned();
                return Ok(true);
            }
            Ok(false)
        })
    }

    fn set_ex<'a>(
        &'a self,
        key: &'a str,
        value: &'a str,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.values.insert(
                key.to_owned(),
                (value.to_owned(), Some(Instant::now() + ttl)),
            );
            Ok(())
        })
    }

    fn del<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.values.remove(key);
            Ok(())
        })
    }

    fn set_add<'a>(&'a self, key: &'a str, member: &'a str) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            let entry = state.sets.entry(key.to_owned()).or_default();
            if !entry.iter().any(|m| m == member) {
                entry.push(member.to_owned());
            }
            Ok(())
        })
    }

    fn set_remove<'a>(
        &'a self,
        key: &'a str,
        member: &'a str,
    ) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            if let Some(entry) = state.sets.get_mut(key) {
                entry.retain(|m| m != member);
            }
            Ok(())
        })
    }

    fn set_members<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<Vec<String>, KvError>> {
        Box::pin(async move {
            let state = self.lock();
            Ok(state.sets.get(key).cloned().unwrap_or_default())
        })
    }

    fn set_clear<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            state.sets.remove(key);
            Ok(())
        })
    }

    fn incr_by<'a>(
        &'a self,
        key: &'a str,
        delta: i64,
        ttl: Duration,
    ) -> BoxFuture<'a, Result<i64, KvError>> {
        Box::pin(async move {
            let mut state = self.lock();
            Self::purge_expired(&mut state);
            let now = Instant::now();
            let current = state
                .values
                .get(key)
                .and_then(|(v, _)| v.parse::<i64>().ok())
                .unwrap_or(0);
            let next = current + delta;
            // 与 Valkey 的 INCR + EXPIRE 语义对齐：只在第一次写入时设定过期
            let expires = state
                .values
                .get(key)
                .and_then(|(_, e)| *e)
                .unwrap_or(now + ttl);
            state
                .values
                .insert(key.to_owned(), (next.to_string(), Some(expires)));
            Ok(next)
        })
    }
}
