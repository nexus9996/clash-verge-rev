use crate::field::use_lowercase;
use crate::take_mapping;
use clash_verge_logging::{Type, logging};
use clash_verge_yaml::{Mapping, Value};
use std::collections::HashSet;

/// Applies the app's tun overrides field by field so unset switches keep the profile's values.
fn merge_tun_patch(config: &mut Mapping, patch: Value) {
    let Value::Mapping(patch_tun) = patch else {
        return;
    };

    let mut tun = take_mapping(config, "tun");
    for (key, value) in patch_tun {
        if !value.is_null() {
            tun.insert(key, value);
        }
    }
    config.insert(Value::from("tun"), Value::Mapping(tun));
}

/// Merges the app's clash config over the profile; switches are parameters to keep it pure.
pub(crate) fn merge_default_config(
    mut config: Mapping,
    clash_config: Mapping,
    socks_enabled: bool,
    http_enabled: bool,
    enable_external_controller: bool,
    #[cfg(not(target_os = "windows"))] redir_enabled: bool,
    #[cfg(target_os = "linux")] tproxy_enabled: bool,
) -> Mapping {
    for (key, value) in clash_config.into_iter() {
        if key.as_str() == Some("tun") {
            merge_tun_patch(&mut config, value);
        } else {
            if key.as_str() == Some("socks-port") && !socks_enabled {
                config.remove("socks-port");
                continue;
            }
            if key.as_str() == Some("port") && !http_enabled {
                config.remove("port");
                continue;
            }
            #[cfg(target_os = "windows")]
            {
                if key.as_str() == Some("redir-port") {
                    continue;
                }
            }
            #[cfg(not(target_os = "windows"))]
            {
                if key.as_str() == Some("redir-port") && !redir_enabled {
                    config.remove("redir-port");
                    continue;
                }
            }
            #[cfg(target_os = "linux")]
            {
                if key.as_str() == Some("tproxy-port") && !tproxy_enabled {
                    config.remove("tproxy-port");
                    continue;
                }
            }
            #[cfg(not(target_os = "linux"))]
            {
                if key.as_str() == Some("tproxy-port") {
                    config.remove("tproxy-port");
                    continue;
                }
            }
            if key.as_str() == Some("external-controller") {
                if enable_external_controller {
                    config.insert(key, value);
                } else {
                    config.insert(key, "".into());
                }
            } else {
                config.insert(key, value);
            }
        }
    }

    config
}

pub(crate) fn apply_builtin_scripts(mut config: Mapping, enable_builtin: bool) -> Mapping {
    if enable_builtin {
        // The JS path saw a lowercased view; lowercase once, only when the builtin runs.
        config = use_lowercase(config);
        logging!(debug, Type::Core, "run builtin script verge_hy_alpn");
        config = builtin_hy_alpn(config);
    }

    config
}

fn builtin_hy_alpn(mut config: Mapping) -> Mapping {
    if let Some(Value::Sequence(proxies)) = config.get_mut("proxies") {
        for proxy in proxies.iter_mut() {
            let Some(proxy) = proxy.as_mapping_mut() else { continue };
            let is_hysteria = proxy.get("type").and_then(Value::as_str) == Some("hysteria");
            if is_hysteria
                && let Some(alpn) = proxy.get_mut("alpn")
                && let Value::String(text) = alpn
            {
                let text = std::mem::take(text);
                *alpn = Value::Sequence(vec![Value::String(text)]);
            }
        }
    }

    config
}

pub(crate) fn cleanup_proxy_groups(mut config: Mapping) -> Mapping {
    // built-in proxies docs: https://wiki.metacubex.one/config/proxies/built-in
    const BUILTIN_POLICIES: &[&str] = &["DIRECT", "REJECT", "REJECT-DROP", "PASS", "PASS-RULE"];

    let Some(groups_value) = config.remove("proxy-groups") else {
        return config;
    };
    let Value::Sequence(mut groups) = groups_value else {
        config.insert("proxy-groups".into(), groups_value);
        return config;
    };

    // Borrow names from the config; a large subscription would otherwise clone every name per apply.
    let proxy_names: HashSet<&str> = config
        .get("proxies")
        .and_then(Value::as_sequence)
        .map_or_default(|seq| {
            seq.iter()
                .filter_map(|item| match item {
                    Value::Mapping(map) => map.get("name").and_then(Value::as_str),
                    Value::String(name) => Some(name.as_str()),
                    _ => None,
                })
                .collect()
        });

    let provider_names: HashSet<&str> = config
        .get("proxy-providers")
        .and_then(Value::as_mapping)
        .map_or_default(|map| map.keys().filter_map(Value::as_str).collect());

    // Group names are consulted while the group list is mutated, so they stay owned.
    let group_names: HashSet<std::string::String> = groups
        .iter()
        .filter_map(|item| item.as_mapping()?.get("name")?.as_str().map(str::to_owned))
        .collect();

    let mut allowed_names = proxy_names;
    allowed_names.extend(provider_names.iter().copied());
    allowed_names.extend(BUILTIN_POLICIES.iter().copied());

    for group in &mut groups {
        let Some(group_map) = group.as_mapping_mut() else {
            continue;
        };
        let mut has_valid_provider = false;

        if let Some(Value::Sequence(uses)) = group_map.get_mut("use") {
            uses.retain(|provider| match provider {
                Value::String(name) => {
                    let exists = provider_names.contains(name.as_str());
                    has_valid_provider = has_valid_provider || exists;
                    exists
                }
                _ => false,
            });
        }

        if let Some(Value::Sequence(proxies)) = group_map.get_mut("proxies") {
            proxies.retain(|proxy| match proxy {
                Value::String(name) => {
                    allowed_names.contains(name.as_str()) || group_names.contains(name.as_str()) || has_valid_provider
                }
                _ => true,
            });
        }
    }

    config.insert("proxy-groups".into(), Value::Sequence(groups));
    config
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod merge_default_config_tests {
    use super::{Mapping, Value, merge_default_config};

    fn mapping(pairs: &[(&str, Value)]) -> Mapping {
        let mut map = Mapping::new();
        for (key, value) in pairs {
            map.insert(Value::from(*key), value.clone());
        }
        map
    }

    /// Call with every listener enabled, so a test only says what it is turning off.
    fn merge(config: Mapping, clash_config: Mapping, external_controller: bool) -> Mapping {
        merge_default_config(
            config,
            clash_config,
            true,
            true,
            external_controller,
            #[cfg(not(target_os = "windows"))]
            true,
            #[cfg(target_os = "linux")]
            true,
        )
    }

    fn merge_without_optional_listeners(config: Mapping, clash_config: Mapping) -> Mapping {
        merge_default_config(
            config,
            clash_config,
            false,
            false,
            true,
            #[cfg(not(target_os = "windows"))]
            false,
            #[cfg(target_os = "linux")]
            false,
        )
    }

    #[test]
    fn the_merge_config_overwrites_the_profile() {
        let config = mapping(&[("mode", Value::from("rule"))]);
        let clash_config = mapping(&[("mode", Value::from("global"))]);

        let merged = merge(config, clash_config, true);

        assert_eq!(merged.get(Value::from("mode")), Some(&Value::from("global")));
    }

    #[test]
    fn keys_the_merge_config_says_nothing_about_survive() {
        let config = mapping(&[("profile-only", Value::from(1))]);

        let merged = merge(config, Mapping::new(), true);

        assert_eq!(merged.get(Value::from("profile-only")), Some(&Value::from(1)));
    }

    #[test]
    fn a_disabled_listener_is_removed_rather_than_merged() {
        // Removed, not skipped: the profile's own value must not reopen a disabled listener.
        let config = mapping(&[("socks-port", Value::from(7891)), ("port", Value::from(7890))]);
        let clash_config = mapping(&[("socks-port", Value::from(1080)), ("port", Value::from(8080))]);

        let merged = merge_without_optional_listeners(config, clash_config);

        assert!(!merged.contains_key(Value::from("socks-port")));
        assert!(!merged.contains_key(Value::from("port")));
    }

    #[test]
    fn an_enabled_listener_takes_the_merge_config_value() {
        let config = mapping(&[("socks-port", Value::from(7891))]);
        let clash_config = mapping(&[("socks-port", Value::from(1080))]);

        let merged = merge(config, clash_config, true);

        assert_eq!(merged.get(Value::from("socks-port")), Some(&Value::from(1080)));
    }

    #[test]
    fn a_disabled_external_controller_is_blanked_rather_than_dropped() {
        // Blanked, not removed: an absent key makes mihomo listen on its default.
        let clash_config = mapping(&[("external-controller", Value::from("127.0.0.1:9090"))]);

        let merged = merge(Mapping::new(), clash_config, false);

        assert_eq!(
            merged.get(Value::from("external-controller")),
            Some(&Value::from("")),
            "the key must remain, holding an empty value"
        );
    }

    #[test]
    fn an_enabled_external_controller_keeps_its_address() {
        let clash_config = mapping(&[("external-controller", Value::from("127.0.0.1:9090"))]);

        let merged = merge(Mapping::new(), clash_config, true);

        assert_eq!(
            merged.get(Value::from("external-controller")),
            Some(&Value::from("127.0.0.1:9090"))
        );
    }

    #[test]
    fn tun_settings_are_merged_key_by_key_rather_than_replaced() {
        // The profile's other tun keys have to survive a merge config that sets only one.
        let config = mapping(&[(
            "tun",
            Value::Mapping(mapping(&[
                ("device", Value::from("utun9")),
                ("stack", Value::from("system")),
            ])),
        )]);
        let clash_config = mapping(&[("tun", Value::Mapping(mapping(&[("stack", Value::from("gvisor"))])))]);

        let merged = merge(config, clash_config, true);

        let tun = merged
            .get(Value::from("tun"))
            .and_then(Value::as_mapping)
            .expect("tun should still be a mapping");
        assert_eq!(tun.get(Value::from("device")), Some(&Value::from("utun9")));
        assert_eq!(tun.get(Value::from("stack")), Some(&Value::from("gvisor")));
    }
}
