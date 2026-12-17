use crate::core::notify::NoticeStatus;
mod chain;
pub mod field;
pub(crate) mod proxy_chain;
mod script;
pub mod seq;

use crate::config::dns::{DnsOverrideState, dns_override_source};
use crate::core::handle::Handle;
use crate::utils::dirs;
use crate::{
    config::{Config, IProfiles, IVerge, PrfItem, profiles::current_mapping},
    constants,
    utils::tmpl,
};
use anyhow::{Context as _, Result};
use clash_verge_config_render::seq::SeqMap;
use clash_verge_config_render::{
    ChainItem, ChainType, RenderProfile, RenderSettings, RenderedConfig, ResultLog, ScriptOutcome, render,
};
use clash_verge_yaml::{Mapping, Value};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use tokio::fs;
use tristr::alias::String;

type EnhancedProfile = (Mapping, HashSet<String>, HashMap<String, ResultLog>, DnsOverrideState);
#[derive(Debug)]
struct ConfigValues {
    clash_config: Mapping,
    enable_tun: bool,
    enable_builtin: bool,
    socks_enabled: bool,
    http_enabled: bool,
    enable_dns_settings: bool,
    dns_override_confirmation: Option<String>,
    enable_external_controller: bool,
    /// `ipv6_mode: auto` detected no usable physical IPv6; DNS must not advertise it either.
    ipv6_auto_ipv4_only: bool,
    #[cfg(not(target_os = "windows"))]
    redir_enabled: bool,
    #[cfg(target_os = "linux")]
    tproxy_enabled: bool,
}

fn default_render_profile() -> RenderProfile {
    let chain = |uid: &str, data: ChainType| Arc::new(ChainItem { uid: uid.into(), data });

    RenderProfile {
        config: Mapping::new(),
        merge_item: chain("", ChainType::Merge(Arc::new(Mapping::new()))),
        script_item: chain("", ChainType::Script(tmpl::ITEM_SCRIPT.into())),
        rules_item: chain("", ChainType::Rules(SeqMap::default())),
        proxies_item: chain("", ChainType::Proxies(SeqMap::default())),
        groups_item: chain("", ChainType::Groups(SeqMap::default())),
        global_merge: chain("Merge", ChainType::Merge(Arc::new(Mapping::new()))),
        global_script: chain("Script", ChainType::Script(tmpl::ITEM_SCRIPT.into())),
        profile_name: Default::default(),
    }
}

async fn chain_item_or_default(item: Option<&PrfItem>, default_item: Arc<ChainItem>) -> Arc<ChainItem> {
    match item {
        Some(item) => chain::from_profile(item).await.unwrap_or(default_item),
        None => default_item,
    }
}

async fn get_config_values(profile_uid: &str) -> ConfigValues {
    let clash = Config::clash().await;
    let clash_arc = clash.latest_arc();
    let mut clash_config = clash_arc.0.clone();
    drop(clash_arc);
    drop(clash);

    let verge = Config::verge().await;

    let verge_arc = verge.latest_arc();
    let IVerge {
        ref enable_tun_mode,
        ref enable_builtin_enhanced,
        ref verge_socks_enabled,
        ref verge_http_enabled,
        ref enable_external_controller,
        ..
    } = **verge_arc;
    let enable_external_controller = enable_external_controller.unwrap_or(false);
    let dns_settings = verge_arc.dns_settings_for(profile_uid);
    let dns_override_confirmation = dns_settings.confirmation;
    // The GUI owns the effective top-level switch; profiles cannot see the persisted mode.
    let ipv6_mode = verge_arc.ipv6_mode.clone();
    let legacy_ipv6 = clash_config.get("ipv6").and_then(Value::as_bool).unwrap_or(true);
    let effective_ipv6 = crate::core::ipv6::effective_ipv6(ipv6_mode.as_deref(), legacy_ipv6);
    let ipv6_auto_ipv4_only = crate::core::ipv6::is_auto(ipv6_mode.as_deref()) && !effective_ipv6;
    clash_config.insert(Value::from("ipv6"), Value::from(effective_ipv6));

    let (enable_tun, enable_builtin, socks_enabled, http_enabled, enable_dns_settings) = (
        enable_tun_mode.unwrap_or(false),
        enable_builtin_enhanced.unwrap_or(true),
        verge_socks_enabled.unwrap_or(false),
        verge_http_enabled.unwrap_or(false),
        dns_settings.enabled,
    );

    #[cfg(not(target_os = "windows"))]
    let redir_enabled = verge_arc.verge_redir_enabled.unwrap_or(false);

    #[cfg(target_os = "linux")]
    let tproxy_enabled = verge_arc.verge_tproxy_enabled.unwrap_or(false);

    drop(verge_arc);
    drop(verge);

    ConfigValues {
        clash_config,
        enable_tun,
        enable_builtin,
        socks_enabled,
        http_enabled,
        enable_dns_settings,
        dns_override_confirmation,
        enable_external_controller,
        ipv6_auto_ipv4_only,
        #[cfg(not(target_os = "windows"))]
        redir_enabled,
        #[cfg(target_os = "linux")]
        tproxy_enabled,
    }
}

#[allow(
    clippy::cognitive_complexity,
    reason = "single pass over profile items keeps the fallback order visible"
)]
async fn collect_profile_items(profiles: &IProfiles) -> Result<RenderProfile> {
    let current_profile_uid = match profiles.current.clone() {
        Some(uid) => uid,
        None => return Ok(default_render_profile()),
    };

    let current = current_mapping(profiles)
        .await
        .with_context(|| format!("failed to read current profile \"{current_profile_uid}\""))?;

    let current_item = match profiles.get_item(&current_profile_uid) {
        Ok(item) => item,
        Err(err) => {
            return Err(err).with_context(|| format!("failed to get current profile \"{current_profile_uid}\""));
        }
    };

    let merge_uid = current_item.current_merge().cloned().unwrap_or_else(|| "Merge".into());
    let script_uid = current_item
        .current_script()
        .cloned()
        .unwrap_or_else(|| "Script".into());
    let rules_uid = current_item.current_rules().cloned().unwrap_or_else(|| "Rules".into());
    let proxies_uid = current_item
        .current_proxies()
        .cloned()
        .unwrap_or_else(|| "Proxies".into());
    let groups_uid = current_item
        .current_groups()
        .cloned()
        .unwrap_or_else(|| "Groups".into());

    let name = current_item.name.clone().unwrap_or_default();

    let RenderProfile {
        merge_item: default_merge,
        script_item: default_script,
        rules_item: default_rules,
        proxies_item: default_proxies,
        groups_item: default_groups,
        global_merge: default_global_merge,
        global_script: default_global_script,
        ..
    } = default_render_profile();

    let (merge_item, script_item, rules_item, proxies_item, groups_item, global_merge, global_script) = tokio::join!(
        chain_item_or_default(profiles.get_item(&merge_uid).ok(), default_merge),
        chain_item_or_default(profiles.get_item(&script_uid).ok(), default_script),
        chain_item_or_default(profiles.get_item(&rules_uid).ok(), default_rules),
        chain_item_or_default(profiles.get_item(&proxies_uid).ok(), default_proxies),
        chain_item_or_default(profiles.get_item(&groups_uid).ok(), default_groups),
        chain_item_or_default(profiles.get_item("Merge").ok(), default_global_merge),
        chain_item_or_default(profiles.get_item("Script").ok(), default_global_script),
    );

    Ok(RenderProfile {
        config: current,
        merge_item,
        script_item,
        rules_item,
        proxies_item,
        groups_item,
        global_merge,
        global_script,
        profile_name: name,
    })
}

/// Runs a profile script through the app's engine; the renderer only supplies the extension point.
async fn execute_script(script: std::string::String, config: Mapping, name: std::string::String) -> ScriptOutcome {
    let name: tristr::alias::String = name.into();
    let (config, changed_keys, logs) = script::use_script(script, config, &name).await;

    ScriptOutcome {
        config,
        changed_keys,
        logs,
    }
}

async fn read_dns_settings(enable_dns_settings: bool) -> Option<Mapping> {
    if enable_dns_settings && let Ok(app_dir) = dirs::app_home_dir() {
        let dns_path = app_dir.join(constants::files::DNS_CONFIG);

        if dns_path.exists()
            && let Ok(dns_yaml) = fs::read_to_string(&dns_path).await
            && let Ok(dns_config) = clash_verge_yaml::from_str::<Mapping>(&dns_yaml)
        {
            return Some(dns_config);
        }
    }

    None
}

struct DiscardedKeysNotice {
    pending: Option<std::string::String>,
    last: Vec<std::string::String>,
}

static DISCARDED_KEYS_NOTICE: Mutex<DiscardedKeysNotice> = Mutex::new(DiscardedKeysNotice {
    pending: None,
    last: Vec::new(),
});

pub(crate) fn take_discarded_keys_notice() -> Option<std::string::String> {
    DISCARDED_KEYS_NOTICE.lock().pending.take()
}

/// One notice per distinct set, so regenerations with unchanged extensions stay quiet.
fn notify_discarded_keys(keys: Vec<std::string::String>) {
    let mut notice = DISCARDED_KEYS_NOTICE.lock();
    if notice.last == keys {
        return;
    }
    let should_notify = !keys.is_empty();
    if should_notify {
        notice.pending = Some(keys.join(", "));
    }
    notice.last = keys;
    drop(notice);

    if should_notify {
        Handle::notice(NoticeStatus::EnhanceDiscardedKeys, "");
    }
}

/// Returns the enhanced profile, its original keys, script logs, and DNS override decision.
#[tracing::instrument(name = "enhance", skip_all, level = "debug")]
pub async fn enhance(profiles: &IProfiles) -> Result<EnhancedProfile> {
    let profile_uid = profiles.current.as_deref().unwrap_or_default();
    let cfg_vals = get_config_values(profile_uid).await;
    let ConfigValues {
        clash_config,
        enable_tun,
        enable_builtin,
        socks_enabled,
        http_enabled,
        enable_dns_settings,
        dns_override_confirmation,
        enable_external_controller,
        ipv6_auto_ipv4_only,
        #[cfg(not(target_os = "windows"))]
        redir_enabled,
        #[cfg(target_os = "linux")]
        tproxy_enabled,
    } = cfg_vals;

    let profile = collect_profile_items(profiles).await?;
    let dns_override = DnsOverrideState::new(
        profile_uid,
        dns_override_source(profile_uid, &profile.config)?,
        enable_dns_settings,
        dns_override_confirmation,
    );
    let dns_config = read_dns_settings(dns_override.enabled).await;

    let settings = RenderSettings {
        clash_config,
        enable_tun,
        enable_builtin,
        socks_enabled,
        http_enabled,
        enable_external_controller,
        ipv6_auto_ipv4_only,
        #[cfg(not(target_os = "windows"))]
        redir_enabled,
        #[cfg(target_os = "linux")]
        tproxy_enabled,
    };

    let RenderedConfig {
        mut config,
        exists_keys,
        logs,
        discarded_keys,
    } = render(profile, settings, dns_config, execute_script).await;
    if let Ok(item) = profiles.get_item(profile_uid) {
        proxy_chain::apply(&mut config, item);
    }
    notify_discarded_keys(discarded_keys);

    Ok((config, exists_keys, logs, dns_override))
}
