use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};
const MAX_TRACKED_IPS: usize = 16_384;
const RATE_WINDOW: Duration = Duration::from_secs(60);
struct Window {
    started_at: Instant,
    count: u32,
}

pub struct RateLimiter {
    buckets: Mutex<HashMap<String, Window>>,
}

impl RateLimiter {
    pub fn new() -> Self {
        Self {
            buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn allow(&self, key: &str, limit: u32) -> bool {
        if limit == 0 {
            return true;
        }
        let now = Instant::now();
        // 锁中毒只可能源于"持锁时 panic"，此时 Map 的内容仍然自洽；
        // 继续用它比整体放行（等于关掉限流）更安全。
        let mut map = self.buckets.lock().unwrap_or_else(PoisonError::into_inner);
        if map.len() >= MAX_TRACKED_IPS {
            map.retain(|_, w| now.duration_since(w.started_at) < RATE_WINDOW);
            // 仍然满了：淘汰**最久没活动**的桶，而不是整体清空。
            // 整体清空等于让"用大量来源 IP 打满容量"的攻击者顺手把所有客户端的
            // 计数归零；拒绝新来源又等于让同样的攻击者把新访客挡在门外。
            // 最久没活动的桶最可能是已经离开的来源，淘汰它两边都不吃亏。
            while map.len() >= MAX_TRACKED_IPS {
                let oldest = map
                    .iter()
                    .min_by_key(|(_, window)| window.started_at)
                    .map(|(key, _)| key.clone());
                match oldest {
                    Some(key) => {
                        map.remove(&key);
                    }
                    None => break,
                }
            }
        }
        let entry = map.entry(key.to_owned()).or_insert(Window {
            started_at: now,
            count: 0,
        });
        if now.duration_since(entry.started_at) >= RATE_WINDOW {
            entry.started_at = now;
            entry.count = 1;
            return true;
        }
        entry.count = entry.count.saturating_add(1);
        entry.count <= limit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evicts_the_least_recent_bucket_instead_of_resetting_everyone() {
        let limiter = RateLimiter::new();
        let now = Instant::now();
        let oldest = now.checked_sub(Duration::from_secs(5)).unwrap_or(now);
        {
            let mut map = limiter.buckets.lock().unwrap();
            for index in 0..MAX_TRACKED_IPS {
                map.insert(
                    format!("ip-{index}"),
                    Window {
                        // ip-0 明确是最久没活动的那一个
                        started_at: if index == 0 { oldest } else { now },
                        count: 99,
                    },
                );
            }
        }
        // 桶满时新来源仍然可以进来，淘汰掉的是最久没活动的 ip-0……
        assert!(limiter.allow("newcomer", 1));
        {
            let map = limiter.buckets.lock().unwrap();
            assert!(!map.contains_key("ip-0"));
            assert_eq!(map.len(), MAX_TRACKED_IPS);
        }
        // ……而已有来源的计数没有被清空：整体清空会让下面这条断言失败。
        assert!(!limiter.allow("ip-7", 1));
        let map = limiter.buckets.lock().unwrap();
        assert!(map.contains_key("ip-7"));
        assert!(map.len() <= MAX_TRACKED_IPS);
    }
}
