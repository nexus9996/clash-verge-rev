use crate::{config::Config, singleton, utils::dirs};
use anyhow::{Context as _, Result};
use clash_verge_logging::{Type, logging};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tauri_plugin_updater::{Update, UpdaterExt as _};
use tokio_util::sync::CancellationToken;

pub struct SilentUpdater {
    manual_cancel: Mutex<Option<CancellationToken>>,
    background_cancel: Mutex<Option<CancellationToken>>,
    download_lock: tokio::sync::Mutex<()>,
}

#[derive(Serialize, specta::Type)]
#[serde(rename_all = "snake_case")]
pub enum InstallUpdateOutcome {
    Installed,
    Cancelled,
    UpdateChanged,
}

singleton!(SilentUpdater, SILENT_UPDATER);

impl SilentUpdater {
    const fn new() -> Self {
        Self {
            manual_cancel: Mutex::new(None),
            background_cancel: Mutex::new(None),
            download_lock: tokio::sync::Mutex::const_new(()),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct UpdateCacheMeta {
    version: String,
}

impl SilentUpdater {
    fn cache_dir() -> Result<PathBuf> {
        Ok(dirs::app_home_dir()?.join("update_cache"))
    }

    /// Writes the payload through a temp file so a crash leaves no partial `pending_update.bin`;
    /// installer-sized IO stays off the async runtime.
    async fn write_cache(bytes: Vec<u8>, version: &str) -> Result<()> {
        let cache_dir = Self::cache_dir()?;
        let version = version.to_owned();
        tokio::task::spawn_blocking(move || -> Result<()> {
            std::fs::create_dir_all(&cache_dir)
                .with_context(|| format!("failed to create update cache directory {}", cache_dir.display()))?;

            let bin_path = cache_dir.join("pending_update.bin");
            let tmp_path = cache_dir.join("pending_update.bin.tmp");
            std::fs::write(&tmp_path, &bytes)
                .with_context(|| format!("failed to write update cache {}", tmp_path.display()))?;
            std::fs::rename(&tmp_path, &bin_path)
                .with_context(|| format!("failed to rename update cache {}", bin_path.display()))?;

            let meta = UpdateCacheMeta { version };
            let meta_path = cache_dir.join("pending_update.json");
            std::fs::write(&meta_path, serde_json::to_string_pretty(&meta)?)
                .with_context(|| format!("failed to write update metadata {}", meta_path.display()))?;

            logging!(
                info,
                Type::System,
                "Update cache written: version={}, size={} bytes",
                meta.version,
                bytes.len()
            );
            Ok(())
        })
        .await?
    }

    async fn read_cache_bytes() -> Result<Vec<u8>> {
        let bin_path = Self::cache_dir()?.join("pending_update.bin");
        tokio::task::spawn_blocking(move || {
            std::fs::read(&bin_path).with_context(|| format!("failed to read update cache {}", bin_path.display()))
        })
        .await?
    }

    fn read_cache_meta() -> Result<UpdateCacheMeta> {
        let meta_path = Self::cache_dir()?.join("pending_update.json");
        let content = std::fs::read_to_string(meta_path)?;
        Ok(serde_json::from_str(&content)?)
    }

    async fn delete_cache() {
        if let Ok(cache_dir) = Self::cache_dir()
            && cache_dir.exists()
        {
            let display = cache_dir.display().to_string();
            match tokio::task::spawn_blocking(move || std::fs::remove_dir_all(&cache_dir)).await {
                Ok(Ok(())) => logging!(info, Type::System, "Update cache deleted"),
                Ok(Err(e)) => logging!(warn, Type::System, "Failed to delete update cache {display}: {e}"),
                Err(e) => logging!(warn, Type::System, "Failed to delete update cache {display}: {e}"),
            }
        }
    }

    /// Returns the cached installer for `update`, deleting a cache that does not match it.
    async fn verified_cache(update: &Update) -> Option<Vec<u8>> {
        let meta = match Self::read_cache_meta() {
            Ok(meta) => meta,
            // A bin without its meta comes from an interrupted write.
            Err(_) => {
                Self::delete_cache().await;
                return None;
            }
        };
        let bytes = if meta.version == update.version {
            Self::read_cache_bytes().await.and_then(|bytes| {
                update.verify(&bytes)?;
                Ok(bytes)
            })
        } else {
            Err(anyhow::anyhow!("server offers v{}", update.version))
        };
        match bytes {
            Ok(bytes) => Some(bytes),
            Err(e) => {
                logging!(
                    info,
                    Type::System,
                    "Update cache v{} is unusable: {e:#}, cleaning up",
                    meta.version
                );
                Self::delete_cache().await;
                None
            }
        }
    }
}

pub fn is_build_to_stable(current: &str, remote: &str) -> bool {
    let Some((base, build)) = current.trim_start_matches('v').split_once('+') else {
        return false;
    };
    !build.is_empty() && !base.contains('-') && base == remote.trim_start_matches('v')
}

/// Compares versions using semver ordering, including prerelease precedence.
fn version_lte(a: &str, b: &str) -> bool {
    let parse = |version: &str| semver::Version::parse(version.trim_start_matches('v')).ok();
    if let (Some(a), Some(b)) = (parse(a), parse(b)) {
        return a <= b;
    }

    // Tolerate non-semver release tags by falling back to the numeric components.
    let parse = |v: &str| -> Vec<u64> {
        v.trim_start_matches('v')
            .split(['-', '+'])
            .next()
            .unwrap_or("0")
            .split('.')
            .filter_map(|part| part.parse::<u64>().ok())
            .collect()
    };

    let a_parts = parse(a);
    let b_parts = parse(b);
    let len = a_parts.len().max(b_parts.len());

    for i in 0..len {
        let av = a_parts.get(i).copied().unwrap_or(0);
        let bv = b_parts.get(i).copied().unwrap_or(0);
        if av < bv {
            return true;
        }
        if av > bv {
            return false;
        }
    }
    true // equal
}

/// Maps UI language to one of the three NSIS translations, defaulting to English.
#[cfg(target_os = "windows")]
fn nsis_language_id(app_language: &str) -> &'static str {
    match app_language {
        "zh" | "zhtw" => "2052", // SimpChinese
        "ru" => "1049",          // Russian
        "vi" => "1066",          // Vietnamese
        _ => "1033",             // English
    }
}

/// Same wire shape as the updater plugin's JS `DownloadEvent`, plus `Installing` when the
/// install starts.
#[derive(Clone, Serialize, specta::Type)]
#[serde(tag = "event", content = "data")]
pub enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started {
        content_length: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
        chunk_length: usize,
    },
    Finished,
    Installing,
}

const MIRRORS: [&str; 2] = ["https://update.hwdns.net/", "https://gh-proxy.org/"];
/// A source delivering less than this per window is dropped for the next one.
const MIN_PROGRESS: u64 = 1024 * 1024;
const PROGRESS_WINDOW: Duration = Duration::from_secs(30);
#[cfg(target_os = "windows")]
const INSTALL_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(not(target_os = "windows"))]
const INSTALL_TIMEOUT: Duration = Duration::from_secs(120);

/// The manifest's URL, then the other mirror, then GitHub itself.
fn download_sources(url: &tauri::Url) -> Vec<tauri::Url> {
    let origin = MIRRORS
        .iter()
        .find_map(|mirror| url.as_str().strip_prefix(mirror))
        .unwrap_or(url.as_str());
    let mut sources = vec![url.clone()];
    if origin.starts_with("https://github.com/") {
        let candidates = MIRRORS.iter().map(|mirror| format!("{mirror}{origin}"));
        for candidate in candidates.chain([origin.to_owned()]) {
            if let Ok(candidate) = tauri::Url::parse(&candidate)
                && !sources.contains(&candidate)
            {
                sources.push(candidate);
            }
        }
    }
    sources
}

/// Tries every source with a throughput floor, then again stopping only on a stall, so a link
/// that is slow everywhere still finishes.
async fn download(update: &Update, on_event: impl Fn(DownloadEvent) + Sync) -> Result<Vec<u8>> {
    let sources = download_sources(&update.download_url);
    let mut last_error = None;
    for floor in [MIN_PROGRESS, 1] {
        for url in &sources {
            logging!(info, Type::System, "Downloading update v{} from {url}", update.version);
            match download_from(update, url, floor, &on_event).await {
                Ok(bytes) => {
                    on_event(DownloadEvent::Finished);
                    return Ok(bytes);
                }
                Err(e) => {
                    logging!(warn, Type::System, "Update download from {url} failed: {e:#}");
                    last_error = Some(e);
                }
            }
        }
    }
    Err(last_error.unwrap_or_else(|| anyhow::anyhow!("no update download source")))
}

async fn download_from(
    update: &Update,
    url: &tauri::Url,
    floor: u64,
    on_event: &(impl Fn(DownloadEvent) + Sync),
) -> Result<Vec<u8>> {
    let mut source = update.clone();
    source.download_url = url.clone();
    let received = AtomicU64::new(0);
    let mut started = false;
    let fetch = source.download(
        |chunk_length, content_length| {
            if !std::mem::replace(&mut started, true) {
                on_event(DownloadEvent::Started { content_length });
            }
            received.fetch_add(chunk_length as u64, Ordering::Relaxed);
            on_event(DownloadEvent::Progress { chunk_length });
        },
        || {},
    );
    tokio::pin!(fetch);
    let mut seen = 0;
    loop {
        tokio::select! {
            result = &mut fetch => return Ok(result?),
            () = tokio::time::sleep(PROGRESS_WINDOW) => {
                let total = received.load(Ordering::Relaxed);
                anyhow::ensure!(total - seen >= floor, "only {} bytes in {PROGRESS_WINDOW:?}", total - seen);
                seen = total;
            }
        }
    }
}

const CHANNEL_STABLE: &str = "stable";
const CHANNEL_ALPHA: &str = "alpha";

/// Caps that keep a malicious or corrupt installer from reaching the zip extractor.
#[derive(Clone, Copy)]
struct InstallerLimits {
    bytes: usize,
    entries: usize,
    entry_bytes: u64,
    total_bytes: u64,
}

const INSTALLER_LIMITS: InstallerLimits = InstallerLimits {
    bytes: 512 * 1024 * 1024,
    entries: 100_000,
    entry_bytes: 256 * 1024 * 1024,
    total_bytes: 1024 * 1024 * 1024,
};

/// Rejects zip installers that would let the extractor write outside the target,
/// carry privileged modes, or reserve an oversized buffer. Non-zip payloads
/// (the macOS and Linux bundles) pass through untouched.
///
/// Privileged bits are read from the central directory because the `zip` reader
/// masks setuid/setgid/sticky out of `unix_mode()`.
fn guard_installer(bytes: &[u8]) -> Result<()> {
    guard_installer_with(bytes, INSTALLER_LIMITS)
}

fn guard_installer_with(bytes: &[u8], limits: InstallerLimits) -> Result<()> {
    anyhow::ensure!(
        bytes.len() <= limits.bytes,
        "installer is {} bytes, over the {} byte cap",
        bytes.len(),
        limits.bytes
    );
    if !bytes.starts_with(b"PK\x03\x04") {
        return Ok(());
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).context("installer zip is malformed")?;
    anyhow::ensure!(
        archive.len() <= limits.entries,
        "installer has {} entries, over the {} entry cap",
        archive.len(),
        limits.entries
    );
    let mut total = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index(index).context("installer zip entry is unreadable")?;
        let name = entry.name().context("installer entry name is unreadable")?.into_owned();
        anyhow::ensure!(
            !name.contains('\\'),
            "installer entry {name} uses a Windows path separator"
        );
        anyhow::ensure!(
            entry.enclosed_name().is_some(),
            "installer entry {name} escapes the extraction root"
        );
        anyhow::ensure!(!entry.is_symlink(), "installer entry {name} is a symbolic link");
        anyhow::ensure!(
            entry.size() <= limits.entry_bytes,
            "installer entry {name} declares {} bytes, over the {} byte cap",
            entry.size(),
            limits.entry_bytes
        );
        total = total.saturating_add(entry.size());
        anyhow::ensure!(
            total <= limits.total_bytes,
            "installer declares {total} uncompressed bytes, over the {} byte cap",
            limits.total_bytes
        );
    }
    for (mode, flags) in central_directory_headers(bytes).context("installer zip central directory is unreadable")? {
        anyhow::ensure!(
            mode & 0o7000 == 0,
            "installer carries setuid, setgid, or sticky bits (mode {mode:o})"
        );
        anyhow::ensure!(
            flags & 0x0041 == 0,
            "installer carries an encrypted entry, which updaters never ship"
        );
    }
    Ok(())
}

/// Reads the Unix mode and encryption flags of every central-directory record,
/// which keeps the privileged bits the reader masks off.
fn central_directory_headers(bytes: &[u8]) -> Option<Vec<(u32, u16)>> {
    let tail = bytes.len().saturating_sub(22 + usize::from(u16::MAX));
    let eocd = bytes[tail..].windows(4).rposition(|window| window == b"PK\x05\x06")? + tail;
    let mut cursor = usize::try_from(read_u32(bytes, eocd + 16)?).ok()?;
    let mut headers = Vec::new();
    while bytes.get(cursor..cursor + 4) == Some(b"PK\x01\x02") {
        let record = bytes.get(cursor..cursor + 46)?;
        let flags = u16::from_le_bytes([record[8], record[9]]);
        let external_attributes = u32::from_le_bytes([record[38], record[39], record[40], record[41]]);
        headers.push((external_attributes >> 16, flags));
        let name_len = usize::from(u16::from_le_bytes([record[28], record[29]]));
        let extra_len = usize::from(u16::from_le_bytes([record[30], record[31]]));
        let comment_len = usize::from(u16::from_le_bytes([record[32], record[33]]));
        cursor += 46 + name_len + extra_len + comment_len;
    }
    Some(headers)
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[derive(Debug, Clone, serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: std::string::String,
    pub version: std::string::String,
    pub date: Option<std::string::String>,
    pub body: Option<std::string::String>,
    #[specta(type = crate::ipc::JsonValue)]
    pub raw_json: serde_json::Value,
}

async fn current_update_channel() -> std::string::String {
    let channel = Config::verge().await.latest_arc().update_channel.clone();
    match channel.as_deref() {
        Some(CHANNEL_ALPHA) => CHANNEL_ALPHA.to_string(),
        _ => CHANNEL_STABLE.to_string(),
    }
}

fn rewrite_channel_endpoint(endpoint: &str, channel: &str) -> Result<std::string::String> {
    if channel == CHANNEL_ALPHA {
        anyhow::ensure!(
            endpoint.contains("/download/updater/"),
            "alpha update channel requires an updater endpoint with /download/updater/"
        );
        Ok(endpoint.replace("/download/updater/", "/download/updater-alpha/"))
    } else {
        Ok(endpoint.to_string())
    }
}

fn channel_endpoints(app_handle: &tauri::AppHandle, channel: &str) -> Result<Vec<tauri::Url>> {
    let endpoints = app_handle
        .config()
        .plugins
        .0
        .get("updater")
        .and_then(|config| config.get("endpoints"))
        .and_then(|endpoints| endpoints.as_array())
        .context("updater endpoints are not configured")?;

    endpoints
        .iter()
        .filter_map(|endpoint| endpoint.as_str())
        .map(|endpoint| {
            let endpoint = rewrite_channel_endpoint(endpoint, channel)?;
            tauri::Url::parse(&endpoint).with_context(|| format!("invalid updater endpoint {endpoint}"))
        })
        .collect()
}

impl SilentUpdater {
    /// Checks the server; Windows receives `/LANG` to suppress the NSIS language dialog,
    /// see `packages/windows/installer.nsi`.
    async fn updater(app_handle: &tauri::AppHandle) -> Result<tauri_plugin_updater::Updater> {
        let mut updater_builder = app_handle.updater_builder();
        if current_update_channel().await == CHANNEL_ALPHA {
            updater_builder = updater_builder.endpoints(channel_endpoints(app_handle, CHANNEL_ALPHA)?)?;
        }
        #[cfg(target_os = "windows")]
        let updater_builder = {
            let verge_lang = Config::verge().await.latest_arc().language.clone();
            let lang_id = nsis_language_id(&clash_verge_i18n::current_language(verge_lang.as_deref()));
            updater_builder.installer_arg(format!("/LANG={lang_id}"))
        };
        Ok(updater_builder.build()?)
    }

    async fn check(app_handle: &tauri::AppHandle) -> Result<Option<Update>> {
        Ok(Self::updater(app_handle).await?.check().await?)
    }

    pub async fn check_available(&self, app_handle: &tauri::AppHandle) -> Result<Option<UpdateInfo>> {
        Ok(Self::check(app_handle).await?.map(|update| UpdateInfo {
            current_version: update.current_version,
            version: update.version,
            date: update.date.map(|date| date.to_string()),
            body: update.body,
            raw_json: update.raw_json,
        }))
    }

    /// Installs verified bytes, dropping the cache first so a failure leaves nothing to
    /// re-trigger. A timeout abandons the await, not the detached install task; a successful
    /// Windows install exits the process inside the plugin (#2558).
    async fn install(update: Update, bytes: Vec<u8>) -> Result<()> {
        guard_installer(&bytes)?;
        Self::delete_cache().await;
        #[cfg(target_os = "linux")]
        let mut install = Self::install_with_core_paused(update, bytes).await?;
        #[cfg(not(target_os = "linux"))]
        let mut install = tokio::task::spawn_blocking(move || update.install(&bytes));
        let joined = match tokio::time::timeout(INSTALL_TIMEOUT, &mut install).await {
            Ok(joined) => Ok(joined),
            Err(_) => {
                // The caller resumes the old app; once the package manager succeeds, restart on the new version.
                #[cfg(target_os = "linux")]
                tokio::spawn(async move {
                    if matches!(install.await, Ok(Ok(()))) {
                        crate::feat::restart_app().await;
                    }
                });
                Err(anyhow::anyhow!(
                    "install timed out after {INSTALL_TIMEOUT:?}; it may still finish in the background"
                ))
            }
        };
        joined.and_then(|joined| {
            joined??;
            Ok(())
        })
    }

    /// The package scripts reinstall an existing Service, killing the core it runs and its session, so the
    /// core stays paused until the package manager exits, even after the caller stops waiting.
    #[cfg(target_os = "linux")]
    async fn install_with_core_paused(update: Update, bytes: Vec<u8>) -> Result<tokio::task::JoinHandle<Result<()>>> {
        let manager = crate::core::CoreManager::global();
        let (lifecycle, stopped_service_core) = manager
            .pause_for_package_install()
            .await
            .context("failed to stop the Service core before installing the update")?;
        let install = tokio::task::spawn_blocking(move || update.install(&bytes));
        Ok(tokio::spawn(async move {
            let result = match install.await {
                Ok(result) => result.map_err(anyhow::Error::from),
                Err(error) => Err(error.into()),
            };
            drop(lifecycle);
            if result.is_err()
                && stopped_service_core
                && let Err(error) = manager.start_core().await
            {
                logging!(
                    error,
                    Type::System,
                    "Failed to restart the core after the update install failed: {error:#}"
                );
            }
            result
        }))
    }

    /// Installs `version` for the update dialog, reusing the cache when it holds that version.
    /// A changed offer must be confirmed again before downloading or installing it.
    pub async fn install_update(
        &self,
        app_handle: &tauri::AppHandle,
        version: &str,
        on_event: impl Fn(DownloadEvent) + Sync,
    ) -> Result<InstallUpdateOutcome> {
        let cancel = CancellationToken::new();
        {
            let mut slot = self.manual_cancel.lock();
            anyhow::ensure!(slot.is_none(), "an update install is already in progress");
            *slot = Some(cancel.clone());
        }
        let prepared = tokio::select! {
            prepared = self.prepare_install(app_handle, version, &on_event) => Some(prepared),
            () = cancel.cancelled() => None,
        };
        // `cancel_download` cancels under the lock, so once the token is taken back its state is
        // final; a cancel during the last synchronous poll of `prepare_install` still wins.
        self.manual_cancel.lock().take();
        let Some(prepared) = prepared.filter(|_| !cancel.is_cancelled()).transpose()? else {
            logging!(info, Type::System, "Update v{version} cancelled");
            return Ok(InstallUpdateOutcome::Cancelled);
        };
        let Some((update, bytes)) = prepared else {
            return Ok(InstallUpdateOutcome::UpdateChanged);
        };

        logging!(info, Type::System, "Installing update v{version}...");
        on_event(DownloadEvent::Installing);
        Self::install(update, bytes).await?;
        Ok(InstallUpdateOutcome::Installed)
    }

    async fn prepare_install(
        &self,
        app_handle: &tauri::AppHandle,
        version: &str,
        on_event: &(impl Fn(DownloadEvent) + Sync),
    ) -> Result<Option<(Update, Vec<u8>)>> {
        let Some(update) = Self::check(app_handle)
            .await?
            .filter(|update| update.version == version)
        else {
            return Ok(None);
        };
        let _download_guard = self.download_lock.lock().await;
        let bytes = match Self::verified_cache(&update).await {
            Some(bytes) => bytes,
            None => download(&update, on_event).await?,
        };
        Ok(Some((update, bytes)))
    }

    pub fn cancel_download(&self) {
        let mut slot = self.manual_cancel.lock();
        if let Some(cancel) = slot.take() {
            cancel.cancel();
        }
    }

    /// Drops the downloaded update and aborts a background download in flight.
    pub async fn discard_pending(&self) {
        let cancel = self.background_cancel.lock().take();
        if let Some(cancel) = cancel {
            cancel.cancel();
        }
        Self::delete_cache().await;
    }
}

impl SilentUpdater {
    async fn check_and_download(&self, app_handle: &tauri::AppHandle) -> Result<()> {
        // Registered before reading the switch, so `discard_pending` either cancels it or ran first.
        let cancel = CancellationToken::new();
        *self.background_cancel.lock() = Some(cancel.clone());
        let auto_check = Config::verge().await.latest_arc().auto_check_update.unwrap_or(true);
        if !auto_check {
            logging!(debug, Type::System, "Silent update skipped: auto_check_update is false");
            return Ok(());
        }

        logging!(info, Type::System, "Silent updater: checking for updates...");

        let updater = Self::updater(app_handle).await?;
        let update = match updater.check().await {
            Ok(Some(update)) => update,
            Ok(None) => {
                logging!(info, Type::System, "Silent updater: no update available");
                return Ok(());
            }
            Err(e) => {
                logging!(warn, Type::System, "Silent updater: check failed: {e}");
                return Err(e.into());
            }
        };

        let version = update.version.as_str();
        logging!(info, Type::System, "Silent updater: update available: v{version}");

        // The updater plugin's version comparator already rejects downgrades;
        // assert it here too so a misconfigured comparator can't silently
        // install an older build.
        let current_version = env!("CARGO_PKG_VERSION");
        if version_lte(version, current_version) && !is_build_to_stable(current_version, version) {
            logging!(
                warn,
                Type::System,
                "Silent updater: remote v{version} is not newer than current v{current_version}, ignoring"
            );
            return Ok(());
        }

        let download_guard = self.download_lock.lock().await;
        // A discard that arrived while waiting for the lock must not start a doomed download.
        if cancel.is_cancelled() {
            return Ok(());
        }

        if Self::verified_cache(&update).await.is_some() {
            logging!(info, Type::System, "Silent updater: v{version} already cached");
        } else {
            logging!(info, Type::System, "Silent updater: downloading v{version}...");
            let downloaded = tokio::select! {
                bytes = download(&update, |_| {}) => Some(bytes),
                () = cancel.cancelled() => None,
            };
            let Some(bytes) = downloaded else {
                logging!(info, Type::System, "Silent updater: download cancelled");
                return Ok(());
            };
            let bytes = bytes?;
            logging!(info, Type::System, "Silent updater: download complete");
            Self::write_cache(bytes, version).await?;
        }
        drop(download_guard);

        // Serialized with `discard_pending` in the verge patch, which holds the same lock;
        // the deletion itself is idempotent, so it runs after the lock.
        let discard = {
            let _config_write = Config::lock_config_write().await;
            cancel.is_cancelled() || !Config::verge().await.latest_arc().auto_check_update.unwrap_or(true)
        };
        if discard {
            logging!(
                info,
                Type::System,
                "Silent updater: auto check was disabled, discarding v{version}"
            );
            Self::delete_cache().await;
            return Ok(());
        }

        logging!(
            info,
            Type::System,
            "Silent updater: v{version} ready to install from the update dialog"
        );
        Ok(())
    }

    pub async fn start_background_check(&self, app_handle: tauri::AppHandle) {
        // Permanent watcher: daily update cycles for the lifetime of the app.
        logging!(info, Type::System, "Silent updater: background task started");

        tokio::time::sleep(std::time::Duration::from_secs(10)).await;

        loop {
            if let Err(e) = self.check_and_download(&app_handle).await {
                logging!(warn, Type::System, "Silent updater: cycle error: {e}");
            }

            // Stagger the daily cycle by up to 2 hours so clients that auto-start
            // together don't hit the update endpoint at the same instant.
            let mut jitter = [0u8; 8];
            let jitter_secs = if getrandom::fill(&mut jitter).is_ok() {
                u64::from_le_bytes(jitter) % (2 * 60 * 60)
            } else {
                0
            };
            tokio::time::sleep(std::time::Duration::from_secs(24 * 60 * 60 + jitter_secs)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CHANNEL_ALPHA, CHANNEL_STABLE, InstallerLimits, guard_installer, guard_installer_with, is_build_to_stable,
        rewrite_channel_endpoint, version_lte,
    };
    use std::io::{Cursor, Write as _};

    #[test]
    fn alpha_channel_rewrites_updater_release_endpoints() {
        let plain = "https://github.com/clash-verge-rev/clash-verge-rev/releases/download/updater/update.json";
        let proxied = "https://gh-proxy.org/https://github.com/clash-verge-rev/clash-verge-rev/releases/download/updater/update-proxy.json";

        assert_eq!(
            rewrite_channel_endpoint(plain, CHANNEL_ALPHA).expect("alpha endpoint"),
            "https://github.com/clash-verge-rev/clash-verge-rev/releases/download/updater-alpha/update.json"
        );
        assert_eq!(
            rewrite_channel_endpoint(plain, CHANNEL_STABLE).expect("stable endpoint"),
            plain
        );
        assert_eq!(
            rewrite_channel_endpoint(proxied, CHANNEL_ALPHA).expect("proxied alpha endpoint"),
            "https://gh-proxy.org/https://github.com/clash-verge-rev/clash-verge-rev/releases/download/updater-alpha/update-proxy.json"
        );
        assert!(
            rewrite_channel_endpoint("https://example.invalid/update.json", CHANNEL_ALPHA).is_err(),
            "alpha channel must not silently fall back to a stable custom endpoint"
        );
    }

    #[test]
    fn is_build_to_stable_matches_build_metadata_to_the_same_base() {
        assert!(is_build_to_stable("2.4.3+5", "2.4.3"));
        assert!(!is_build_to_stable("2.4.3+5", "2.4.4"));
        assert!(!is_build_to_stable("2.4.3", "2.4.3"));
        assert!(!is_build_to_stable("2.4.3-beta+5", "2.4.3"));
    }

    #[test]
    fn version_lte_orders_prerelease_versions() {
        assert!(!version_lte("2.6.0-rc.1", "2.6.0-rc"));
        assert!(version_lte("2.6.0-rc", "2.6.0"));
        assert!(!version_lte("2.6.0", "2.6.0-rc"));
        assert!(version_lte("2.6.0-rc.1", "2.6.0-rc.1"));
        assert!(!version_lte("2.6.0-rc.2", "2.6.0-rc.1"));
    }

    fn zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file(*name, options).expect("start entry");
            writer.write_all(data).expect("write entry");
        }
        writer.finish().expect("finish zip").into_inner()
    }

    #[test]
    fn a_plain_installer_passes() {
        assert!(guard_installer(&zip_bytes(&[("app/app.exe", b"binary")])).is_ok());
    }

    #[test]
    fn a_non_zip_payload_is_passed_through() {
        assert!(guard_installer(b"not a zip").is_ok());
    }

    #[test]
    fn an_entry_that_escapes_the_root_is_rejected() {
        let bytes = zip_bytes(&[("../escape.exe", b"binary")]);
        assert!(guard_installer(&bytes).is_err());
    }

    #[test]
    fn a_symlink_entry_is_rejected() {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .add_symlink("link", "/etc/passwd", zip::write::SimpleFileOptions::default())
            .expect("add symlink");
        let bytes = writer.finish().expect("finish zip").into_inner();
        assert!(guard_installer(&bytes).is_err());
    }

    #[test]
    fn privileged_mode_bits_are_rejected() {
        let mut bytes = zip_bytes(&[("app/app.exe", b"binary")]);
        let central = bytes
            .windows(4)
            .position(|window| window == b"PK\x01\x02")
            .expect("central directory header");
        bytes[central + 38..central + 42].copy_from_slice(&(0o4755u32 << 16).to_le_bytes());
        assert!(guard_installer(&bytes).is_err());
    }

    #[test]
    fn an_oversized_declared_size_is_rejected() {
        let bytes = zip_bytes(&[("app/app.exe", &[b'x'; 16])]);
        let limits = InstallerLimits {
            bytes: usize::MAX,
            entries: 10,
            entry_bytes: 8,
            total_bytes: u64::MAX,
        };
        assert!(guard_installer_with(&bytes, limits).is_err());
    }

    #[test]
    fn an_oversized_total_is_rejected() {
        let bytes = zip_bytes(&[("app/app.exe", &[b'x'; 16])]);
        let limits = InstallerLimits {
            bytes: usize::MAX,
            entries: 10,
            entry_bytes: u64::MAX,
            total_bytes: 8,
        };
        assert!(guard_installer_with(&bytes, limits).is_err());
    }

    #[test]
    fn an_installer_over_the_byte_cap_is_rejected() {
        let bytes = zip_bytes(&[("app/app.exe", b"binary")]);
        let limits = InstallerLimits {
            bytes: 4,
            entries: 10,
            entry_bytes: u64::MAX,
            total_bytes: u64::MAX,
        };
        assert!(guard_installer_with(&bytes, limits).is_err());
    }
}
