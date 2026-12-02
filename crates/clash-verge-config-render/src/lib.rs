pub mod field;
pub mod merge;
pub mod seq;
pub mod tun;
pub mod yaml_emitter;

/// Removes a mapping field and returns it as an owned mapping.
pub fn take_mapping(config: &mut serde_yaml_ng::Mapping, key: &str) -> serde_yaml_ng::Mapping {
    config
        .get_mut(key)
        .and_then(serde_yaml_ng::Value::as_mapping_mut)
        .map_or_default(std::mem::take)
}
