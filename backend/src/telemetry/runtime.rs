//! Bounded probes and background work independent of traffic and scrape frequency.
use crate::{api::AppState, deps};
use std::{
    future::Future,
    time::{Duration, Instant},
};

async fn timed_probe(
    dependency: &'static str,
    probe: impl Future<Output = Result<(), String>>,
) -> Result<(), String> {
    let start = Instant::now();
    let result = tokio::time::timeout(Duration::from_secs(2), probe)
        .await
        .unwrap_or_else(|_| Err(format!("{dependency}: timed out")));
    metrics::gauge!("blog_dependency_up", "dependency" => dependency)
        .set(f64::from(result.is_ok()));
    metrics::gauge!("blog_dependency_probe_duration_seconds", "dependency" => dependency)
        .set(start.elapsed().as_secs_f64());
    result
}

pub(crate) async fn dependencies(state: &AppState) -> (Result<(), String>, Result<(), String>) {
    let valkey = state.valkey();
    tokio::join!(
        timed_probe("postgresql", deps::probe_db(state.db())),
        timed_probe("valkey", deps::probe_valkey(&valkey))
    )
}

/// Keep dependency status fresh even when no orchestrator polls readiness.
pub async fn monitor(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(15));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        // Flush buffered histogram samples even when the scraper is unavailable.
        state.prometheus().run_upkeep();
        let _ = dependencies(&state).await;
    }
}

pub(crate) fn sample_pool(state: &AppState) {
    let db = state.db();
    let total = db.size();
    let idle = (db.num_idle() as u32).min(total);
    metrics::gauge!("blog_db_pool_connections", "state" => "idle").set(idle);
    metrics::gauge!("blog_db_pool_connections", "state" => "in_use").set(total - idle);
    metrics::gauge!("blog_db_pool_max_connections").set(db.options().get_max_connections());
}

/// Count completed scheduler runs and keep the last *successful* completion time.
pub fn job_completed(task: &'static str, success: bool) {
    let result = if success { "success" } else { "error" };
    metrics::counter!("blog_background_runs_total", "task" => task, "result" => result)
        .increment(1);
    if success {
        metrics::gauge!("blog_background_last_success_timestamp_seconds", "task" => task)
            .set(jiff::Timestamp::now().as_second() as f64);
    }
}
