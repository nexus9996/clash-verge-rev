use anyhow::{Context as _, bail, ensure};
use clash_verge_logging::{Type, logging};
use clash_verge_yaml::{Mapping, Value};
use std::{
    io::Read as _,
    os::unix::process::CommandExt as _,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::sync::{Mutex, MutexGuard};

// Any address routed into TUN works, since dns-hijack answers it; the value only matters if left behind.
const PLACEHOLDER_DNS: &str = "114.114.114.114\n223.5.5.5\n1.1.1.1";
// Scripts run under lifecycle_lock, and networksetup waits for other preference writers without a limit.
pub(crate) const DNS_SCRIPT_TIMEOUT: Duration = Duration::from_secs(5);

static DNS_LOCK: Mutex<()> = Mutex::const_new(());
/// Exit cleanup needs to be the last DNS writer; in-flight scripts are stopped once this is set.
static EXIT_REQUESTED: AtomicBool = AtomicBool::new(false);

fn dns_state_dir() -> anyhow::Result<PathBuf> {
    // The DNS scripts persist their backups relative to their working directory.
    let dir = crate::utils::dirs::app_home_dir()?;
    std::fs::create_dir_all(&dir).with_context(|| format!("failed to create DNS state directory {}", dir.display()))?;
    Ok(dir)
}

// Without the placeholder, a LAN resolver is reached outside TUN and fake-ip is bypassed.
fn needs_public_dns(config: &Mapping) -> bool {
    let section = |name: &str| config.get(name).and_then(Value::as_mapping);
    let enabled = |name: &str| {
        section(name)
            .and_then(|map| map.get("enable"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    };
    enabled("tun")
        && enabled("dns")
        && matches!(
            section("dns")
                .and_then(|dns| dns.get("enhanced-mode"))
                .and_then(Value::as_str),
            Some("fake-ip" | "redir-host")
        )
}

/// Sets the placeholder DNS while the running config needs it, and restores the system DNS otherwise.
#[allow(
    clippy::significant_drop_tightening,
    reason = "the DNS lock covers the state read and is transferred to the script worker"
)]
pub async fn sync_public_dns() {
    use crate::{
        config::Config,
        core::{CoreManager, handle::Handle, manager::RunningMode},
    };

    let guard = DNS_LOCK.lock().await;
    // Exit cleanup restores DNS on its own budget; a sync queued behind it must not undo that.
    if Handle::global().is_exiting() {
        return;
    }
    let core_running = !matches!(*CoreManager::global().get_running_mode(), RunningMode::NotRunning);
    let runtime = Config::runtime().await.latest_arc();
    if core_running && runtime.config.as_ref().is_some_and(needs_public_dns) {
        set_public_dns(guard).await;
    } else {
        let _ = unset_public_dns(guard, true).await;
    }
}

pub async fn restore_public_dns() -> anyhow::Result<()> {
    // Exit cleanup must be the final DNS writer: stop any script that is still running, then wait
    // for the lock so nothing can restart after the restore below.
    EXIT_REQUESTED.store(true, Ordering::Release);
    unset_public_dns(DNS_LOCK.lock().await, false).await
}

/// Stops any in-flight DNS script and waits for its worker to release the lock.
///
/// Session-ending paths can skip the restore when the core stop times out; this still guarantees
/// that no script keeps writing the system DNS after the process is gone.
#[cfg(target_os = "macos")]
pub async fn abort_in_flight_dns() {
    EXIT_REQUESTED.store(true, Ordering::Release);
    drop(DNS_LOCK.lock().await);
}

async fn set_public_dns(guard: MutexGuard<'static, ()>) {
    logging!(debug, Type::Config, "try to set system dns");
    let result = run_dns_script(DnsScript::Set, guard, true).await;
    match result {
        Ok(DnsScriptOutcome::Complete) => logging!(info, Type::Config, "set system dns successfully"),
        Ok(DnsScriptOutcome::Deferred) => {
            logging!(debug, Type::Config, "system DNS waits for a primary network service")
        }
        Err(err) => logging!(error, Type::Config, "set system dns failed: {err:#}"),
    }
}

async fn unset_public_dns(guard: MutexGuard<'static, ()>, honor_exit_signal: bool) -> anyhow::Result<()> {
    logging!(debug, Type::Config, "try to unset system dns");
    let result = run_dns_script(DnsScript::Restore, guard, honor_exit_signal)
        .await
        .map(|_| ());
    match &result {
        Ok(()) => logging!(info, Type::Config, "unset system dns successfully"),
        Err(err) => logging!(error, Type::Config, "unset system dns failed: {err:#}"),
    }
    result
}

enum DnsScript {
    Set,
    Restore,
}

enum DnsScriptOutcome {
    Complete,
    Deferred,
}

/// On timeout or exit request the script's whole process group is killed, so no networksetup it
/// started writes late.
async fn run_dns_script(
    action: DnsScript,
    guard: MutexGuard<'static, ()>,
    honor_exit_signal: bool,
) -> anyhow::Result<DnsScriptOutcome> {
    let script_name = match action {
        DnsScript::Set => "set_dns.sh",
        DnsScript::Restore => "unset_dns.sh",
    };
    let resource_dir = crate::utils::dirs::app_resources_dir()?;
    let script = resource_dir.join(script_name);
    let dir = dns_state_dir()?;
    ensure!(script.exists(), "DNS script not found: {}", script.display());
    let mut child = Command::new("bash")
        .arg(&script)
        .arg(PLACEHOLDER_DNS)
        .arg(resource_dir)
        .current_dir(dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .with_context(|| format!("failed to run {}", script.display()))?;
    crate::process::AsyncHandler::spawn_blocking(move || {
        // The caller can time out while the child is still running.
        let _guard = guard;
        let deadline = Instant::now() + DNS_SCRIPT_TIMEOUT;
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if honor_exit_signal && EXIT_REQUESTED.load(Ordering::Acquire) {
                kill_script(&mut child)?;
                bail!("cancelled because the app is exiting");
            }
            if Instant::now() >= deadline {
                kill_script(&mut child)?;
                bail!("timed out after {} s", DNS_SCRIPT_TIMEOUT.as_secs());
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut stderr = String::new();
        if let Some(mut pipe) = child.stderr.take() {
            pipe.read_to_string(&mut stderr)?;
        }
        // EX_TEMPFAIL is reserved by set_dns.sh for a network service that is not ready.
        if matches!(action, DnsScript::Set) && status.code() == Some(75) {
            return Ok(DnsScriptOutcome::Deferred);
        }
        ensure!(
            status.success(),
            "exit code {}: {}",
            status.code().unwrap_or(-1),
            stderr.trim()
        );
        Ok(DnsScriptOutcome::Complete)
    })
    .await
    .context("DNS script task failed")?
}

/// Kills the script's whole process group; `process_group(0)` made the child its leader.
fn kill_script(child: &mut std::process::Child) -> anyhow::Result<()> {
    // SAFETY: the child was spawned with `process_group(0)`, so its pid is the leader of its own group.
    unsafe { libc::killpg(libc::pid_t::try_from(child.id())?, libc::SIGKILL) };
    child.wait()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    #[allow(clippy::expect_used, reason = "tests assert by panicking")]
    fn public_dns_follows_tun_and_dns_for_both_modes() {
        for mode in ["fake-ip", "redir-host"] {
            for (tun_enabled, dns_enabled) in [(true, true), (true, false), (false, true), (false, false)] {
                let config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(&format!(
                    "tun:\n  enable: {tun_enabled}\ndns:\n  enable: {dns_enabled}\n  enhanced-mode: {mode}\n"
                ))
                .expect("valid DNS configuration");

                assert_eq!(
                    super::needs_public_dns(&config),
                    tun_enabled && dns_enabled,
                    "TUN={tun_enabled}, DNS={dns_enabled}, mode={mode}"
                );
            }
        }
    }
}
