use super::{CmdResult, CommandFailure};
use crate::{
    cmd::StringifyErr as _,
    config::Config,
    core::{
        handle::Handle,
        proxy_view::{GroupScope, ProxyViewBuilder, ProxyViewInput, ProxyViewV1},
    },
};
use clash_verge_yaml::Mapping;
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Mutex, OnceLock},
};

fn selection_error(error: anyhow::Error) -> CommandFailure {
    if error.is::<crate::feat::UnavailableChainNode>() {
        CommandFailure::coded("PROXY_CHAIN_UNAVAILABLE", error)
    } else {
        CommandFailure::plain(error)
    }
}

#[tauri::command]
#[specta::specta]
pub async fn set_proxy_chain(
    profile_uid: String,
    group_names: Vec<tristr::alias::String>,
    action: crate::feat::ChainAction,
) -> CmdResult<Vec<tristr::alias::String>> {
    crate::feat::set_proxy_chain(&profile_uid, &group_names, action)
        .await
        .map_err(selection_error)
}

#[tauri::command]
#[specta::specta]
pub async fn switch_proxy_node(group_name: String, proxy_name: String, unfix: bool) -> CmdResult<()> {
    crate::feat::switch_proxy_node(&group_name, &proxy_name, unfix)
        .await
        .map_err(selection_error)
}

type GroupLayout = (Vec<String>, BTreeMap<String, GroupScope>);

static GROUP_LAYOUT_CACHE: OnceLock<Mutex<Option<(u64, GroupLayout)>>> = OnceLock::new();

fn runtime_group_order(config: Option<&Mapping>) -> Vec<String> {
    let mut seen = HashSet::new();

    config
        .and_then(|config| config.get("proxy-groups"))
        .and_then(|groups| groups.as_sequence())
        .into_iter()
        .flatten()
        .filter_map(|group| group.get("name"))
        .filter_map(|name| name.as_str())
        .filter(|name| !name.is_empty() && *name != "GLOBAL")
        .filter(|name| seen.insert(*name))
        .map(str::to_owned)
        .collect()
}

/// Mirrors Mihomo: `include-all`/`include-all-providers` replace `use` with every provider, sorted.
fn runtime_group_scopes(config: Option<&Mapping>) -> BTreeMap<String, GroupScope> {
    let Some(config) = config else {
        return BTreeMap::new();
    };
    let mut all_providers = config
        .get("proxy-providers")
        .and_then(|providers| providers.as_mapping())
        .into_iter()
        .flat_map(|providers| providers.keys())
        .filter_map(|name| name.as_str())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    all_providers.sort();
    let flag = |group: &Mapping, key: &str| group.get(key).and_then(|value| value.as_bool()) == Some(true);

    config
        .get("proxy-groups")
        .and_then(|groups| groups.as_sequence())
        .into_iter()
        .flatten()
        .filter_map(|group| group.as_mapping())
        .filter_map(|group| {
            let name = group.get("name")?.as_str()?.to_owned();
            let providers = if flag(group, "include-all") || flag(group, "include-all-providers") {
                all_providers.clone()
            } else {
                group
                    .get("use")
                    .and_then(|providers| providers.as_sequence())
                    .into_iter()
                    .flatten()
                    .filter_map(|provider| provider.as_str())
                    .map(str::to_owned)
                    .collect()
            };
            let exclude_types = group
                .get("exclude-type")
                .and_then(|types| types.as_str())
                .filter(|types| !types.is_empty())
                .map_or_default(|types| types.split('|').map(str::to_owned).collect());
            Some((
                name,
                GroupScope {
                    providers,
                    exclude_types,
                },
            ))
        })
        .collect()
}

/// The order and scopes are pure functions of the generated config, whose
/// `revision` bumps on every mutation. The proxies page polls every 15 s, so the
/// walk (and the per-`include-all` provider clone) is cached across polls.
fn derived_group_layout(revision: u64, config: Option<&Mapping>) -> GroupLayout {
    let cache = GROUP_LAYOUT_CACHE.get_or_init(Default::default);

    if let Ok(cache) = cache.lock()
        && let Some((cached_revision, layout)) = cache.as_ref()
        && *cached_revision == revision
    {
        return layout.clone();
    }

    let layout = (runtime_group_order(config), runtime_group_scopes(config));
    if let Ok(mut cache) = cache.lock() {
        *cache = Some((revision, layout.clone()));
    }
    layout
}

#[tauri::command]
#[specta::specta]
pub async fn get_proxy_view() -> CmdResult<ProxyViewV1> {
    let runtime = Config::runtime().await;
    let latest_runtime = runtime.latest_arc();
    let (runtime_group_order, group_scopes) =
        derived_group_layout(latest_runtime.revision, latest_runtime.config.as_ref());

    let mihomo = Handle::mihomo();
    let (proxies, providers) = tokio::join!(crate::feat::selectable_proxies(), mihomo.get_proxy_providers());
    let proxies = proxies.stringify_err()?;

    Ok(ProxyViewBuilder::build(ProxyViewInput {
        runtime_group_order,
        group_scopes,
        proxies,
        providers: providers.ok(),
    }))
}
