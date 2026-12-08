pub mod authoritative;
pub mod chain;
pub mod defaults;
pub mod dns;
pub mod field;
pub mod merge;
pub mod pipeline;
pub mod seq;
pub mod tun;
pub mod yaml_emitter;

pub use chain::{ChainItem, ChainType};
pub use pipeline::{RenderProfile, RenderSettings, RenderedConfig, ResultLog, ScriptOutcome, render};

/// Removes a mapping field and returns it as an owned mapping.
pub fn take_mapping(config: &mut clash_verge_yaml::Mapping, key: &str) -> clash_verge_yaml::Mapping {
    config
        .get_mut(key)
        .and_then(clash_verge_yaml::Value::as_mapping_mut)
        .map_or_default(std::mem::take)
}
