//! Re-apply the system proxy when macOS gains, switches or wakes past its primary network service.
//!
//! Proxy settings live per network service. A write that found no service wrote nothing, and a
//! switch to another service leaves the proxy on the old one; both need the write repeated. A wake
//! can replace the service as well, and it drops the system DNS that TUN + fake-ip depends on.

use crate::{
    config::Config,
    core::{CoreManager, proxy_control},
    process::AsyncHandler,
};
use clash_verge_logging::{Type, logging};
use clash_verge_task::scheduled_task::{self, CoalescingJob};
use parking_lot::Mutex;
use std::{
    sync::LazyLock,
    time::{Duration, Instant, SystemTime},
};
use sysproxy::NetworkServiceMonitor;

static MONITOR: Mutex<Option<NetworkServiceMonitor>> = Mutex::new(None);

static REAPPLY: LazyLock<CoalescingJob> = LazyLock::new(|| {
    AsyncHandler::start_driver(scheduled_task::coalescing(reapply, || {
        logging!(error, Type::Core, "network proxy reapply panicked");
    }))
});

pub fn is_armed() -> bool {
    MONITOR.lock().is_some()
}

/// Subscribe to the primary IPv4 service on the main run loop. Armed on return, so a service
/// appearing from here on is never missed.
pub fn start() {
    match NetworkServiceMonitor::start(|| {
        crate::core::ipv6::note_network_change();
        REAPPLY.request();
    }) {
        Ok(monitor) => {
            *MONITOR.lock() = Some(monitor);
            logging!(
                debug,
                Type::Core,
                "network watch armed; the system proxy is re-applied on network changes"
            );
        }
        Err(error) => logging!(
            warn,
            Type::Core,
            "could not watch the network; the proxy is not re-applied on changes: {error}"
        ),
    }
    start_wake_watch();
}

const WAKE_POLL: Duration = Duration::from_secs(10);
/// Below this the two clocks agree on a normal tick, so it only takes a real sleep to reach it.
const SLEEP_THRESHOLD: Duration = Duration::from_secs(60);
/// The primary service is recreated asynchronously after a wake; a write before it exists is lost.
const SERVICE_WAIT: Duration = Duration::from_secs(30);

fn start_wake_watch() {
    AsyncHandler::spawn(|| async {
        let mut previous = (SystemTime::now(), Instant::now());
        loop {
            tokio::time::sleep(WAKE_POLL).await;
            let current = (SystemTime::now(), Instant::now());
            // This timer is suspended while the system sleeps, so the first tick after a wake is
            // the one that finds the clocks apart.
            if slept(previous, current) {
                logging!(
                    info,
                    Type::Core,
                    "woke from sleep; re-applying the system proxy and DNS"
                );
                AsyncHandler::spawn(|| async {
                    wait_for_service().await;
                    REAPPLY.request();
                });
            }
            previous = current;
        }
    });
}

/// The wall clock keeps running while the machine sleeps; `Instant` does not.
fn slept(previous: (SystemTime, Instant), current: (SystemTime, Instant)) -> bool {
    let wall = current.0.duration_since(previous.0).unwrap_or_default();
    wall.saturating_sub(current.1.duration_since(previous.1)) >= SLEEP_THRESHOLD
}

async fn wait_for_service() {
    let deadline = Instant::now() + SERVICE_WAIT;
    while Instant::now() < deadline {
        if proxy_control::has_network_service().await {
            return;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

async fn reapply() {
    // Config lock first, then lifecycle: the repo's order. Holding both also means the config
    // read below is committed state, not a patch that may still roll back.
    let _config_write = Config::lock_config_write().await;
    let manager = CoreManager::global();
    let _life = manager.lifecycle_lock.lock().await;
    // Checked under the locks: a task that queued behind a restart may be stale by now.
    if !Config::verge()
        .await
        .latest_arc()
        .enable_system_proxy
        .unwrap_or_default()
    {
        crate::utils::resolve::dns::sync_public_dns().await;
        return;
    }
    if !proxy_control::has_network_service().await {
        logging!(
            debug,
            Type::Core,
            "network changed without a service to write the proxy on; waiting for the next change"
        );
        return;
    }
    if let Err(error) = manager.apply_proxy_after_start().await {
        logging!(
            warn,
            Type::Core,
            "failed to re-apply the system proxy after a network change: {error:#}"
        );
    }
}
