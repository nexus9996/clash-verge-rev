use super::CmdResult;
use crate::{
    cmd::StringifyErr as _,
    config::{Config, runtime::IRuntime},
    core::CoreManager,
    utils::yaml_emitter,
};
use anyhow::{Context as _, anyhow};
use clash_verge_draft::SharedDraft;
use serde::ser::SerializeMap as _;
use std::collections::{HashMap, HashSet};

/// Bulky sections the frontend reads from mihomo APIs instead of Runtime Config.
const IPC_OMITTED_KEYS: &[&str] = &["rules", "rule-providers", "proxy-providers", "proxy-groups"];

/// Serializes only the runtime config the frontend consumes, borrowing the committed snapshot.
#[derive(specta::Type)]
#[specta(inline, type = crate::ipc::YamlMapping)]
pub struct RuntimeConfigView(SharedDraft<IRuntime>);

impl serde::Serialize for RuntimeConfigView {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(config) = self.0.config.as_ref() else {
            return serializer.serialize_none();
        };
        let mut map = serializer.serialize_map(Some(config.len().saturating_sub(IPC_OMITTED_KEYS.len())))?;
        for (key, value) in config {
            if key.as_str().is_some_and(|key| IPC_OMITTED_KEYS.contains(&key)) {
                continue;
            }
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

#[tauri::command]
#[specta::specta]
#[tracing::instrument(name = "ipc_get_runtime_config", skip_all, level = "debug")]
pub async fn get_runtime_config() -> CmdResult<Option<RuntimeConfigView>> {
    let runtime = Config::runtime().await.latest_arc();
    if runtime.config.is_none() {
        return Ok(None);
    }
    Ok(Some(RuntimeConfigView(runtime)))
}

#[tauri::command]
#[specta::specta]
#[tracing::instrument(name = "ipc_get_runtime_yaml", skip_all, level = "debug")]
pub async fn get_runtime_yaml() -> CmdResult<std::string::String> {
    let yaml = Config::runtime_config_yaml().await.stringify_err()?;

    crate::process::AsyncHandler::spawn_blocking(move || {
        let body = Config::runtime_yaml_body(&yaml);
        Ok::<_, anyhow::Error>(yaml_emitter::to_mihomo_config_string_from_yaml(body))
    })
    .await
    .map_err(|join| anyhow!("runtime yaml task failed: {join}"))
    .and_then(|result| result)
    .stringify_err()
}

#[tauri::command]
#[specta::specta]
pub async fn get_runtime_logs() -> CmdResult<RuntimeLogs> {
    Ok(RuntimeLogs(
        Config::runtime()
            .await
            .latest_arc()
            .chain_logs
            .clone()
            .into_iter()
            .collect(),
    ))
}

#[derive(serde::Serialize, specta::Type)]
#[serde(transparent)]
pub struct RuntimeLogs(HashMap<String, Vec<(String, String)>>);

#[tauri::command]
#[specta::specta]
pub fn take_discarded_keys_notice() -> Option<std::string::String> {
    crate::enhance::take_discarded_keys_notice()
}

#[tauri::command]
#[specta::specta]
pub async fn get_runtime_proxy_chain_config(
    proxy_chain_exit_node: std::string::String,
) -> CmdResult<std::string::String> {
    let runtime = Config::runtime().await;
    let runtime = runtime.latest_arc();

    let config = runtime
        .config
        .as_ref()
        .ok_or_else(|| anyhow!("failed to parse config to yaml file"))
        .stringify_err()?;

    if let Some(clash_verge_yaml::Value::Sequence(proxies)) = config.get("proxies") {
        let proxies_chain = collect_proxy_chain(proxies, &proxy_chain_exit_node).stringify_err()?;

        let mut config: HashMap<String, Vec<&clash_verge_yaml::Value>> = HashMap::new();

        config.insert("proxies".into(), proxies_chain);

        yaml_emitter::to_mihomo_config_string(&config)
            .context("YAML generation failed")
            .stringify_err()
    } else {
        Err("failed to get proxies or proxy-groups".into())
    }
}

/// Follows `dialer-proxy` from the exit node to the entry node, rejecting cyclic chains.
fn collect_proxy_chain<'a>(
    proxies: &'a [clash_verge_yaml::Value],
    exit_node: &'a str,
) -> anyhow::Result<Vec<&'a clash_verge_yaml::Value>> {
    let mut proxy_name = Some(exit_node);
    let mut visited = HashSet::new();
    let mut proxies_chain = Vec::new();

    while let Some(name) = proxy_name {
        if !visited.insert(name) {
            anyhow::bail!("proxy chain contains a cycle at {name:?}");
        }

        let Some(proxy) = proxies.iter().find(|proxy| {
            proxy.get("name").and_then(clash_verge_yaml::Value::as_str) == Some(name)
                && proxy.get("dialer-proxy").is_some()
        }) else {
            break;
        };

        proxies_chain.push(proxy);
        proxy_name = proxy.get("dialer-proxy").and_then(clash_verge_yaml::Value::as_str);
    }

    if !proxies_chain.is_empty()
        && let Some(entry_proxy) = proxy_name.and_then(|name| {
            proxies
                .iter()
                .find(|proxy| proxy.get("name").and_then(clash_verge_yaml::Value::as_str) == Some(name))
        })
    {
        proxies_chain.push(entry_proxy);
    }

    proxies_chain.reverse();
    Ok(proxies_chain)
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{IPC_OMITTED_KEYS, RuntimeConfigView, collect_proxy_chain};
    use crate::config::runtime::IRuntime;
    use clash_verge_yaml::{Mapping, Value};
    use std::sync::Arc;

    #[test]
    fn proxy_chain_collection_rejects_a_self_cycle() {
        let proxies: Vec<Value> = clash_verge_yaml::from_str("- {name: A, dialer-proxy: A}").expect("valid proxies");

        let error = collect_proxy_chain(&proxies, "A").expect_err("a self cycle must fail");
        assert!(error.to_string().contains("cycle"), "{error:#}");
    }

    #[test]
    fn proxy_chain_collection_rejects_an_indirect_cycle() {
        let proxies: Vec<Value> =
            clash_verge_yaml::from_str("- {name: A, dialer-proxy: B}\n- {name: B, dialer-proxy: A}")
                .expect("valid proxies");

        let error = collect_proxy_chain(&proxies, "A").expect_err("an indirect cycle must fail");
        assert!(error.to_string().contains("cycle"), "{error:#}");
    }

    #[test]
    fn proxy_chain_collection_keeps_the_entry_node_first() {
        let proxies: Vec<Value> =
            clash_verge_yaml::from_str("- {name: A, dialer-proxy: B}\n- {name: B}").expect("valid proxies");

        let chain = collect_proxy_chain(&proxies, "A").expect("an acyclic chain is collected");
        let names: Vec<_> = chain
            .iter()
            .filter_map(|proxy| proxy.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(names, ["B", "A"]);
    }

    #[test]
    fn runtime_config_view_omits_only_bulk_sections() -> anyhow::Result<()> {
        let mut config = Mapping::new();
        config.insert("mode".into(), Value::from("rule"));
        config.insert("proxies".into(), Value::Sequence(Vec::new()));
        for key in IPC_OMITTED_KEYS {
            config.insert((*key).into(), Value::Sequence(Vec::new()));
        }

        let runtime = Arc::new(Box::new(IRuntime {
            config: Some(config),
            ..IRuntime::default()
        }));
        let value = serde_json::to_value(RuntimeConfigView(runtime))?;

        assert_eq!(value["mode"], serde_json::json!("rule"));
        assert!(value.get("proxies").is_some());
        for key in IPC_OMITTED_KEYS {
            assert!(value.get(*key).is_none(), "{key} must stay out of the IPC payload");
        }
        Ok(())
    }
}

#[tauri::command]
#[specta::specta]
pub async fn update_proxy_chain_config_in_runtime(
    proxy_chain_config: Option<crate::ipc::YamlValue>,
) -> CmdResult<crate::core::validate::ValidationOutcome> {
    let proxy_chain_config = parse_proxy_chain(proxy_chain_config)?;
    CoreManager::global()
        .update_proxy_chain_config(proxy_chain_config)
        .await
        .stringify_err()
}

/// Converts the frontend payload — a sequence of node names, or `None` to
/// disconnect — into the persisted shape. Non-string entries are rejected.
fn parse_proxy_chain(value: Option<crate::ipc::YamlValue>) -> CmdResult<Option<Vec<tristr::alias::String>>> {
    let Some(value) = value else {
        return Ok(None);
    };
    let clash_verge_yaml::Value::Sequence(seq) = value.0 else {
        return Err("proxy chain must be a list of node names".into());
    };
    let mut chain = Vec::with_capacity(seq.len());
    for item in seq {
        let clash_verge_yaml::Value::String(name) = item else {
            return Err("proxy chain entries must be node names".into());
        };
        chain.push(name.into());
    }
    Ok(Some(chain))
}
