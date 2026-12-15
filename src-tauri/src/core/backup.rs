use super::webdav::{Auth, Client, ClientBuilder, ListFile, parse_webdav_list};
use crate::constants::files::DNS_CONFIG;
use crate::{config::Config, process::AsyncHandler, utils::dirs};
use anyhow::Error;
use arc_swap::{ArcSwap, ArcSwapOption};
use backon::{ConstantBuilder, Retryable as _};
use clash_verge_backup_archive::BackupWriter;
use clash_verge_logging::{Type, logging};
use std::{
    collections::HashMap,
    env::{consts::OS, temp_dir},
    io::Write as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{fs, io::AsyncWriteExt as _, time::timeout};
use tristr::alias::String;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

const TIMEOUT_UPLOAD: u64 = 300;
const TIMEOUT_DOWNLOAD: u64 = 300;
const TIMEOUT_LIST: u64 = 30;
const TIMEOUT_DELETE: u64 = 30;

const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;
const MAX_LIST_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LIST_ENTRIES: usize = 4096;

/// Accumulates a streamed response size and rejects bodies beyond `limit`.
fn grow_body_size(current: u64, chunk_len: usize, limit: u64) -> Result<u64, Error> {
    let next = current
        .checked_add(chunk_len as u64)
        .ok_or_else(|| anyhow::anyhow!("WebDAV response size overflowed"))?;
    if next > limit {
        return Err(anyhow::anyhow!("WebDAV response exceeds the {limit} byte limit"));
    }
    Ok(next)
}

#[derive(Clone)]
struct WebDavConfig {
    url: String,
    username: String,
    password: String,
}

#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq)]
enum Operation {
    Upload,
    Download,
    List,
    Delete,
}

impl Operation {
    const fn timeout(&self) -> u64 {
        match self {
            Self::Upload => TIMEOUT_UPLOAD,
            Self::Download => TIMEOUT_DOWNLOAD,
            Self::List => TIMEOUT_LIST,
            Self::Delete => TIMEOUT_DELETE,
        }
    }
}

pub struct WebDavClient {
    config: ArcSwapOption<WebDavConfig>,
    clients: ArcSwap<HashMap<Operation, Client>>,
    generation: AtomicU64,
    sync: Mutex<()>,
}

impl WebDavClient {
    pub fn global() -> &'static Self {
        static WEBDAV_CLIENT: OnceLock<WebDavClient> = OnceLock::new();
        WEBDAV_CLIENT.get_or_init(|| Self {
            config: ArcSwapOption::new(None),
            clients: ArcSwap::new(Arc::new(HashMap::new())),
            generation: AtomicU64::new(0),
            sync: Mutex::new(()),
        })
    }

    async fn get_client(&self, op: Operation) -> Result<Client, Error> {
        loop {
            let generation = self.generation.load(Ordering::SeqCst);
            {
                let _guard = self.sync.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let clients_map = self.clients.load();
                if let Some(client) = clients_map.get(&op) {
                    return Ok(client.clone());
                }
            }

            let config = {
                let existing_config = {
                    let _guard = self.sync.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    self.config.load_full()
                };

                if let Some(cfg_arc) = existing_config {
                    (*cfg_arc).clone()
                } else {
                    let verge = Config::verge().await.data_arc();
                    let webdav_url = verge.webdav_url.clone();
                    let webdav_username = verge.webdav_username.clone();
                    // Keychain first; the encrypted config field is a legacy fallback
                    // for installs without a secret service.
                    let webdav_password =
                        crate::utils::keychain::get_webdav_password().or_else(|| verge.webdav_password.clone());
                    if webdav_url.is_none() || webdav_username.is_none() || webdav_password.is_none() {
                        let msg: String =
                            "Unable to create web dav client, please make sure the webdav config is correct".into();
                        return Err(anyhow::Error::msg(msg));
                    }

                    let config = WebDavConfig {
                        url: webdav_url.unwrap_or_default().trim_end_matches('/').into(),
                        username: webdav_username.unwrap_or_default(),
                        password: webdav_password.unwrap_or_default(),
                    };

                    let _guard = self.sync.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                    if self.generation.load(Ordering::SeqCst) != generation {
                        continue;
                    }
                    if let Some(existing) = self.config.load_full() {
                        (*existing).clone()
                    } else {
                        self.config.store(Some(Arc::new(config.clone())));
                        config
                    }
                }
            };

            let client = ClientBuilder::new()
                .set_agent(
                    reqwest::Client::builder()
                        .use_rustls_tls()
                        .timeout(Duration::from_secs(op.timeout()))
                        .user_agent(format!("clash-verge/{APP_VERSION} ({OS} WebDAV-Client)"))
                        .redirect(reqwest::redirect::Policy::custom(|attempt| {
                            if attempt.previous().len() >= 5 {
                                attempt.error("重定向次数过多")
                            } else {
                                attempt.follow()
                            }
                        }))
                        .build()?,
                )
                .set_host(config.url.as_str())
                .set_auth(Auth::Basic(config.username.into(), config.password.into()))
                .build()?;

            // 直接使用 MKCOL；部分服务器的 depth-0 PROPFIND 会误报解码错误。
            if let Err(e) = client.mkcol(dirs::BACKUP_DIR).await {
                let (status_code, message) = (e.status(), e.message());

                // 409 表示父目录不存在，不能按消息启发式处理。
                if status_code == Some(409) {
                    logging!(
                        warn,
                        Type::Backup,
                        "Backup directory cannot be created because its parent folder does not exist"
                    );
                    self.reset();
                    return Err(anyhow::Error::msg(
                        "Failed to create backup directory: parent directory does not exist",
                    ));
                }

                // 405 是标准的已存在响应；部分服务器只在消息里说明。
                let already_exists = status_code == Some(405)
                    || message.is_some_and(|m| {
                        let m = m.to_ascii_lowercase();
                        m.contains("already exist") || m.contains("already taken")
                    });

                if already_exists {
                    logging!(info, Type::Backup, "Backup directory already exists");
                } else {
                    logging!(warn, Type::Backup, "Failed to create backup directory: {}", e);
                    self.reset();
                    return Err(anyhow::Error::msg(format!("Failed to create backup directory: {}", e)));
                }
            } else {
                logging!(info, Type::Backup, "Successfully created backup directory");
            }

            {
                let _guard = self.sync.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                if self.generation.load(Ordering::SeqCst) != generation {
                    continue;
                }
                self.clients.rcu(|clients_map| {
                    let mut new_map = (**clients_map).clone();
                    new_map.insert(op, client.clone());
                    Arc::new(new_map)
                });
            }

            return Ok(client);
        }
    }

    pub fn reset(&self) {
        let _guard = self.sync.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.config.store(None);
        self.clients.store(Arc::new(HashMap::new()));
    }

    pub async fn upload(&self, file_path: PathBuf, file_name: String) -> Result<(), Error> {
        let client = self.get_client(Operation::Upload).await?;
        let webdav_path: String = format!("{}/{}", dirs::BACKUP_DIR, file_name).into();

        let file_content = bytes::Bytes::from(fs::read(&file_path).await?);

        let backoff = ConstantBuilder::default()
            .with_delay(Duration::from_millis(500))
            .with_max_times(1);

        (|| async {
            timeout(
                Duration::from_secs(TIMEOUT_UPLOAD),
                client.put(&webdav_path, file_content.clone()),
            )
            .await??;
            Ok::<(), Error>(())
        })
        .retry(backoff)
        .notify(|err, dur| {
            logging!(warn, Type::Backup, "Upload failed: {err}, retrying in {dur:?}");
        })
        .await
    }

    pub async fn download(&self, filename: &str, storage_path: &Path) -> Result<(), Error> {
        let client = self.get_client(Operation::Download).await?;
        let path = format!("{}/{}", dirs::BACKUP_DIR, filename);

        let fut = async {
            let mut response = client.get(path.as_str()).await?;
            let mut file = fs::File::create(storage_path).await?;
            let mut downloaded: u64 = 0;
            while let Some(chunk) = response.chunk().await? {
                downloaded = grow_body_size(downloaded, chunk.len(), MAX_DOWNLOAD_BYTES)?;
                file.write_all(&chunk).await?;
            }
            file.flush().await?;
            Ok::<(), Error>(())
        };

        match timeout(Duration::from_secs(TIMEOUT_DOWNLOAD), fut).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(err)) => {
                let _ = fs::remove_file(storage_path).await;
                Err(err)
            }
            Err(err) => {
                let _ = fs::remove_file(storage_path).await;
                Err(err.into())
            }
        }
    }

    pub async fn list(&self) -> Result<Vec<ListFile>, Error> {
        let client = self.get_client(Operation::List).await?;
        let path = format!("{}/", dirs::BACKUP_DIR);

        let fut = async {
            let mut response = client.list_raw(path.as_str()).await?;
            let status = response.status();
            if !status.is_success() {
                return Err(anyhow::anyhow!(
                    "WebDAV list request failed with status {status}, expected 207"
                ));
            }

            let mut body = Vec::new();
            let mut received: u64 = 0;
            while let Some(chunk) = response.chunk().await? {
                received = grow_body_size(received, chunk.len(), MAX_LIST_BYTES)?;
                body.extend_from_slice(&chunk);
            }
            let xml = std::string::String::from_utf8(body)
                .map_err(|_| anyhow::anyhow!("WebDAV list response is not valid UTF-8"))?;
            let files = parse_webdav_list(&xml)?;
            if files.len() > MAX_LIST_ENTRIES {
                return Err(anyhow::anyhow!(
                    "WebDAV list returned more than {MAX_LIST_ENTRIES} entries"
                ));
            }
            Ok::<Vec<ListFile>, Error>(files)
        };

        timeout(Duration::from_secs(TIMEOUT_LIST), fut).await?
    }

    pub async fn delete(&self, file_name: &str) -> Result<(), Error> {
        let client = self.get_client(Operation::Delete).await?;
        let path = format!("{}/{}", dirs::BACKUP_DIR, file_name);

        let fut = client.delete(&path);
        timeout(Duration::from_secs(TIMEOUT_DELETE), fut).await??;
        Ok(())
    }
}

/// Temporary backup archive that removes itself on drop unless explicitly persisted.
pub struct TempBackupFile {
    path: PathBuf,
    persisted: bool,
}

impl TempBackupFile {
    const fn new(path: PathBuf) -> Self {
        Self { path, persisted: false }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Keeps the file after the guard is dropped, for example when it was renamed elsewhere.
    pub fn persist(mut self) -> PathBuf {
        self.persisted = true;
        self.path.clone()
    }

    /// Removes the file now and disarms the guard.
    pub fn remove(mut self) -> std::io::Result<()> {
        self.persisted = true;
        std::fs::remove_file(&self.path)
    }
}

impl Drop for TempBackupFile {
    fn drop(&mut self) {
        if !self.persisted {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Creates an unpredictable, private temporary archive so a pre-planted path cannot be reused.
fn create_temp_backup_file() -> Result<(PathBuf, std::fs::File), Error> {
    let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d_%H-%M-%S").to_string();
    loop {
        let path = temp_dir().join(format!("{OS}-backup-{now}-{}.zip", nanoid::nanoid!()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }

        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(err) => return Err(err.into()),
        }
    }
}

#[tracing::instrument(name = "create_backup", skip_all, level = "debug")]
pub async fn create_backup() -> Result<(String, TempBackupFile), Error> {
    // Keep the profile index and bodies consistent while the blocking task reads them.
    let _profile_guard = crate::config::profile_storage::read().await?;
    AsyncHandler::spawn_blocking(create_backup_sync)
        .await
        .map_err(|join| anyhow::anyhow!("backup task failed: {join}"))?
}

fn create_backup_sync() -> Result<(String, TempBackupFile), Error> {
    let now = jiff::ZonedDateTime::now().strftime("%Y-%m-%d_%H-%M-%S").to_string();
    let zip_file_name: String = format!("{OS}-backup-{now}.zip").into();
    let (zip_path, file) = create_temp_backup_file()?;
    let temporary = TempBackupFile::new(zip_path);

    let mut archive = BackupWriter::new(file)?;

    if let Ok(entries) = std::fs::read_dir(dirs::app_profiles_dir()?) {
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() {
                let file_name_os = entry.file_name();
                let file_name = file_name_os
                    .to_str()
                    .ok_or_else(|| anyhow::Error::msg("Invalid file name encoding"))?;
                archive.start_profile(file_name)?.write_all(&std::fs::read(&path)?)?;
            }
        }
    }
    let profile_index = std::fs::read(dirs::profiles_path()?)?;
    archive
        .start_file(dirs::CLASH_CONFIG)?
        .write_all(&std::fs::read(dirs::clash_path()?)?)?;

    let verge_text = std::fs::read_to_string(dirs::verge_path()?)?;
    let mut verge_config: serde_json::Value = clash_verge_yaml::from_str(&verge_text)?;
    if let Some(obj) = verge_config.as_object_mut() {
        obj.remove("webdav_username");
        obj.remove("webdav_password");
        obj.remove("webdav_url");
        obj.remove("startup_script");
    }
    archive
        .start_file(dirs::VERGE_CONFIG)?
        .write_all(clash_verge_yaml::to_string(&verge_config)?.as_bytes())?;

    let dns_config_path = dirs::app_home_dir()?.join(DNS_CONFIG);
    if dns_config_path.exists() {
        archive
            .start_file(DNS_CONFIG)?
            .write_all(&std::fs::read(&dns_config_path)?)?;
    }

    archive.start_file(dirs::PROFILE_YAML)?.write_all(&profile_index)?;
    archive.finish()?;
    Ok((zip_file_name, temporary))
}

#[cfg(test)]
mod tests {
    use super::{TempBackupFile, create_temp_backup_file, grow_body_size};

    #[test]
    fn webdav_body_size_limit_rejects_oversized_responses() -> anyhow::Result<()> {
        assert_eq!(grow_body_size(0, 4, 10)?, 4);
        assert_eq!(grow_body_size(6, 4, 10)?, 10);
        assert!(grow_body_size(10, 1, 10).is_err());
        assert!(grow_body_size(u64::MAX, 1, u64::MAX).is_err());
        assert!(grow_body_size(0, 0, 0).is_ok());
        Ok(())
    }

    #[test]
    fn temporary_backup_files_are_unique_private_and_cleaned_up() -> anyhow::Result<()> {
        let (first_path, first_file) = create_temp_backup_file()?;
        let (second_path, second_file) = create_temp_backup_file()?;
        assert_ne!(first_path, second_path);

        #[cfg(unix)]
        for path in [&first_path, &second_path] {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(path)?.permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "temporary backup must not be readable by other users");
        }

        drop(first_file);
        drop(second_file);

        drop(TempBackupFile::new(first_path.clone()));
        assert!(
            !first_path.exists(),
            "dropping the guard must remove the temporary file"
        );

        let persisted = TempBackupFile::new(second_path).persist();
        assert!(persisted.exists(), "persisting must keep the temporary file");
        std::fs::remove_file(persisted)?;
        Ok(())
    }
}
