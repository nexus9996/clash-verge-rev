use crate::take_mapping;
use clash_verge_logging::{Type, logging};
use clash_verge_yaml::{Mapping, Value};

/// fake-ip + IPv6 缺少 `fake-ip-range6` 时补默认值，否则 AAAA 无法解析（#7373）。
fn ensure_fake_ip_range6(dns: &mut Mapping) {
    use clash_verge_yaml::Value;

    let ipv6_enabled = dns.get("ipv6").and_then(|v| v.as_bool()).unwrap_or(false);
    let is_fake_ip = dns
        .get("enhanced-mode")
        .and_then(|v| v.as_str())
        .is_none_or(|m| m == "fake-ip");

    // Hand-edited YAML may leave the key present but empty.
    let range6_missing = dns
        .get("fake-ip-range6")
        .and_then(|v| v.as_str())
        .is_none_or(|s| s.trim().is_empty());

    if ipv6_enabled && is_fake_ip && range6_missing {
        dns.insert(Value::from("fake-ip-range6"), Value::from("2001:2::0/64"));
    }
}

/// `respect-rules` 或 `proxy-server-nameserver-policy` 开启且缺少 `proxy-server-nameserver` 时，
/// 回填原配置 `nameserver` 或 `default-nameserver`，避免内核拒绝配置或丢失节点域名解析器（#8431）。
pub(crate) fn ensure_proxy_server_nameserver(dns: &mut Mapping, profile_nameserver: Option<&Value>) {
    let respect_rules = dns.get("respect-rules").and_then(Value::as_bool).unwrap_or(false);
    let has_proxy_policy = dns.get("proxy-server-nameserver-policy").is_some_and(is_set);

    if !respect_rules && !has_proxy_policy {
        return;
    }

    if dns.get("proxy-server-nameserver").is_some_and(is_set) {
        return;
    }

    let fallback = profile_nameserver
        .filter(|v| is_set(v))
        .cloned()
        .or_else(|| dns.get("default-nameserver").filter(|v| is_set(v)).cloned())
        .unwrap_or_else(|| {
            Value::Sequence(vec![
                Value::from("https://doh.pub/dns-query"),
                Value::from("https://dns.alidns.com/dns-query"),
            ])
        });

    dns.insert(Value::from("proxy-server-nameserver"), fallback);
}

/// On, non-blank text, or non-empty list/map; anything else keeps the profile's value.
fn is_set(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(on) => *on,
        Value::String(text) => !text.trim().is_empty(),
        Value::Sequence(items) => !items.is_empty(),
        Value::Mapping(map) => !map.is_empty(),
        Value::Number(_) | Value::Tagged(_) => true,
    }
}

pub(crate) fn merge_dns_config(mut config: Mapping, mut dns_config: Mapping) -> (Mapping, Mapping) {
    let mut applied = Mapping::new();
    if let Some(Value::Mapping(hosts)) = dns_config.remove("hosts")
        && !hosts.is_empty()
    {
        applied.insert("hosts".into(), hosts.clone().into());
        config.insert("hosts".into(), hosts.into());
        logging!(debug, Type::Core, "apply hosts configuration");
    }

    // Legacy layout: no `dns` root.
    let dns_override = match dns_config.remove("dns") {
        Some(Value::Mapping(dns)) => Some(dns),
        Some(_) => None,
        None => Some(dns_config),
    };
    if let Some(mut dns_override) = dns_override {
        dns_override.retain(|_, value| is_set(value));
        if !dns_override.is_empty() {
            applied.insert("dns".into(), dns_override.clone().into());
        }
        let mut dns = take_mapping(&mut config, "dns");
        let profile_nameserver = dns.get("nameserver").cloned();
        dns.extend(dns_override);
        ensure_fake_ip_range6(&mut dns);
        ensure_proxy_server_nameserver(&mut dns, profile_nameserver.as_ref());
        config.insert("dns".into(), dns.into());
        logging!(debug, Type::Core, "apply dns_config.yaml");
    }
    (config, applied)
}

/// Auto's temporary DNS safety constraint: an AAAA answer would hand an application a route
/// that cannot work. A missing `dns` block needs no change because `ipv6: false` already keeps
/// Mihomo from advertising IPv6 there.
pub(crate) fn constrain_dns_ipv6(mut config: Mapping) -> Mapping {
    if let Some(Value::Mapping(dns)) = config.get_mut("dns") {
        dns.insert(Value::from("ipv6"), Value::from(false));
    }
    config
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod fake_ip_tests {
    use super::{Mapping, Value, ensure_fake_ip_range6};

    fn dns(pairs: &[(&str, Value)]) -> Mapping {
        let mut map = Mapping::new();
        for (key, value) in pairs {
            map.insert(Value::from(*key), value.clone());
        }
        map
    }

    const RANGE6: &str = "2001:2::0/64";

    #[test]
    fn an_ipv6_fake_ip_setup_missing_its_range_gets_one() {
        let mut config = dns(&[("ipv6", Value::from(true)), ("enhanced-mode", Value::from("fake-ip"))]);

        ensure_fake_ip_range6(&mut config);

        assert_eq!(config.get(Value::from("fake-ip-range6")), Some(&Value::from(RANGE6)));
    }

    #[test]
    fn fake_ip_is_the_assumed_mode_when_unstated() {
        let mut config = dns(&[("ipv6", Value::from(true))]);

        ensure_fake_ip_range6(&mut config);

        assert_eq!(config.get(Value::from("fake-ip-range6")), Some(&Value::from(RANGE6)));
    }

    #[test]
    fn a_hand_edited_empty_range_counts_as_missing() {
        // Hand-edited YAML may leave the key present but empty.
        for blank in ["", "   "] {
            let mut config = dns(&[
                ("ipv6", Value::from(true)),
                ("enhanced-mode", Value::from("fake-ip")),
                ("fake-ip-range6", Value::from(blank)),
            ]);

            ensure_fake_ip_range6(&mut config);

            assert_eq!(
                config.get(Value::from("fake-ip-range6")),
                Some(&Value::from(RANGE6)),
                "blank range {blank:?} should be filled in"
            );
        }
    }

    #[test]
    fn an_existing_range_is_never_overwritten() {
        let mut config = dns(&[
            ("ipv6", Value::from(true)),
            ("enhanced-mode", Value::from("fake-ip")),
            ("fake-ip-range6", Value::from("fc00::1/64")),
        ]);

        ensure_fake_ip_range6(&mut config);

        assert_eq!(
            config.get(Value::from("fake-ip-range6")),
            Some(&Value::from("fc00::1/64"))
        );
    }

    #[test]
    fn nothing_is_added_without_ipv6_or_outside_fake_ip() {
        let mut without_ipv6 = dns(&[("enhanced-mode", Value::from("fake-ip"))]);
        ensure_fake_ip_range6(&mut without_ipv6);
        assert!(!without_ipv6.contains_key(Value::from("fake-ip-range6")));

        let mut redir_host = dns(&[
            ("ipv6", Value::from(true)),
            ("enhanced-mode", Value::from("redir-host")),
        ]);
        ensure_fake_ip_range6(&mut redir_host);
        assert!(!redir_host.contains_key(Value::from("fake-ip-range6")));
    }
}
