use super::seq::parse_groups_override;
use crate::{config::PrfItem, utils::help};
use clash_verge_config_render::seq::SeqMap;
use clash_verge_config_render::{ChainItem, ChainType};
use clash_verge_logging::{Type, logging};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};
use std::time::SystemTime;
use tokio::fs;

struct CachedChain {
    mtime: SystemTime,
    len: u64,
    item: Arc<ChainItem>,
}

static CHAIN_CACHE: LazyLock<Mutex<HashMap<PathBuf, CachedChain>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Reads a profile file into its override-chain item, reusing the parse while the file is unchanged.
pub async fn from_profile(item: &PrfItem) -> Option<Arc<ChainItem>> {
    let itype = item.itype.as_ref()?.as_str();
    let file = item.file.clone()?;
    let uid = item.uid.clone().unwrap_or_else(|| "".into());
    let path = crate::config::profiles::profile_file_path(file.as_str()).ok()?;

    let meta = fs::metadata(&path).await.ok()?;
    let (mtime, len) = (meta.modified().ok()?, meta.len());
    if let Some(cached) = CHAIN_CACHE.lock().get(&path)
        && cached.mtime == mtime
        && cached.len == len
    {
        return Some(Arc::clone(&cached.item));
    }

    let loaded = match itype {
        "script" => match fs::read_to_string(&path).await {
            Ok(content) => Some(Arc::new(ChainItem {
                uid,
                data: ChainType::Script(content.into()),
            })),
            Err(error) => {
                logging!(
                    warn,
                    Type::Config,
                    "failed to read script file {}: {error:#}",
                    path.display()
                );
                None
            }
        },
        "merge" => match help::read_mapping_cached(&path).await {
            Ok(mapping) => Some(Arc::new(ChainItem {
                uid,
                data: ChainType::Merge(mapping),
            })),
            Err(error) => {
                logging!(
                    warn,
                    Type::Config,
                    "failed to read merge file {}: {error:#}",
                    path.display()
                );
                None
            }
        },
        "groups" => match fs::read_to_string(&path)
            .await
            .map_err(anyhow::Error::from)
            .and_then(|content| parse_groups_override(&content).map_err(anyhow::Error::from))
        {
            Ok(seq_map) => Some(Arc::new(ChainItem {
                uid,
                data: ChainType::Groups(seq_map),
            })),
            Err(error) => {
                logging!(
                    warn,
                    Type::Config,
                    "failed to read chain file {}: {error:#}",
                    path.display()
                );
                None
            }
        },
        "rules" | "proxies" => match help::read_yaml::<SeqMap>(&path).await {
            Ok(seq_map) => {
                let data = if itype == "rules" {
                    ChainType::Rules(seq_map)
                } else {
                    ChainType::Proxies(seq_map)
                };
                Some(Arc::new(ChainItem { uid, data }))
            }
            Err(error) => {
                logging!(
                    warn,
                    Type::Config,
                    "failed to read chain file {}: {error:#}",
                    path.display()
                );
                None
            }
        },
        _ => None,
    }?;

    CHAIN_CACHE.lock().insert(
        path,
        CachedChain {
            mtime,
            len,
            item: Arc::clone(&loaded),
        },
    );
    Some(loaded)
}
