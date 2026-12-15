use clash_verge_yaml::{Mapping, Value};
use tristr::alias::String;

const HANDLE_FIELDS: [&str; 12] = [
    "mode",
    "redir-port",
    "tproxy-port",
    "mixed-port",
    "socks-port",
    "port",
    "allow-lan",
    "log-level",
    "ipv6",
    "external-controller",
    "secret",
    "unified-delay",
];

const DEFAULT_FIELDS: [&str; 5] = ["proxies", "proxy-providers", "proxy-groups", "rule-providers", "rules"];

fn lowercase_key(key: &str) -> Value {
    let mut key = String::from(key);
    key.make_ascii_lowercase();
    Value::from(key.as_str())
}

pub(crate) fn use_lowercase(config: Mapping) -> Mapping {
    let mut lowercased = Mapping::new();

    for (key, value) in config {
        let key = match key.as_str() {
            Some(key_str) => lowercase_key(key_str),
            None => key,
        };
        lowercased.insert(key, value);
    }
    lowercased
}

pub(crate) fn use_sort(mut config: Mapping) -> Mapping {
    let mut sorted = Mapping::new();
    HANDLE_FIELDS.into_iter().for_each(|key| {
        let key = Value::from(key);
        if let Some(value) = config.remove(&key) {
            sorted.insert(key, value);
        }
    });

    let mut default_field_values = Mapping::new();
    for (key, value) in config {
        match key.as_str() {
            Some(key_str) => {
                if DEFAULT_FIELDS.contains(&key_str) {
                    default_field_values.insert(key, value);
                } else if !HANDLE_FIELDS.contains(&key_str) {
                    sorted.insert(key, value);
                }
            }
            None => {
                sorted.insert(key, value);
            }
        }
    }

    DEFAULT_FIELDS.into_iter().for_each(|key| {
        let key = Value::from(key);
        if let Some(value) = default_field_values.remove(&key) {
            sorted.insert(key, value);
        }
    });

    sorted
}

#[inline]
pub fn use_keys<'a>(config: &'a Mapping) -> impl Iterator<Item = String> + 'a {
    config.iter().filter_map(|(key, _)| key.as_str()).map(|s: &str| {
        let mut s: String = s.into();
        s.make_ascii_lowercase();
        s
    })
}
