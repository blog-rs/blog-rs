use std::{
    collections::HashMap,
    sync::Mutex,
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
        let Ok(mut map) = self.buckets.lock() else {
            return true;
        };
        if map.len() >= MAX_TRACKED_IPS {
            map.retain(|_, w| now.duration_since(w.started_at) < RATE_WINDOW);
            if map.len() >= MAX_TRACKED_IPS {
                map.clear();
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
