use super::CmdResult;
use crate::{
    cmd::StringifyErr as _,
    config::{Config, runtime::IRuntime},
    utils::yaml_emitter,
};
use anyhow::anyhow;
use clash_verge_draft::SharedDraft;
use serde::ser::SerializeMap as _;
use std::collections::HashMap;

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

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::{IPC_OMITTED_KEYS, RuntimeConfigView};
    use crate::config::runtime::IRuntime;
    use clash_verge_yaml::{Mapping, Value};
    use std::sync::Arc;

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
