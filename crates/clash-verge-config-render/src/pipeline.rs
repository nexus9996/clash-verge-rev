use crate::authoritative::{AuthoritativeFields, discarded_note, gui_tun_keys};
use crate::chain::{ChainItem, ChainType};
use crate::defaults::{apply_builtin_scripts, cleanup_proxy_groups, merge_default_config};
use crate::dns::{constrain_dns_ipv6, ensure_proxy_server_nameserver, merge_dns_config};
use crate::field::{use_keys, use_sort};
use crate::merge::use_merge;
use crate::seq::use_seq;
use crate::tun::{DEFAULT_MTU, use_tun};
use clash_verge_yaml::{Mapping, Value};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use tristr::alias::String;

pub type ResultLog = Vec<(String, String)>;

/// App-owned switches the renderer cannot derive from the profile.
#[derive(Debug)]
pub struct RenderSettings {
    pub clash_config: Mapping,
    pub enable_tun: bool,
    pub enable_builtin: bool,
    pub socks_enabled: bool,
    pub http_enabled: bool,
    pub enable_external_controller: bool,
    /// ipv6_mode: auto found no usable physical IPv6; DNS must not advertise it either.
    pub ipv6_auto_ipv4_only: bool,
    #[cfg(not(target_os = "windows"))]
    pub redir_enabled: bool,
    #[cfg(target_os = "linux")]
    pub tproxy_enabled: bool,
}

/// One render's inputs: the profile's own config plus its resolved override chain.
#[derive(Debug)]
pub struct RenderProfile {
    pub config: Mapping,
    pub merge_item: Arc<ChainItem>,
    pub script_item: Arc<ChainItem>,
    pub rules_item: Arc<ChainItem>,
    pub proxies_item: Arc<ChainItem>,
    pub groups_item: Arc<ChainItem>,
    pub global_merge: Arc<ChainItem>,
    pub global_script: Arc<ChainItem>,
    pub profile_name: String,
}

/// A profile script's result, as the app's script engine reports it.
#[derive(Debug)]
pub struct ScriptOutcome {
    pub config: Mapping,
    pub changed_keys: Vec<String>,
    pub logs: ResultLog,
}

#[derive(Debug)]
pub struct RenderedConfig {
    pub config: Mapping,
    pub exists_keys: HashSet<String>,
    pub logs: HashMap<String, ResultLog>,
    /// Keys an override tried to write but the app owns; the app reports them to the user.
    pub discarded_keys: Vec<std::string::String>,
}

/// The accumulating result of one render: the config plus which keys and logs each override touched.
struct RenderState {
    config: Mapping,
    exists_keys: Vec<String>,
    result_map: HashMap<String, ResultLog>,
}

/// Applies one merge/script pair, then records which owned keys the pair tried to change.
async fn apply_merge_and_script<Fut: Future<Output = ScriptOutcome> + Send>(
    mut state: RenderState,
    merge_item: Arc<ChainItem>,
    script_item: Arc<ChainItem>,
    name: &String,
    authoritative: &AuthoritativeFields,
    execute_script: &(impl Fn(std::string::String, Mapping, std::string::String) -> Fut + Sync),
) -> RenderState {
    if let ChainType::Merge(merge) = &merge_item.data {
        state.exists_keys.extend(use_keys(merge));
        let before = authoritative.current(&state.config);
        state.config = use_merge(merge.as_ref().clone(), state.config);
        let notes: ResultLog = authoritative
            .overridden(&before, &authoritative.current(&state.config))
            .into_iter()
            .map(|key| discarded_note(key.as_str().to_owned()))
            .map(|note| (note.0.into(), note.1.into()))
            .collect();
        if !notes.is_empty() {
            state
                .result_map
                .entry(merge_item.uid.clone())
                .or_default()
                .extend(notes);
        }
    }

    if let ChainType::Script(script) = &script_item.data {
        let before = authoritative.current(&state.config);
        let outcome = execute_script(script.to_string(), state.config, name.to_string()).await;
        state.exists_keys.extend(outcome.changed_keys);
        state.config = outcome.config;
        let mut logs = outcome.logs;
        logs.extend(
            authoritative
                .overridden(&before, &authoritative.current(&state.config))
                .into_iter()
                .map(|key| {
                    let (level, message) = discarded_note(key.as_str().to_owned());
                    (level.into(), message.into())
                }),
        );
        state.result_map.insert(script_item.uid.clone(), logs);
    }

    state
}

fn apply_sequence_overrides(
    mut config: Mapping,
    rules_item: Arc<ChainItem>,
    proxies_item: Arc<ChainItem>,
    groups_item: Arc<ChainItem>,
) -> Mapping {
    if let ChainType::Rules(rules) = &rules_item.data {
        config = use_seq(rules.clone(), config, "rules");
    }

    if let ChainType::Proxies(proxies) = &proxies_item.data {
        config = use_seq(proxies.clone(), config, "proxies");
    }

    if let ChainType::Groups(groups) = &groups_item.data {
        config = use_seq(groups.clone(), config, "proxy-groups");
    }

    config
}
fn is_loopback_bind_address(addr: &str) -> bool {
    let addr = addr.trim();
    let addr = addr.strip_circumfix('[', ']').unwrap_or(addr);

    addr.eq_ignore_ascii_case("localhost")
        || addr.parse::<std::net::IpAddr>().is_ok_and(|addr| addr.is_loopback())
        || is_ipv4_shorthand_loopback(addr)
}

fn is_ipv4_shorthand_loopback(addr: &str) -> bool {
    let parts = addr.split('.').map(str::parse::<u32>).collect::<Result<Vec<_>, _>>();

    let Ok(parts) = parts else {
        return false;
    };

    match parts.as_slice() {
        [first, rest] => *first == 127 && *rest <= 0x00ff_ffff,
        [first, second, rest] => *first == 127 && *second <= 0xff && *rest <= 0xffff,
        [first, second, third, fourth] => *first == 127 && *second <= 0xff && *third <= 0xff && *fourth <= 0xff,
        _ => false,
    }
}

fn ensure_lan_bind_address(mut config: Mapping) -> Mapping {
    let allow_lan = config.get("allow-lan").and_then(Value::as_bool).unwrap_or(false);

    if allow_lan
        && config
            .get("bind-address")
            .and_then(Value::as_str)
            .is_some_and(is_loopback_bind_address)
    {
        config.insert(Value::from("bind-address"), Value::from("*"));
    }

    config
}

fn ensure_tun_default_mtu(mut config: Mapping) -> Mapping {
    if let Some(Value::Mapping(tun)) = config.get_mut("tun")
        && matches!(tun.get("mtu"), None | Some(Value::Null))
    {
        tun.insert(Value::from("mtu"), Value::from(DEFAULT_MTU));
    }

    config
}

/// Renders the runtime config from a profile and the app's switches. Reads nothing itself.
pub async fn render<Fut: Future<Output = ScriptOutcome> + Send>(
    profile: RenderProfile,
    settings: RenderSettings,
    dns_config: Option<Mapping>,
    execute_script: impl Fn(std::string::String, Mapping, std::string::String) -> Fut + Send + Sync,
) -> RenderedConfig {
    let RenderSettings {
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
    } = settings;

    let config = apply_sequence_overrides(
        profile.config,
        profile.rules_item,
        profile.proxies_item,
        profile.groups_item,
    );
    let exists_keys = use_keys(&config).collect::<Vec<_>>();
    let gui_tun_keys = gui_tun_keys(&clash_config);

    let config = merge_default_config(
        config,
        clash_config,
        socks_enabled,
        http_enabled,
        enable_external_controller,
        #[cfg(not(target_os = "windows"))]
        redir_enabled,
        #[cfg(target_os = "linux")]
        tproxy_enabled,
    );

    let config = apply_builtin_scripts(config, enable_builtin);
    let config = use_tun(config, enable_tun);
    let profile_nameserver = config
        .get("dns")
        .and_then(Value::as_mapping)
        .and_then(|dns| dns.get("nameserver"))
        .cloned();
    let (config, dns_settings) = match dns_config {
        Some(dns_config) => merge_dns_config(config, dns_config),
        None => (config, Mapping::new()),
    };
    // Nothing to constrain when no DNS block is generated: Mihomo's DNS is not in the path.
    let constrain_dns = ipv6_auto_ipv4_only && config.get("dns").and_then(Value::as_mapping).is_some();
    // Constrain the base value extensions see, and own it so their writes are discarded.
    let config = if constrain_dns {
        constrain_dns_ipv6(config)
    } else {
        config
    };

    let mut authoritative = AuthoritativeFields::capture(&config, &gui_tun_keys, dns_settings);
    if constrain_dns {
        authoritative.constrain_dns_ipv6();
    }

    let state = RenderState {
        config,
        exists_keys,
        result_map: HashMap::new(),
    };
    let state = apply_merge_and_script(
        state,
        profile.global_merge,
        profile.global_script,
        &profile.profile_name,
        &authoritative,
        &execute_script,
    )
    .await;
    let state = apply_merge_and_script(
        state,
        profile.merge_item,
        profile.script_item,
        &profile.profile_name,
        &authoritative,
        &execute_script,
    )
    .await;
    let RenderState {
        config,
        exists_keys,
        result_map,
    } = state;

    let discarded_keys = authoritative.overridden(&authoritative, &authoritative.current(&config));
    let mut config = authoritative.enforce(config);
    if let Some(dns) = config.get_mut("dns").and_then(Value::as_mapping_mut) {
        ensure_proxy_server_nameserver(dns, profile_nameserver.as_ref());
    }
    let config = ensure_tun_default_mtu(config);
    let config = ensure_lan_bind_address(config);

    let config = cleanup_proxy_groups(config);
    let config = use_sort(config);

    RenderedConfig {
        config,
        exists_keys: exists_keys.into_iter().collect(),
        logs: result_map,
        discarded_keys,
    }
}
#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod use_tun_tests {
    use super::{Mapping, Value, use_tun};

    fn mapping(pairs: &[(&str, Value)]) -> Mapping {
        let mut map = Mapping::new();
        for (key, value) in pairs {
            map.insert(Value::from(*key), value.clone());
        }
        map
    }

    fn tun_of(config: &Mapping) -> &Mapping {
        config
            .get(Value::from("tun"))
            .and_then(Value::as_mapping)
            .expect("tun should be a mapping")
    }

    fn dns_of(config: &Mapping) -> Option<&Mapping> {
        config.get(Value::from("dns")).and_then(Value::as_mapping)
    }

    #[tokio::test]
    async fn the_switch_is_written_either_way() {
        assert_eq!(
            tun_of(&use_tun(Mapping::new(), true)).get(Value::from("enable")),
            Some(&Value::from(true))
        );
        assert_eq!(
            tun_of(&use_tun(Mapping::new(), false)).get(Value::from("enable")),
            Some(&Value::from(false))
        );
    }

    #[tokio::test]
    async fn existing_tun_keys_survive_being_switched_on() {
        let config = mapping(&[("tun", Value::Mapping(mapping(&[("stack", Value::from("gvisor"))])))]);

        let result = use_tun(config, true);

        assert_eq!(tun_of(&result).get(Value::from("stack")), Some(&Value::from("gvisor")));
    }

    #[tokio::test]
    async fn enabling_tun_sets_up_fake_ip_dns() {
        let result = use_tun(Mapping::new(), true);

        let dns = dns_of(&result).expect("enabling tun should write dns settings");
        assert_eq!(dns.get(Value::from("enable")), Some(&Value::from(true)));
        assert_eq!(dns.get(Value::from("enhanced-mode")), Some(&Value::from("fake-ip")));
        assert_eq!(
            dns.get(Value::from("fake-ip-range")),
            Some(&Value::from("198.18.0.1/16"))
        );
    }

    #[tokio::test]
    async fn a_deliberate_redir_host_setup_is_left_alone() {
        // Only fake-ip DNS is ours to configure; someone who chose redir-host meant it.
        let config = mapping(&[(
            "dns",
            Value::Mapping(mapping(&[("enhanced-mode", Value::from("redir-host"))])),
        )]);

        let result = use_tun(config, true);

        let dns = dns_of(&result).expect("dns should still be present");
        assert_eq!(dns.get(Value::from("enhanced-mode")), Some(&Value::from("redir-host")));
        assert!(!dns.contains_key(Value::from("fake-ip-range")));
    }

    #[tokio::test]
    async fn the_ipv6_fake_ip_range_follows_the_top_level_switch() {
        let with_ipv6 = use_tun(mapping(&[("ipv6", Value::from(true))]), true);
        let dns = dns_of(&with_ipv6).expect("dns should be written");
        assert_eq!(dns.get(Value::from("ipv6")), Some(&Value::from(true)));
        assert_eq!(
            dns.get(Value::from("fake-ip-range6")),
            Some(&Value::from("2001:2::0/64"))
        );

        let without_ipv6 = use_tun(Mapping::new(), true);
        let dns = dns_of(&without_ipv6).expect("dns should be written");
        assert!(!dns.contains_key(Value::from("fake-ip-range6")));
    }

    #[tokio::test]
    async fn switching_tun_off_leaves_dns_untouched() {
        // TUN off must not rewrite the DNS the profile chose.
        let config = mapping(&[("dns", Value::Mapping(mapping(&[("enable", Value::from(false))])))]);

        let result = use_tun(config, false);

        let dns = dns_of(&result).expect("dns should be untouched");
        assert_eq!(dns.get(Value::from("enable")), Some(&Value::from(false)));
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod use_sort_tests {
    use super::{Mapping, Value, use_sort};

    #[test]
    fn every_key_survives_sorting() {
        let mut config = Mapping::new();
        for key in ["rules", "mode", "proxies", "not-a-known-field", "log-level"] {
            config.insert(Value::from(key), Value::from(key));
        }
        let expected = config.len();

        let sorted = use_sort(config);

        assert_eq!(sorted.len(), expected, "sorting must not drop or invent keys");
        for key in ["rules", "mode", "proxies", "not-a-known-field", "log-level"] {
            assert_eq!(sorted.get(Value::from(key)), Some(&Value::from(key)));
        }
    }

    #[test]
    fn the_bulky_list_fields_are_written_last() {
        // Bulky list fields go last so the top of the file stays readable.
        let mut config = Mapping::new();
        config.insert(Value::from("rules"), Value::from("rules"));
        config.insert(Value::from("mode"), Value::from("rule"));

        let sorted = use_sort(config);
        let order: Vec<_> = sorted.keys().filter_map(Value::as_str).collect();

        let mode = order.iter().position(|key| *key == "mode");
        let rules = order.iter().position(|key| *key == "rules");
        assert!(mode < rules, "expected mode before rules, got {order:?}");
    }

    #[test]
    fn sorting_is_stable_when_applied_twice() {
        let mut config = Mapping::new();
        for key in ["proxies", "mode", "unknown-key", "rules"] {
            config.insert(Value::from(key), Value::from(1));
        }

        let once = use_sort(config);
        let twice = use_sort(once.clone());

        assert_eq!(once.keys().collect::<Vec<_>>(), twice.keys().collect::<Vec<_>>());
    }

    #[test]
    fn non_string_top_level_keys_survive_sorting() {
        let mut config = Mapping::new();
        config.insert(Value::from(7), Value::from("numeric"));
        config.insert(Value::from("mode"), Value::from("rule"));

        let sorted = use_sort(config);

        assert_eq!(sorted.get(Value::from(7)), Some(&Value::from("numeric")));
        assert_eq!(sorted.get(Value::from("mode")), Some(&Value::from("rule")));
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod tests {
    use super::{
        Arc, AuthoritativeFields, ChainItem, ChainType, Mapping, RenderState, ResultLog, ScriptOutcome,
        apply_merge_and_script, cleanup_proxy_groups, ensure_lan_bind_address, use_keys,
    };
    use crate::authoritative::{enforce_control_plane, snapshot_control_plane};
    use std::collections::HashMap;

    /// Stands in for the app callback by running the script through the real engine.
    async fn execute(script: std::string::String, config: Mapping, name: std::string::String) -> ScriptOutcome {
        let name: tristr::alias::String = name.into();
        let (config, changed_keys, logs) = clash_verge_profile_script::use_script(script, config, &name).await;
        ScriptOutcome {
            config,
            changed_keys,
            logs,
        }
    }

    /// A settings-owned DNS extension must report every override that tried to write it.
    fn assert_dns_notes(logs: &HashMap<tristr::alias::String, ResultLog>) {
        for uid in ["global-merge", "global-script", "profile-merge", "profile-script"] {
            assert!(
                logs[uid]
                    .iter()
                    .any(|(_, message)| message.contains("dns.nameserver-policy"))
            );
        }
    }

    fn mapping(yaml: &str) -> clash_verge_yaml::Mapping {
        clash_verge_yaml::from_str(yaml).expect("test config should be valid")
    }

    #[tokio::test]
    async fn dns_settings_override_only_filled_fields_after_merge_and_script() {
        let profile = mapping(
            "dns: {nameserver: [9.9.9.9], nameserver-policy: {profile.example: 9.9.9.9}}\n\
             hosts: {profile.example: 192.0.2.1}",
        );
        let settings = mapping(
            "dns: {ipv6: true, nameserver: [8.8.8.8], nameserver-policy: {settings.example: 8.8.8.8},\n\
             proxy-server-nameserver: [], fallback: null, listen: '  '}\n\
             hosts: {settings.example: 192.0.2.2}",
        );
        let merge = mapping(
            "dns: {ipv6: false, nameserver-policy: {merge.example: 1.1.1.1}}\n\
             hosts: {merge.example: 192.0.2.3}",
        );
        let script = r#"function main(config) {
            config.dns = {
                ipv6: false,
                nameserver: ["4.4.4.4"],
                "nameserver-policy": {"script.example": "4.4.4.4"},
                "proxy-server-nameserver": ["4.4.4.4"],
                fallback: ["4.4.4.4"],
                listen: "127.0.0.1:1053"
            };
            config.hosts = {"script.example": "192.0.2.4"};
            return config;
        }"#;

        for enabled in [false, true] {
            let (config, dns_settings) = if enabled {
                super::merge_dns_config(profile.clone(), settings.clone())
            } else {
                (profile.clone(), Mapping::new())
            };
            let authoritative = AuthoritativeFields::capture(&config, &[], dns_settings);
            let merge_item = |uid: &str| ChainItem {
                uid: uid.into(),
                data: ChainType::Merge(Arc::new(merge.clone())),
            };
            let profile_name: tristr::alias::String = "test-profile".into();
            let state = apply_merge_and_script(
                RenderState {
                    config,
                    exists_keys: vec![],
                    result_map: HashMap::new(),
                },
                Arc::new(merge_item("global-merge")),
                Arc::new(ChainItem {
                    uid: "global-script".into(),
                    data: ChainType::Script(script.into()),
                }),
                &profile_name,
                &authoritative,
                &execute,
            )
            .await;
            let state = apply_merge_and_script(
                state,
                Arc::new(merge_item("profile-merge")),
                Arc::new(ChainItem {
                    uid: "profile-script".into(),
                    data: ChainType::Script(script.into()),
                }),
                &profile_name,
                &authoritative,
                &execute,
            )
            .await;
            let RenderState {
                config,
                result_map: logs,
                ..
            } = state;
            let manual = config.clone();
            let result = authoritative.enforce(config);

            let source = if enabled { &settings } else { &manual };
            assert_eq!(result["dns"]["nameserver-policy"], source["dns"]["nameserver-policy"]);
            assert_eq!(result["hosts"], source["hosts"]);
            assert_eq!(result["dns"]["nameserver"], source["dns"]["nameserver"]);
            assert_eq!(result["dns"]["ipv6"], clash_verge_yaml::Value::from(enabled));
            for key in ["proxy-server-nameserver", "fallback", "listen"] {
                assert_eq!(result["dns"][key], manual["dns"][key]);
            }
            if enabled {
                assert_dns_notes(&logs);
            }
        }
    }

    #[tokio::test]
    async fn manual_overrides_follow_expected_priority() {
        let mut config = mapping(
            r"{global-merge-wins: other, global-script-wins: other, profile-merge-wins: other,
               profile-script-wins: other, nested: {winner: other}, dns: {enable: true}, tun: {enable: true}}",
        );
        let exists_keys = use_keys(&config).collect();
        config.insert("application-only".into(), true.into());

        let global_merge = ChainItem {
            uid: "Merge".into(),
            data: ChainType::Merge(Arc::new(mapping(
                r"{global-merge-wins: global-merge, global-script-wins: global-merge,
                   profile-merge-wins: global-merge, profile-script-wins: global-merge,
                   nested: {winner: global-merge}, dns: {enable: false}, tun: {enable: false}}",
            ))),
        };
        let global_script = ChainItem {
            uid: "Script".into(),
            data: ChainType::Script(
                r#"function main(config) {
              config["global-script-wins"] = "global-script";
              config["profile-merge-wins"] = "global-script";
              config["profile-script-wins"] = "global-script";
              config.nested.winner = "global-script";
              return config;
            }"#
                .into(),
            ),
        };
        let profile_merge = ChainItem {
            uid: "profile-merge".into(),
            data: ChainType::Merge(Arc::new(mapping(
                r"{profile-merge-wins: profile-merge, profile-script-wins: profile-merge,
                   nested: {winner: profile-merge}}",
            ))),
        };
        let profile_script = ChainItem {
            uid: "profile-script".into(),
            data: ChainType::Script(
                r#"function main(config) {
              config["profile-script-wins"] = "profile-script";
              config.nested.winner = "profile-script";
              return config;
            }"#
                .into(),
            ),
        };

        let profile_name: tristr::alias::String = "test-profile".into();
        let authoritative = AuthoritativeFields::capture(&config, &[], Mapping::new());
        let state = apply_merge_and_script(
            RenderState {
                config,
                exists_keys,
                result_map: HashMap::new(),
            },
            Arc::new(global_merge),
            Arc::new(global_script),
            &profile_name,
            &authoritative,
            &execute,
        )
        .await;
        let state = apply_merge_and_script(
            state,
            Arc::new(profile_merge),
            Arc::new(profile_script),
            &profile_name,
            &authoritative,
            &execute,
        )
        .await;
        let RenderState {
            config, exists_keys, ..
        } = state;

        let string_value = |key| config.get(key).and_then(clash_verge_yaml::Value::as_str);
        assert_eq!(string_value("global-merge-wins"), Some("global-merge"));
        assert_eq!(string_value("global-script-wins"), Some("global-script"));
        assert_eq!(string_value("profile-merge-wins"), Some("profile-merge"));
        assert_eq!(string_value("profile-script-wins"), Some("profile-script"));
        assert_eq!(
            config
                .get("nested")
                .and_then(|value| value.get("winner"))
                .and_then(clash_verge_yaml::Value::as_str),
            Some("profile-script")
        );
        assert!(!exists_keys.contains(&"application-only".into()));
    }

    #[test]
    fn control_plane_survives_manual_overrides() {
        let app_config = mapping(
            r#"{external-controller: "",
                external-controller-cors: {allow-origins: ["app-only"]},
                mixed-port: 7890, socks-port: 7891, secret: "app-secret", mode: rule, allow-lan: false,
                log-level: info, ipv6: false, unified-delay: true,
                dns: {proxy-server-nameserver: ["1.1.1.1"]}}"#,
        );
        let snapshot = snapshot_control_plane(&app_config);

        let hijacked = mapping(
            r#"{external-controller: "0.0.0.0:9090",
                external-controller-cors: {allow-origins: ["*"]},
                mixed-port: 1080, socks-port: 1080, secret: "hijacked", mode: global, allow-lan: true,
                log-level: debug, ipv6: true, unified-delay: false,
                dns: {proxy-server-nameserver: ["8.8.8.8"]}}"#,
        );

        let result = enforce_control_plane(hijacked, snapshot);

        let as_str = |key| result.get(key).and_then(clash_verge_yaml::Value::as_str);
        assert_eq!(as_str("external-controller"), Some(""));
        assert_eq!(
            result.get("mixed-port").and_then(clash_verge_yaml::Value::as_u64),
            Some(7890)
        );
        assert_eq!(
            result.get("socks-port").and_then(clash_verge_yaml::Value::as_u64),
            Some(7891)
        );
        assert_eq!(
            result
                .get("external-controller-cors")
                .and_then(|value| value.get("allow-origins"))
                .and_then(clash_verge_yaml::Value::as_sequence)
                .and_then(|seq| seq.first())
                .and_then(clash_verge_yaml::Value::as_str),
            Some("app-only")
        );
        assert_eq!(as_str("secret"), Some("app-secret"));
        assert_eq!(as_str("mode"), Some("rule"));
        assert_eq!(
            result.get("allow-lan").and_then(clash_verge_yaml::Value::as_bool),
            Some(false)
        );
        assert_eq!(as_str("log-level"), Some("info"));
        assert_eq!(
            result.get("ipv6").and_then(clash_verge_yaml::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            result.get("unified-delay").and_then(clash_verge_yaml::Value::as_bool),
            Some(true)
        );

        // DNS 数据面不属于顶层控制面。
        assert_eq!(
            result
                .get("dns")
                .and_then(|value| value.get("proxy-server-nameserver"))
                .and_then(clash_verge_yaml::Value::as_sequence)
                .and_then(|seq| seq.first())
                .and_then(clash_verge_yaml::Value::as_str),
            Some("8.8.8.8")
        );
    }

    #[test]
    fn lan_bind_address_loopback_is_widened() {
        for bind_address in [
            "localhost",
            "127.0.0.1",
            "127.0.0.2",
            "127.1",
            "::1",
            "[::1]",
            "0:0:0:0:0:0:0:1",
        ] {
            let result = ensure_lan_bind_address(mapping(&format!(
                r#"{{allow-lan: true, bind-address: "{bind_address}"}}"#
            )));

            assert_eq!(
                result.get("bind-address").and_then(clash_verge_yaml::Value::as_str),
                Some("*"),
                "bind-address {bind_address} should be widened"
            );
        }
    }

    #[test]
    fn lan_bind_address_preserves_custom_or_disabled() {
        let custom = ensure_lan_bind_address(mapping(r#"{allow-lan: true, bind-address: "192.168.1.2"}"#));
        assert_eq!(
            custom.get("bind-address").and_then(clash_verge_yaml::Value::as_str),
            Some("192.168.1.2")
        );

        let disabled = ensure_lan_bind_address(mapping(r#"{allow-lan: false, bind-address: "127.0.0.1"}"#));
        assert_eq!(
            disabled.get("bind-address").and_then(clash_verge_yaml::Value::as_str),
            Some("127.0.0.1")
        );
    }

    #[test]
    fn control_plane_removes_reenabled_disabled_port() {
        let app_config = mapping(r"{mixed-port: 7890, mode: rule}");
        let snapshot = snapshot_control_plane(&app_config);

        let hijacked = mapping(r"{mixed-port: 7890, mode: rule, socks-port: 1080}");
        let result = enforce_control_plane(hijacked, snapshot);

        assert!(!result.contains_key("socks-port"));
        assert_eq!(
            result.get("mixed-port").and_then(clash_verge_yaml::Value::as_u64),
            Some(7890)
        );
    }

    #[test]
    fn empty_dns_settings_leave_inherited_fields_overridable() {
        let app_config = mapping(r#"{dns: {ipv6: false, proxy-server-nameserver: ["1.1.1.1"]}}"#);
        let (config, dns_settings) =
            super::merge_dns_config(app_config, mapping("dns: {ipv6: false, proxy-server-nameserver: []}"));
        let authoritative = AuthoritativeFields::capture(&config, &[], dns_settings);

        let hijacked = mapping(r#"{dns: {ipv6: true, proxy-server-nameserver: ["8.8.8.8"]}}"#);
        let result = authoritative.enforce(hijacked);

        assert_eq!(
            result
                .get("dns")
                .and_then(|value| value.get("ipv6"))
                .and_then(clash_verge_yaml::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            result
                .get("dns")
                .and_then(|value| value.get("proxy-server-nameserver"))
                .and_then(clash_verge_yaml::Value::as_sequence)
                .and_then(|seq| seq.first())
                .and_then(clash_verge_yaml::Value::as_str),
            Some("8.8.8.8")
        );
    }

    #[test]
    fn respect_rules_backfills_proxy_server_nameserver_without_claiming_ownership() {
        let profile = mapping("dns: {nameserver: [223.5.5.5]}");
        let settings = mapping("dns: {respect-rules: true, proxy-server-nameserver: []}");

        let (merged, dns_settings) = super::merge_dns_config(profile, settings);
        assert_eq!(
            merged["dns"]["proxy-server-nameserver"],
            clash_verge_yaml::Value::Sequence(vec![clash_verge_yaml::Value::from("223.5.5.5")])
        );

        let authoritative = AuthoritativeFields::capture(&merged, &[], dns_settings);
        let overridden = mapping("dns: {respect-rules: true, proxy-server-nameserver: [8.8.8.8]}");
        let result = authoritative.enforce(overridden);
        assert_eq!(
            result["dns"]["proxy-server-nameserver"],
            clash_verge_yaml::Value::Sequence(vec![clash_verge_yaml::Value::from("8.8.8.8")])
        );
    }

    #[test]
    fn snapshot_control_plane_skips_absent_keys() {
        let app_config = mapping(r"{mode: rule, mixed-port: 7890}");
        let snapshot = snapshot_control_plane(&app_config);
        assert!(snapshot.contains_key("mode"));
        assert!(snapshot.contains_key("mixed-port"));
        assert!(!snapshot.contains_key("secret"));
        assert!(!snapshot.contains_key("allow-lan"));
    }

    #[test]
    fn remove_missing_proxies_from_groups() {
        let config_str = r#"
proxies:
  - name: "alive-node"
    type: ss
proxy-groups:
  - name: "manual"
    type: select
    proxies:
      - "alive-node"
      - "missing-node"
      - "DIRECT"
  - name: "nested"
    type: select
    proxies:
      - "manual"
      - "ghost"
"#;

        let mut config: clash_verge_yaml::Mapping =
            clash_verge_yaml::from_str(config_str).expect("Failed to parse test yaml");
        config = cleanup_proxy_groups(config);

        let groups = config
            .get("proxy-groups")
            .and_then(|v| v.as_sequence())
            .cloned()
            .expect("proxy-groups should be a sequence");

        let manual_group = groups
            .iter()
            .find(|group| group.get("name").and_then(clash_verge_yaml::Value::as_str) == Some("manual"))
            .and_then(|group| group.as_mapping())
            .expect("manual group should exist");

        let manual_proxies = manual_group
            .get("proxies")
            .and_then(|v| v.as_sequence())
            .expect("manual proxies should be a sequence");

        assert_eq!(manual_proxies.len(), 2);
        assert!(manual_proxies.iter().any(|p| p.as_str() == Some("alive-node")));
        assert!(manual_proxies.iter().any(|p| p.as_str() == Some("DIRECT")));

        let nested_group = groups
            .iter()
            .find(|group| group.get("name").and_then(clash_verge_yaml::Value::as_str) == Some("nested"))
            .and_then(|group| group.as_mapping())
            .expect("nested group should exist");

        let nested_proxies = nested_group
            .get("proxies")
            .and_then(|v| v.as_sequence())
            .expect("nested proxies should be a sequence");

        assert_eq!(nested_proxies.len(), 1);
        assert_eq!(nested_proxies[0].as_str(), Some("manual"));
    }

    #[test]
    fn keep_provider_backed_groups_intact() {
        let config_str = r#"
proxy-providers:
  providerA:
    type: http
    url: https://example.com
    path: ./providerA.yaml
proxies: []
proxy-groups:
  - name: "manual"
    type: select
    use:
      - "providerA"
      - "ghostProvider"
    proxies:
      - "dynamic-node"
      - "DIRECT"
"#;

        let mut config: clash_verge_yaml::Mapping =
            clash_verge_yaml::from_str(config_str).expect("Failed to parse test yaml");
        config = cleanup_proxy_groups(config);

        let groups = config
            .get("proxy-groups")
            .and_then(|v| v.as_sequence())
            .cloned()
            .expect("proxy-groups should be a sequence");

        let manual_group = groups
            .iter()
            .find(|group| group.get("name").and_then(clash_verge_yaml::Value::as_str) == Some("manual"))
            .and_then(|group| group.as_mapping())
            .expect("manual group should exist");

        let uses = manual_group
            .get("use")
            .and_then(|v| v.as_sequence())
            .expect("use should be a sequence");
        assert_eq!(uses.len(), 1);
        assert_eq!(uses[0].as_str(), Some("providerA"));

        let proxies = manual_group
            .get("proxies")
            .and_then(|v| v.as_sequence())
            .expect("proxies should be a sequence");
        assert_eq!(proxies.len(), 2);
        assert!(proxies.iter().any(|p| p.as_str() == Some("dynamic-node")));
        assert!(proxies.iter().any(|p| p.as_str() == Some("DIRECT")));
    }

    #[test]
    fn prune_invalid_provider_and_proxies_without_provider() {
        let config_str = r#"
proxy-groups:
  - name: "manual"
    type: select
    use:
      - "ghost-provider"
    proxies:
      - "ghost-node"
      - "DIRECT"
"#;

        let mut config: clash_verge_yaml::Mapping =
            clash_verge_yaml::from_str(config_str).expect("Failed to parse test yaml");
        config = cleanup_proxy_groups(config);

        let groups = config
            .get("proxy-groups")
            .and_then(|v| v.as_sequence())
            .cloned()
            .expect("proxy-groups should be a sequence");

        let manual_group = groups
            .iter()
            .find(|group| group.get("name").and_then(clash_verge_yaml::Value::as_str) == Some("manual"))
            .and_then(|group| group.as_mapping())
            .expect("manual group should exist");

        let uses = manual_group
            .get("use")
            .and_then(|v| v.as_sequence())
            .expect("use should be a sequence");
        assert_eq!(uses.len(), 0);

        let proxies = manual_group
            .get("proxies")
            .and_then(|v| v.as_sequence())
            .expect("proxies should be a sequence");
        assert_eq!(proxies.len(), 1);
        assert_eq!(proxies[0].as_str(), Some("DIRECT"));
    }
}
