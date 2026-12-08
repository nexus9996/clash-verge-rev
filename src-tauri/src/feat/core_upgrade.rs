//! In-app mihomo core upgrade.
//!
//! The core replaces itself by truncating its own running executable in place, which macOS
//! kills under Hardened Runtime and which leaves a 0-byte core behind when interrupted
//! (clash-verge-rev#6834). Verge downloads the release itself instead, stages a verified
//! copy beside the managed core and renames it into place: `rename` never touches the inode
//! the running core is executing from, so no page validation can fail.
//!
//! Package installs break that assumption: distribution packages put the core beside the app in
//! a root-owned directory such as `/usr/bin`, which the desktop user cannot write. Those stage in
//! user data and publish through the elevated helper, which keeps the same copy-then-rename shape.

#[cfg(target_os = "linux")]
use crate::core::service::{SERVICE_MANAGER, ServiceStatus};
use crate::{
    config::{Config, IVerge},
    core::{CoreManager, manager::RunningMode, updater::DownloadEvent},
    utils::{
        dirs,
        network::{NetworkManager, ProxyType},
    },
};
use anyhow::{Context as _, Result, anyhow, bail};
use clash_verge_logging::{Type, logging};
use std::{
    ffi::OsStr,
    fs::File,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

const RELEASE_VERSION_URL: &str = "https://github.com/MetaCubeX/mihomo/releases/latest/download/version.txt";
const ALPHA_BASE_URL: &str = "https://github.com/MetaCubeX/mihomo/releases/download/Prerelease-Alpha";
const RELEASE_DOWNLOAD_URL: &str = "https://github.com/MetaCubeX/mihomo/releases/download";
const VERSION_TIMEOUT_SECS: u64 = 20;
/// A slow but steady route may finish the package; only a stall means the route is dead.
const PACKAGE_STALL_SECS: u64 = 30;
/// Well above any real core package, low enough that a wrong response cannot exhaust memory.
const MAX_PACKAGE_BYTES: usize = 64 * 1024 * 1024;
/// A compressed package can expand far beyond its download; cap the unpacked core as well.
const MAX_UNPACKED_CORE_BYTES: u64 = 256 * 1024 * 1024;
/// User data root for the staging and rollback copies of a core the app cannot write in place.
const CORE_STAGING_DIR: &str = "core-upgrade";

/// Whether an upgrade runs even when the installed core already matches the latest release.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpgradeMode {
    Force,
    OnlyIfNewer,
}

impl UpgradeMode {
    const fn is_forced(self) -> bool {
        matches!(self, Self::Force)
    }
}

/// Fails instead of writing past `limit`, so a decompression bomb cannot fill the disk.
struct BoundedWriter<W> {
    inner: W,
    written: u64,
    limit: u64,
}

impl<W> BoundedWriter<W> {
    const fn new(inner: W, limit: u64) -> Self {
        Self {
            inner,
            written: 0,
            limit,
        }
    }
}

impl<W: std::io::Write> std::io::Write for BoundedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.written.saturating_add(buf.len() as u64) > self.limit {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unpacked core exceeds the {}-byte limit", self.limit),
            ));
        }
        let written = self.inner.write(buf)?;
        self.written = self.written.saturating_add(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

static STAGING_GENERATION: AtomicU64 = AtomicU64::new(0);
/// `.rollback` and `.old` are fixed paths, so two upgrades must not overlap.
static UPGRADE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static DOWNLOAD_CANCEL: parking_lot::Mutex<Option<CancellationToken>> = parking_lot::Mutex::new(None);

#[derive(Debug, serde::Serialize, specta::Type)]
pub struct CoreUpgradeReport {
    /// False when the managed core was already at the latest version.
    pub upgraded: bool,
}

const RELEASE_INDEX_URL: &str = "https://api.github.com/repos/MetaCubeX/mihomo/releases?per_page=10";
const INDEX_TIMEOUT_SECS: u64 = 20;
/// Every release entry carries ~127 asset objects: 10 releases measured ~2.6 MiB in 2026-10
/// (30 releases would be ~7.3 MiB). Keep the guard above the plausible payload while still
/// rejecting a wrong or runaway response.
const MAX_INDEX_BYTES: usize = 8 * 1024 * 1024;
const MAX_INDEX_VERSIONS: usize = 30;
/// The unauthenticated index is multi-MiB and GitHub rate-limits unauthenticated clients, so one
/// fetch serves every version-picker open for a while.
const INDEX_CACHE_TTL: Duration = Duration::from_secs(300);
/// Unauthenticated GitHub API requests are rejected without a user agent.
const RELEASE_INDEX_USER_AGENT: &str = "clash-verge-rev";

static RELEASE_INDEX_CACHE: Mutex<Option<(Instant, Vec<GithubRelease>)>> = Mutex::new(None);

/// Guard for the release index body; kept as a helper so the size policy is unit tested.
const fn index_body_within_limit(len: usize) -> bool {
    len <= MAX_INDEX_BYTES
}

/// Returns the cached release list while it is younger than the TTL.
fn cached_release_index() -> Option<Vec<GithubRelease>> {
    let fresh = {
        let cache = RELEASE_INDEX_CACHE.lock().ok()?;
        cache
            .as_ref()
            .is_some_and(|(fetched_at, _)| fetched_at.elapsed() < INDEX_CACHE_TTL)
    };
    if !fresh {
        return None;
    }

    let releases = {
        let cache = RELEASE_INDEX_CACHE.lock().ok()?;
        cache.as_ref()?.1.clone()
    };
    Some(releases)
}

fn store_release_index(releases: &[GithubRelease]) {
    if let Ok(mut cache) = RELEASE_INDEX_CACHE.lock() {
        *cache = Some((Instant::now(), releases.to_vec()));
    }
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CoreVersionInfo {
    pub version: std::string::String,
    pub published_at: Option<std::string::String>,
}

#[derive(Debug, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CoreVersionCatalog {
    /// Release channel of the managed core: `stable` or `alpha`.
    pub channel: std::string::String,
    pub installed: Option<std::string::String>,
    pub versions: Vec<CoreVersionInfo>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GithubRelease {
    tag_name: std::string::String,
    prerelease: bool,
    published_at: Option<std::string::String>,
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, serde::Deserialize)]
struct GithubAsset {
    name: std::string::String,
}

/// Lists the versions installable for the managed core's channel, newest first.
pub async fn get_core_versions() -> Result<CoreVersionCatalog> {
    let core = Config::verge().await.latest_arc().get_valid_clash_core();
    let alpha = core.ends_with("-alpha");
    let target = dirs::clash_core_path(&core)?;
    let installed = read_core_version_async(&target).await.ok();

    let versions = if alpha {
        let (_, latest) = resolve_latest_version(true).await?;
        vec![CoreVersionInfo {
            version: latest,
            published_at: None,
        }]
    } else {
        let releases = fetch_release_index().await?;
        installable_release_versions(&releases)?
    };

    if versions.is_empty() {
        bail!("no installable mihomo versions were found for this platform");
    }

    Ok(CoreVersionCatalog {
        channel: if alpha { "alpha".to_owned() } else { "stable".to_owned() },
        installed,
        versions,
    })
}

/// Installs an explicit core version through the same stage/publish/rollback path as an upgrade.
pub async fn install_core_version(version: std::string::String) -> Result<CoreUpgradeReport> {
    let _serialized = UPGRADE_LOCK.lock().await;
    let core = Config::verge().await.latest_arc().get_valid_clash_core();
    tracing::Span::current().record("core", tracing::field::display(&core));
    let alpha = core.ends_with("-alpha");
    if !usable_channel_version(alpha, &version) {
        bail!("version {version:?} is not installable for the selected core channel");
    }

    let target = dirs::clash_core_path(&core)?;
    let installed = read_core_version_async(&target).await.unwrap_or_default();
    tracing::Span::current().record("from", tracing::field::display(&installed));

    if installed == version {
        return Ok(CoreUpgradeReport { upgraded: false });
    }

    let (proxy, package) = download_package_from_any_proxy(alpha, &version, &|_| {}).await?;
    logging!(
        info,
        Type::Core,
        "core install: package for {version} downloaded via {proxy:?}"
    );
    install_managed_core(&target, package, &version, &installed).await
}

/// The core variant decides the channel: releasing a stable tag onto an alpha core would
/// break the next alpha upgrade, and an alpha build cannot pass the stable package URL.
fn usable_channel_version(alpha: bool, version: &str) -> bool {
    is_usable_version(version) && version.starts_with("alpha-") == alpha
}

fn expected_asset_name(alpha: bool, version: &str) -> Result<std::string::String> {
    let asset = asset_base_name(alpha)?;
    let extension = if cfg!(windows) { "zip" } else { "gz" };
    Ok(format!("{asset}-{version}.{extension}"))
}

fn installable_release_versions(releases: &[GithubRelease]) -> Result<Vec<CoreVersionInfo>> {
    let mut versions = Vec::new();
    for release in releases {
        if release.prerelease || !is_usable_version(&release.tag_name) {
            continue;
        }
        let expected = expected_asset_name(false, &release.tag_name)?;
        if !release.assets.iter().any(|asset| asset.name == expected) {
            continue;
        }
        versions.push(CoreVersionInfo {
            version: release.tag_name.clone(),
            published_at: release.published_at.clone(),
        });
        if versions.len() >= MAX_INDEX_VERSIONS {
            break;
        }
    }
    Ok(versions)
}

async fn fetch_release_index() -> Result<Vec<GithubRelease>> {
    if let Some(releases) = cached_release_index() {
        return Ok(releases);
    }

    let mut last_error = None;

    for proxy in [ProxyType::Localhost, ProxyType::System, ProxyType::None] {
        let attempt = NetworkManager::new()
            .get(
                RELEASE_INDEX_URL,
                proxy,
                Some(INDEX_TIMEOUT_SECS),
                Some(RELEASE_INDEX_USER_AGENT.into()),
                false,
            )
            .await;

        match attempt {
            Ok(response) if response.status().is_success() => {
                let body = response.text();
                if !index_body_within_limit(body.len()) {
                    last_error = Some(anyhow!(
                        "{RELEASE_INDEX_URL} returned an oversized release index ({} bytes)",
                        body.len()
                    ));
                    continue;
                }
                match serde_json::from_str::<Vec<GithubRelease>>(body) {
                    Ok(releases) => {
                        store_release_index(&releases);
                        return Ok(releases);
                    }
                    Err(error) => {
                        last_error =
                            Some(anyhow::Error::from(error).context("failed to parse the mihomo release index"));
                    }
                }
            }
            Ok(response) => {
                last_error = Some(anyhow!("{RELEASE_INDEX_URL} returned status {}", response.status()));
            }
            Err(error) => {
                logging!(
                    debug,
                    Type::Core,
                    "core install: release index probe via {proxy:?} failed: {error:#}"
                );
                last_error = Some(error.context(format!("{proxy:?} could not reach {RELEASE_INDEX_URL}")));
            }
        }
    }

    Err(last_error.unwrap_or_else(|| anyhow!("failed to fetch the mihomo release index")))
}

async fn download_package_from_any_proxy(
    alpha: bool,
    version: &str,
    on_event: &(dyn Fn(DownloadEvent) + Sync),
) -> Result<(ProxyType, Vec<u8>)> {
    let url = package_url(alpha, version)?;
    let mut last_error = None;

    for proxy in [ProxyType::Localhost, ProxyType::System, ProxyType::None] {
        match download_package(proxy, &url, on_event).await {
            Ok(bytes) => return Ok((proxy, bytes)),
            Err(error) => {
                logging!(
                    debug,
                    Type::Core,
                    "core install: package download via {proxy:?} failed: {error:#}"
                );
                last_error = Some(error.context(format!("failed to download {url}")));
            }
        }
    }

    Err(last_error.unwrap_or_else(|| anyhow!("failed to download {url}")))
}

pub async fn upgrade_core(mode: UpgradeMode) -> Result<CoreUpgradeReport> {
    let _serialized = UPGRADE_LOCK.lock().await;
    let core = Config::verge().await.latest_arc().get_valid_clash_core();
    tracing::Span::current().record("core", tracing::field::display(&core));
    let alpha = core.ends_with("-alpha");
    let target = dirs::clash_core_path(&core)?;

    // A core already broken by the in-place updater cannot report a version; upgrading is the repair.
    let installed = read_core_version_async(&target).await.unwrap_or_else(|error| {
        logging!(warn, Type::Core, "core upgrade: unreadable installed core: {error:#}");
        std::string::String::new()
    });

    let (proxy, latest) = resolve_latest_version(alpha).await?;
    let span = tracing::Span::current();
    span.record("from", tracing::field::display(&installed));
    span.record("to", tracing::field::display(&latest));
    logging!(debug, Type::Core, "core upgrade: latest version resolved via {proxy:?}");

    if !mode.is_forced() && installed == latest {
        return Ok(CoreUpgradeReport { upgraded: false });
    }

    let package = download_package(proxy, &package_url(alpha, &latest)?, &|_| {}).await?;
    install_managed_core(&target, package, &latest, &installed).await
}

/// Stages, publishes and restarts the managed core; restores the previous core when the new one
/// cannot be accepted or started. Shared by the upgrade and explicit-version install paths.
async fn install_managed_core(
    target: &Path,
    package: Vec<u8>,
    version: &str,
    installed: &str,
) -> Result<CoreUpgradeReport> {
    let stage_target = target.to_path_buf();
    let stage_version = version.to_owned();
    let staged =
        crate::process::AsyncHandler::spawn_blocking(move || stage_core(&stage_target, &package, &stage_version))
            .await
            .map_err(|join| anyhow!("core staging task failed: {join}"))??;

    let elevated = staged.elevated;

    // A hard link keeps the previous core reachable without touching the inode the running
    // core executes from, so publishing below stays one atomic rename. A root-owned target
    // cannot take a link beside it, so those installs keep the copy in user data instead.
    let rollback = rollback_path(target, elevated)?;
    let _ = std::fs::remove_file(&rollback);
    // Nothing to roll back to when the core we are replacing could not report a version.
    let restorable = !installed.is_empty() && stage_rollback(target, &rollback, elevated).await;

    // Decided before anything can crash: after a failed restart the mode reads NotRunning, which
    // says nothing about whether this upgrade went through the Service.
    let service_mode = matches!(*CoreManager::global().get_running_mode(), RunningMode::Service);
    // Linux package installs put the core in a directory the desktop user cannot write, so a
    // sidecar session still owes the Service its copy when one is installed: otherwise a later
    // switch would keep running the core this upgrade replaced while the app reports the new
    // version. Windows and macOS keep their previous behaviour — refreshing there would add an
    // elevation prompt to an upgrade that never asked for one.
    #[cfg(not(target_os = "linux"))]
    let service_present = service_mode;
    #[cfg(target_os = "linux")]
    let service_present = service_mode || service_installed().await;

    // The Service executes its own administrator-approved copy, never this file; hand the new
    // bytes over before the restart below asks for them.
    let (mut result, service_staging) = publish_core(&staged, target, service_present);
    if result.is_ok() {
        result = CoreManager::global()
            .restart_core()
            .await
            .context("core replaced but failed to restart");
    }

    if let Err(error) = result {
        // Put the previous core back when its file is gone or its process is down. A failure
        // after the new core started must keep the new file instead. A service that refused the
        // new core also restores: leaving the new file would make a retry read the new version
        // and report nothing to do while the service keeps running the old core.
        let core_is_down = matches!(*CoreManager::global().get_running_mode(), RunningMode::NotRunning);
        let restore_service = matches!(service_staging, ServiceStaging::Succeeded);
        if restorable
            && (matches!(service_staging, ServiceStaging::Refused) || core_is_down || !target.exists())
            && restore_core(&rollback, target, elevated, restore_service)
        {
            logging!(warn, Type::Core, "core upgrade: rolled back to {installed:?}");
            // The elevated restore already wrote the Service copy in the same run; a local one
            // only touched the file beside the app, and re-staging would raise an elevation
            // prompt for a no-op when nothing was published. This is deliberately not gated on
            // the current running mode, which reads NotRunning after the very crash being
            // rolled back.
            if !elevated
                && restore_service
                && let Err(stage_error) = crate::core::service::stage_approved_core(target)
            {
                logging!(
                    warn,
                    Type::Core,
                    "core upgrade: could not restore the service copy: {stage_error:#}"
                );
            }
            if core_is_down && let Err(error) = CoreManager::global().restart_core().await {
                logging!(
                    warn,
                    Type::Core,
                    "core upgrade: failed to restart the core after rollback: {error:#}"
                );
            }
        }
        // Renaming one hard link over the other succeeds without consuming the name.
        let _ = std::fs::remove_file(&rollback);
        // Redundant once the rollback link exists; without one it is the only copy left.
        #[cfg(windows)]
        if restorable {
            let _ = std::fs::remove_file(target.with_extension("old"));
        }
        return Err(error);
    }
    let _ = std::fs::remove_file(&rollback);
    // The displaced core could not be deleted while it was still executing.
    #[cfg(windows)]
    let _ = std::fs::remove_file(target.with_extension("old"));

    Ok(CoreUpgradeReport { upgraded: true })
}

/// Whether this upgrade handed bytes to the Service's approved core directory.
///
/// Three states matter, not two: a staging that never ran (publish failed, or the Service was
/// left alone) left the approved copy alone just like a refused one, but only a SUCCEEDED
/// staging obliges the rollback path to restore that copy as well. On macOS and Windows a
/// sidecar upgrade leaves the approved copy untouched, so a later switch to service mode runs
/// the previously approved core until the next elevated (re)install or upgrade; the Service logs
/// that drift on every spawn. Linux package installs refresh it even from a sidecar session.
#[derive(Clone, Copy)]
enum ServiceStaging {
    NotAttempted,
    Succeeded,
    Refused,
}

/// True when a Service is registered, whatever its current health: its approved copy outlives
/// this session, so on Linux an upgrade in sidecar mode still has to refresh it.
#[cfg(target_os = "linux")]
async fn service_installed() -> bool {
    !matches!(
        SERVICE_MANAGER.current().await,
        ServiceStatus::Checking
            | ServiceStatus::NotInstalled
            | ServiceStatus::InstallRequired
            | ServiceStatus::SidecarAllowed
    )
}

/// Whether `core` is present where the app launches it from.
pub(crate) fn core_installed(core: &str) -> bool {
    dirs::clash_core_path(core).is_ok_and(|path| path.is_file())
}

/// Installs a core that is not bundled with the app; returns false when cancelled.
pub async fn download_core(core: &str, on_event: impl Fn(DownloadEvent) + Sync) -> Result<bool> {
    if IVerge::SIDECAR_CLASH_CORES.contains(&core) || !IVerge::VALID_CLASH_CORES.contains(&core) {
        bail!("clash core {core} cannot be downloaded");
    }
    // A download waiting here has no cancel token yet, so it must not queue behind an upgrade.
    let _serialized = UPGRADE_LOCK
        .try_lock()
        .context("another core upgrade or download is in progress")?;
    let target = dirs::clash_core_download_path(core)?;
    if target.is_file() {
        return Ok(true);
    }

    let cancel = CancellationToken::new();
    *DOWNLOAD_CANCEL.lock() = Some(cancel.clone());
    let installed = tokio::select! {
        installed = install_core(core, &target, &on_event) => installed,
        () = cancel.cancelled() => Ok(()),
    };
    DOWNLOAD_CANCEL.lock().take();
    installed?;
    // A cancel that raced the last poll still wins.
    Ok(!cancel.is_cancelled())
}

pub fn cancel_core_download() {
    // Cancelled under the lock, so the state `download_core` reads after taking the token back is final.
    let mut slot = DOWNLOAD_CANCEL.lock();
    if let Some(cancel) = slot.take() {
        cancel.cancel();
    }
}

async fn install_core(core: &str, target: &Path, on_event: &(dyn Fn(DownloadEvent) + Sync)) -> Result<()> {
    let alpha = core.ends_with("-alpha");
    let (proxy, latest) = resolve_latest_version(alpha).await?;
    logging!(debug, Type::Core, "core download: {latest} resolved via {proxy:?}");
    let package = download_package(proxy, &package_url(alpha, &latest)?, on_event).await?;

    if let Some(directory) = target.parent() {
        std::fs::create_dir_all(directory).with_context(|| format!("failed to create {}", directory.display()))?;
    }
    stage_core(target, &package, &latest)?.publish(target)
}

/// Pins the package to the resolved version, so a release moving on mid-upgrade cannot 404.
fn package_url(alpha: bool, version: &str) -> Result<std::string::String> {
    let asset = asset_base_name(alpha)?;
    let extension = if cfg!(windows) { "zip" } else { "gz" };
    Ok(if alpha {
        format!("{ALPHA_BASE_URL}/{asset}-{version}.{extension}")
    } else {
        format!("{RELEASE_DOWNLOAD_URL}/{version}/{asset}-{version}.{extension}")
    })
}

/// Mirrors the asset map in `scripts/prebuild.mjs` so an upgrade keeps the build variant
/// the bundled sidecar was taken from.
fn asset_base_name(alpha: bool) -> Result<&'static str> {
    let arch = std::env::consts::ARCH;
    let unsupported = || anyhow!("no mihomo release asset for {}-{arch}", std::env::consts::OS);

    let name = if cfg!(target_os = "windows") {
        match arch {
            "x86_64" => "mihomo-windows-amd64-v2",
            "x86" => "mihomo-windows-386",
            "aarch64" => "mihomo-windows-arm64",
            _ => return Err(unsupported()),
        }
    } else if cfg!(target_os = "macos") {
        match arch {
            "x86_64" if alpha => "mihomo-darwin-amd64-v1-go122",
            "x86_64" => "mihomo-darwin-amd64-v2-go122",
            "aarch64" => "mihomo-darwin-arm64-go122",
            _ => return Err(unsupported()),
        }
    } else {
        match arch {
            "x86_64" => "mihomo-linux-amd64-v2",
            "x86" => "mihomo-linux-386",
            "aarch64" => "mihomo-linux-arm64",
            "arm" => "mihomo-linux-armv7",
            "riscv64" => "mihomo-linux-riscv64",
            "loongarch64" => "mihomo-linux-loong64",
            _ => return Err(unsupported()),
        }
    };
    Ok(name)
}

/// Returns the proxy that reached GitHub so the package download reuses it.
#[tracing::instrument(skip_all, level = "debug", fields(alpha))]
async fn resolve_latest_version(alpha: bool) -> Result<(ProxyType, std::string::String)> {
    let url = if alpha {
        format!("{ALPHA_BASE_URL}/version.txt")
    } else {
        RELEASE_VERSION_URL.to_owned()
    };
    let mut last_error = None;

    for proxy in [ProxyType::Localhost, ProxyType::System, ProxyType::None] {
        let attempt = NetworkManager::new()
            .get(&url, proxy, Some(VERSION_TIMEOUT_SECS), None, false)
            .await;

        match attempt {
            Ok(response) if response.status().is_success() => {
                // An error page answered with 200 must not become a version, nor reach the URL.
                let version = response.text().trim().to_owned();
                if !is_usable_version(&version) {
                    logging!(
                        warn,
                        Type::Core,
                        "core upgrade: {url} returned an unusable version: {version:?}"
                    );
                    last_error = Some(anyhow!("{url} returned an unusable version"));
                    continue;
                }
                return Ok((proxy, version));
            }
            Ok(response) => {
                logging!(
                    debug,
                    Type::Core,
                    "core upgrade: version probe via {proxy:?}: status {}",
                    response.status()
                );
                last_error = Some(anyhow!("{url} returned status {}", response.status()));
            }
            Err(error) => {
                logging!(
                    debug,
                    Type::Core,
                    "core upgrade: version probe via {proxy:?} failed: {error:#}"
                );
                last_error = Some(error.context(format!("{proxy:?} could not reach {url}")));
            }
        }
    }

    Err(last_error.unwrap_or_else(|| anyhow!("failed to read the latest core version from {url}")))
}

/// Keeps error pages, and anything that could steer the package URL, out of the version.
fn is_usable_version(version: &str) -> bool {
    version.starts_with(|c: char| c.is_ascii_alphanumeric())
        && version.len() <= 64
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

/// A core reports its own build, which may carry build metadata (`+sha.9cd312b`).
/// Versions read from the network never carry it, so only the reported form is
/// allowed the `+` suffix.
fn is_reported_version(version: &str) -> bool {
    version.split('+').next().is_some_and(is_usable_version)
}

async fn download_package(proxy: ProxyType, url: &str, on_event: &(dyn Fn(DownloadEvent) + Sync)) -> Result<Vec<u8>> {
    logging!(info, Type::Core, "core upgrade: downloading {url}");

    let started = AtomicBool::new(false);
    let package = NetworkManager::new()
        .get_bytes(
            url,
            proxy,
            PACKAGE_STALL_SECS,
            MAX_PACKAGE_BYTES,
            &|chunk_length, content_length| {
                if !started.swap(true, Ordering::Relaxed) {
                    on_event(DownloadEvent::Started { content_length });
                }
                on_event(DownloadEvent::Progress { chunk_length });
            },
        )
        .await
        .with_context(|| format!("failed to download {url}"))?;
    on_event(DownloadEvent::Finished);
    Ok(package)
}

/// A staged core that is removed unless publishing renamed it away.
struct StagedCore {
    path: PathBuf,
    /// The target directory is root-owned, so publishing has to go through the elevated helper.
    elevated: bool,
}

impl Drop for StagedCore {
    fn drop(&mut self) {
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => logging!(
                warn,
                Type::Core,
                "core upgrade: failed to clean {}: {error}",
                self.path.display()
            ),
        }
    }
}

/// Unpacks, permits, signs and runs the new core before it is allowed anywhere near the
/// live path, so a bad download can never replace a working core.
fn stage_core(target: &Path, package: &[u8], version: &str) -> Result<StagedCore> {
    let elevated = publish_requires_elevation(target);
    let directory = staging_directory(target, elevated)?;
    let core_name = target
        .file_name()
        .with_context(|| format!("the managed core has no file name: {}", target.display()))?;

    let (path, mut file) = create_staging_file(&directory, core_name)?;
    let staged = StagedCore { path, elevated };

    unpack(package, &mut file).context("failed to unpack the core package")?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let mut permissions = file
            .metadata()
            .with_context(|| format!("failed to inspect {}", staged.path.display()))?
            .permissions();
        permissions.set_mode(0o755);
        file.set_permissions(permissions)
            .with_context(|| format!("failed to make {} executable", staged.path.display()))?;
    }

    file.sync_all()
        .with_context(|| format!("failed to flush {}", staged.path.display()))?;
    drop(file);

    let staged_version = read_core_version(&staged.path).context("the staged core is not runnable")?;
    if staged_version != version {
        bail!("the staged core reports {staged_version}, expected {version}");
    }

    Ok(staged)
}

fn create_staging_file(directory: &Path, core_name: &OsStr) -> Result<(PathBuf, File)> {
    use clash_verge_task::retry::{RetryError, RetryPolicy, retry_sync};
    retry_sync(
        RetryPolicy::fixed(
            std::num::NonZeroUsize::MIN.saturating_add(31),
            std::time::Duration::ZERO,
        ),
        |_| {
            let generation = STAGING_GENERATION.fetch_add(1, Ordering::Relaxed);
            let path = directory.join(format!(
                ".{}.{}.{generation}.tmp",
                core_name.to_string_lossy(),
                std::process::id()
            ));

            match File::options().write(true).create_new(true).open(&path) {
                Ok(file) => Ok((path, file)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Err(RetryError::Retry(
                    anyhow::anyhow!("failed to create a unique staging file in {}", directory.display()),
                )),
                Err(error) => Err(RetryError::Stop(
                    anyhow::Error::from(error).context(format!("failed to create {}", path.display())),
                )),
            }
        },
    )
}

fn unpack(package: &[u8], out: &mut File) -> Result<()> {
    unpack_with_limit(package, out, MAX_UNPACKED_CORE_BYTES)
}

fn unpack_with_limit(package: &[u8], out: &mut File, limit: u64) -> Result<()> {
    let mut out = BoundedWriter::new(out, limit);

    #[cfg(windows)]
    {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(package)).context("invalid core archive")?;
        let mut entry = archive.by_index(0).context("the core archive is empty")?;
        std::io::copy(&mut entry, &mut out).context("failed to extract the core")?;
    }

    #[cfg(not(windows))]
    {
        let mut decoder = flate2::read::GzDecoder::new(package);
        std::io::copy(&mut decoder, &mut out).context("failed to decompress the core")?;
    }

    Ok(())
}

impl StagedCore {
    #[cfg(not(windows))]
    fn publish(&self, target: &Path) -> Result<()> {
        std::fs::rename(&self.path, target)
            .with_context(|| format!("failed to publish the core to {}", target.display()))
    }

    #[cfg(windows)]
    fn publish(&self, target: &Path) -> Result<()> {
        debug_assert!(!self.elevated);
        if std::fs::rename(&self.path, target).is_ok() {
            return Ok(());
        }

        // A running executable cannot be replaced on Windows, but it can be moved aside.
        let displaced = target.with_extension("old");
        let _ = std::fs::remove_file(&displaced);
        std::fs::rename(target, &displaced)
            .with_context(|| format!("failed to move the running core aside from {}", target.display()))?;

        if let Err(error) = std::fs::rename(&self.path, target) {
            // Say where the old core went when it cannot be put back either.
            return match std::fs::rename(&displaced, target) {
                Ok(()) => Err(error).with_context(|| format!("failed to publish the core to {}", target.display())),
                Err(restore) => Err(error).with_context(|| {
                    format!(
                        "failed to publish the core to {} and to restore it from {}: {restore}",
                        target.display(),
                        displaced.display()
                    )
                }),
            };
        }

        let _ = std::fs::remove_file(&displaced);
        Ok(())
    }
}

/// Publishing next to the target needs write access to its directory. Distribution packages
/// install the core in a root-owned directory such as `/usr/bin`, so those publish through the
/// elevated helper.
#[cfg(target_os = "linux")]
fn publish_requires_elevation(target: &Path) -> bool {
    target
        .parent()
        .is_some_and(|directory| !directory_is_writable(directory))
}

/// Only Linux installs the core into a directory the desktop user cannot write.
#[cfg(not(target_os = "linux"))]
const fn publish_requires_elevation(_target: &Path) -> bool {
    false
}

#[cfg(target_os = "linux")]
fn directory_is_writable(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;

    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: a valid NUL-terminated path is readable for the duration of the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// True when this process runs from the read-only AppImage mount. No elevation can publish a
/// core into that mount, so the upgrade reports the limitation instead of asking for a password
/// that cannot succeed.
#[cfg(target_os = "linux")]
fn read_only_appimage() -> bool {
    std::env::var_os("APPIMAGE").is_some_and(|path| !path.is_empty())
}

fn staging_directory(target: &Path, elevated: bool) -> Result<PathBuf> {
    if !elevated {
        return target
            .parent()
            .map(Path::to_path_buf)
            .with_context(|| format!("the managed core has no parent directory: {}", target.display()));
    }

    #[cfg(target_os = "linux")]
    if read_only_appimage() {
        bail!(
            "in-app core replacement is unavailable in the AppImage build because its payload is mounted read-only; update the AppImage to change the core"
        );
    }

    let directory = dirs::app_home_dir()?.join(CORE_STAGING_DIR);
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("failed to create the core staging directory {}", directory.display()))?;
    Ok(directory)
}

fn rollback_path(target: &Path, elevated: bool) -> Result<PathBuf> {
    let name = target
        .file_name()
        .with_context(|| format!("the managed core has no file name: {}", target.display()))?;
    let name = format!(".{}.rollback", name.to_string_lossy());

    if elevated {
        Ok(dirs::app_home_dir()?.join(CORE_STAGING_DIR).join(name))
    } else {
        Ok(target.with_file_name(name))
    }
}

/// Keeps the previous bytes reachable for the rollback. A hard link cannot be created beside a
/// root-owned target, so those copies are read into user data instead.
async fn stage_rollback(target: &Path, rollback: &Path, elevated: bool) -> bool {
    if elevated {
        tokio::fs::copy(target, rollback).await.is_ok()
    } else {
        std::fs::hard_link(target, rollback).is_ok()
    }
}

/// Publishes the verified core, then the Service's approved copy when one is installed.
///
/// A refused Service copy leaves the new core on disk, so it is reported apart from a replacement
/// that never happened: only the former restores the Service copy during rollback.
fn publish_core(staged: &StagedCore, target: &Path, service_present: bool) -> (Result<()>, ServiceStaging) {
    if staged.elevated {
        return match publish_elevated(&staged.path, target, service_present) {
            Ok(ElevatedOutcome::Published) => (
                Ok(()),
                if service_present {
                    ServiceStaging::Succeeded
                } else {
                    ServiceStaging::NotAttempted
                },
            ),
            Ok(ElevatedOutcome::ServiceFailed(error)) => (
                Err(error.context("core replaced but not accepted by the service")),
                ServiceStaging::Refused,
            ),
            Err(error) => (Err(error), ServiceStaging::NotAttempted),
        };
    }

    if let Err(error) = staged.publish(target) {
        return (Err(error), ServiceStaging::NotAttempted);
    }
    if !service_present {
        return (Ok(()), ServiceStaging::NotAttempted);
    }

    match crate::core::service::stage_approved_core(target) {
        Ok(()) => (Ok(()), ServiceStaging::Succeeded),
        Err(error) => (
            Err(error.context("core replaced but not accepted by the service")),
            ServiceStaging::Refused,
        ),
    }
}

/// How far an elevated replacement got, without tying the upgrade to the platform's module.
///
/// Only Linux reaches this path: elsewhere the core never lands in a directory the user cannot
/// write, so neither variant is ever constructed.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
enum ElevatedOutcome {
    Published,
    ServiceFailed(anyhow::Error),
}

#[cfg(target_os = "linux")]
fn publish_elevated(staged: &Path, target: &Path, publish_service: bool) -> Result<ElevatedOutcome> {
    logging!(
        info,
        Type::Core,
        "core upgrade: requesting elevation to replace {}",
        target.display()
    );
    Ok(
        match crate::utils::elevated::replace_root_owned_file(staged, target, publish_service)? {
            crate::utils::elevated::Outcome::Published => ElevatedOutcome::Published,
            crate::utils::elevated::Outcome::ServiceFailed(error) => ElevatedOutcome::ServiceFailed(error),
        },
    )
}

#[cfg(not(target_os = "linux"))]
fn publish_elevated(staged: &Path, target: &Path, _publish_service: bool) -> Result<ElevatedOutcome> {
    bail!(
        "replacing the root-owned core {} is not supported on this platform (staged at {})",
        target.display(),
        staged.display()
    )
}

fn restore_core(rollback: &Path, target: &Path, elevated: bool, publish_service: bool) -> bool {
    if !elevated {
        return std::fs::rename(rollback, target).is_ok();
    }

    match publish_elevated(rollback, target, publish_service) {
        Ok(ElevatedOutcome::Published) => true,
        // The previous core is back in place; only the Service copy is stale, and the next
        // successful publish repairs it.
        Ok(ElevatedOutcome::ServiceFailed(error)) => {
            logging!(
                warn,
                Type::Core,
                "core upgrade: restored {} but not the service copy: {error:#}",
                target.display()
            );
            true
        }
        Err(error) => {
            logging!(
                warn,
                Type::Core,
                "core upgrade: failed to restore {}: {error:#}",
                target.display()
            );
            false
        }
    }
}

/// Keeps the `-v` probe and codesign from flashing a console window.
#[cfg(windows)]
fn new_command(program: impl AsRef<OsStr>) -> Command {
    use std::os::windows::process::CommandExt as _;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(not(windows))]
fn new_command(program: impl AsRef<OsStr>) -> Command {
    Command::new(program)
}

/// `read_core_version` spawns the core binary and waits for it, so the async
/// callers (version listing, install, upgrade) run it off the runtime worker.
pub(crate) async fn read_core_version_async(path: &Path) -> Result<std::string::String> {
    let path = path.to_path_buf();
    crate::process::AsyncHandler::spawn_blocking(move || read_core_version(&path))
        .await
        .unwrap_or_else(|join| Err(anyhow!("core version task failed: {join}")))
}

/// Parses the version out of a core's own `-v` output. Mihomo prints
/// `Mihomo Meta v1.19.30 darwin arm64 with go1.22.12 ...`, so the version is
/// the first token that looks like one: an optional `v`, a digit, then only
/// version characters.
pub(crate) fn read_core_version(path: &Path) -> Result<std::string::String> {
    let output = new_command(path)
        .arg("-v")
        .output()
        .with_context(|| format!("failed to run {} -v", path.display()))?;

    if !output.status.success() {
        bail!("{} -v exited with {}", path.display(), output.status);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    reported_version(&stdout).with_context(|| format!("unexpected version output from {}: {stdout}", path.display()))
}

fn reported_version(output: &str) -> Option<std::string::String> {
    output
        .split_whitespace()
        .find(|token| looks_like_version(token))
        .map(str::to_owned)
}

fn looks_like_version(token: &str) -> bool {
    let version = token.strip_prefix('v').unwrap_or(token);
    version.starts_with(|c: char| c.is_ascii_digit()) && is_reported_version(version)
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{
        BoundedWriter, GithubAsset, GithubRelease, MAX_INDEX_BYTES, expected_asset_name, index_body_within_limit,
        installable_release_versions, is_reported_version, is_usable_version, package_url, reported_version,
        unpack_with_limit, usable_channel_version,
    };
    use std::fs::File;

    #[test]
    fn bounded_writer_rejects_output_past_the_limit() {
        use std::io::{ErrorKind, Write as _};

        let mut sink = Vec::new();
        let mut writer = BoundedWriter::new(&mut sink, 4);

        assert_eq!(writer.write(b"abc").expect("within the limit"), 3);
        let error = writer.write(b"de").expect_err("output past the limit must fail");
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        assert!(error.to_string().contains("limit"), "{error}");
    }

    #[cfg(not(windows))]
    #[test]
    fn oversized_gz_output_is_rejected() -> anyhow::Result<()> {
        use std::io::Write as _;

        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        encoder.write_all(&[b'a'; 4096])?;
        let package = encoder.finish()?;

        let path = std::env::temp_dir().join(format!("clash-verge-unpack-limit-{}.tmp", std::process::id()));
        let mut out = File::create(&path)?;
        let error = unpack_with_limit(&package, &mut out, 1024).expect_err("oversized unpacked output must fail");
        assert!(format!("{error:#}").contains("limit"), "{error:#}");
        drop(out);
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn oversized_zip_output_is_rejected() -> anyhow::Result<()> {
        use std::io::Write as _;
        use zip::write::SimpleFileOptions;

        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive.start_file("mihomo.exe", SimpleFileOptions::default())?;
        archive.write_all(&[b'a'; 4096])?;
        let package = archive.finish()?.into_inner();

        let path = std::env::temp_dir().join(format!("clash-verge-unpack-limit-{}.tmp", std::process::id()));
        let mut out = File::create(&path)?;
        let error = unpack_with_limit(&package, &mut out, 1024).expect_err("oversized unpacked output must fail");
        assert!(format!("{error:#}").contains("limit"), "{error:#}");
        drop(out);
        let _ = std::fs::remove_file(&path);
        Ok(())
    }

    #[test]
    fn only_plain_version_tokens_reach_the_package_url() {
        assert!(is_usable_version("v1.19.30"));
        assert!(is_usable_version("alpha-c0e43eb"));
        for rejected in [
            "",
            ".",
            "..",
            "/etc/passwd",
            "v1.19.30 extra",
            "<html>nope</html>",
            &"v".repeat(65),
        ] {
            assert!(!is_usable_version(rejected), "accepted {rejected:?}");
        }
    }

    #[test]
    fn package_urls_pin_the_resolved_version() {
        let release = package_url(false, "v1.19.30").unwrap();
        let alpha = package_url(true, "alpha-c0e43eb").unwrap();
        assert!(release.contains("/releases/download/v1.19.30/"), "{release}");
        assert!(
            release.ends_with("-v1.19.30.gz") || release.ends_with("-v1.19.30.zip"),
            "{release}"
        );
        assert!(alpha.contains("/Prerelease-Alpha/"), "{alpha}");
    }

    #[test]
    fn explicit_versions_must_match_the_managed_core_channel() {
        assert!(usable_channel_version(false, "v1.19.32"));
        assert!(usable_channel_version(true, "alpha-94b13ae"));
        assert!(!usable_channel_version(false, "alpha-94b13ae"));
        assert!(!usable_channel_version(true, "v1.19.32"));
        assert!(!usable_channel_version(false, "../v1.19.32"));
    }

    #[test]
    fn a_real_github_release_index_fits_the_size_guard() {
        // The unauthenticated index for 10 mihomo releases measured 2_685_191 bytes in 2026-10
        // (~127 asset entries per release). The old 2 MiB guard rejected the real 30-release
        // response (7_271_645 bytes); 10 releases stay well inside the current 8 MiB guard.
        assert!(index_body_within_limit(2_685_191));
        assert!(index_body_within_limit(7_271_645));
        assert!(!index_body_within_limit(MAX_INDEX_BYTES + 1));
    }

    // A core's reported build may append build metadata and must still be installable.
    #[test]
    fn reported_build_metadata_is_an_acceptable_core_version() {
        assert!(is_reported_version("0.10.12"));
        assert!(is_reported_version("0.10.12-alpha+sha.9cd312b"));
        assert!(!is_reported_version(""));
        assert!(!is_reported_version("+sha.9cd312b"));
        assert!(!is_reported_version("0.10/bad"));
    }

    #[test]
    fn versions_are_found_in_core_output() {
        let mihomo =
            "Mihomo Meta v1.19.34 darwin arm64 with go1.22.12 Wed Nov 11 06:56:23 UTC 2026\nUse tags: with_gvisor\n";
        assert_eq!(reported_version(mihomo).as_deref(), Some("v1.19.34"));
        assert_eq!(reported_version("core 0.10.12\n").as_deref(), Some("0.10.12"));
        assert_eq!(reported_version("no version in this output\n"), None);
    }

    #[test]
    fn only_releases_with_a_platform_asset_are_installable() {
        let asset = expected_asset_name(false, "v1.19.32").unwrap_or_default();
        let releases = vec![
            GithubRelease {
                tag_name: "v1.19.32".to_owned(),
                prerelease: false,
                published_at: None,
                assets: vec![GithubAsset { name: asset.clone() }],
            },
            GithubRelease {
                tag_name: "v1.19.31".to_owned(),
                prerelease: false,
                published_at: None,
                assets: Vec::new(),
            },
            GithubRelease {
                tag_name: "Prerelease-Alpha".to_owned(),
                prerelease: true,
                published_at: None,
                assets: vec![GithubAsset { name: asset }],
            },
        ];

        let versions = installable_release_versions(&releases).unwrap_or_default();
        assert_eq!(versions.len(), 1);
        assert_eq!(versions[0].version, "v1.19.32");
    }
}
