use crate::take_mapping;
use clash_verge_yaml::{Mapping, Value};

/// App-owned control-plane keys; DNS settings are captured separately.
const CONTROL_PLANE_KEYS: &[&str] = &[
    "external-controller",
    #[cfg(unix)]
    "external-controller-unix",
    #[cfg(windows)]
    "external-controller-pipe",
    "external-controller-cors",
    "secret",
    "mixed-port",
    "socks-port",
    "port",
    #[cfg(not(target_os = "windows"))]
    "redir-port",
    #[cfg(target_os = "linux")]
    "tproxy-port",
    "mode",
    "allow-lan",
    "log-level",
    "ipv6",
    "unified-delay",
];

/// App-owned fields: captured after the app derives them, enforced after every override.
pub(crate) struct AuthoritativeFields {
    control_plane: Mapping,
    tun: Mapping,
    dns: Mapping,
    hosts: Option<Value>,
}

impl AuthoritativeFields {
    pub(crate) fn capture(config: &Mapping, gui_tun_keys: &[Value], mut dns_settings: Mapping) -> Self {
        Self {
            control_plane: snapshot_control_plane(config),
            tun: snapshot_tun(config, gui_tun_keys),
            dns: take_mapping(&mut dns_settings, "dns"),
            hosts: dns_settings.remove("hosts"),
        }
    }

    pub(crate) fn enforce(self, config: Mapping) -> Mapping {
        let config = enforce_control_plane(config, self.control_plane);
        let mut config = enforce_tun(config, self.tun);
        if !self.dns.is_empty() {
            let mut dns = take_mapping(&mut config, "dns");
            dns.extend(self.dns);
            config.insert("dns".into(), dns.into());
        }
        if let Some(hosts) = self.hosts {
            config.insert("hosts".into(), hosts);
        }
        config
    }

    /// Auto owns `dns.ipv6` while the underlay has no usable IPv6: an AAAA answer would hand an
    /// application a route that cannot work. The DNS page's value is not rewritten and returns
    /// with the next generation once IPv6 does.
    pub(crate) fn constrain_dns_ipv6(&mut self) {
        self.dns.insert(Value::from("ipv6"), Value::from(false));
    }

    /// The owned values as `config` holds them now, for diffing one override.
    pub(crate) fn current(&self, config: &Mapping) -> Self {
        let tun_keys: Vec<Value> = self.tun.keys().cloned().collect();
        let dns = config.get("dns").and_then(Value::as_mapping);
        Self {
            control_plane: snapshot_control_plane(config),
            tun: snapshot_tun(config, &tun_keys),
            dns: self
                .dns
                .keys()
                .filter_map(|key| Some((key.clone(), dns?.get(key)?.clone())))
                .collect(),
            hosts: self.hosts.as_ref().and_then(|_| config.get("hosts")).cloned(),
        }
    }

    /// Owned keys an override set to a conflicting value; `enforce` discards those writes.
    pub(crate) fn overridden(&self, before: &Self, after: &Self) -> Vec<String> {
        let mut keys = Vec::new();
        for &key in CONTROL_PLANE_KEYS {
            if conflicting_write(
                before.control_plane.get(Value::from(key)),
                after.control_plane.get(Value::from(key)),
                self.control_plane.get(Value::from(key)),
            ) {
                keys.push(key.into());
            }
        }
        for key in self.tun.keys() {
            if conflicting_write(before.tun.get(key), after.tun.get(key), self.tun.get(key)) {
                keys.push(format!("tun.{}", key.as_str().unwrap_or_default()));
            }
        }
        for key in self.dns.keys() {
            if conflicting_write(before.dns.get(key), after.dns.get(key), self.dns.get(key)) {
                keys.push(format!("dns.{}", key.as_str().unwrap_or_default()));
            }
        }
        if self.hosts.is_some() && conflicting_write(before.hosts.as_ref(), after.hosts.as_ref(), self.hosts.as_ref()) {
            keys.push("hosts".into());
        }
        keys
    }
}

/// A discarded write names a value the override actually set. Dropping an owned key is not a
/// write: enforcement restores it without contradicting anything the override said, so it must
/// not be reported as a discarded setting.
fn conflicting_write(before: Option<&Value>, after: Option<&Value>, owned: Option<&Value>) -> bool {
    after.is_some() && after != before && after != owned
}

pub(crate) fn discarded_note(key: std::string::String) -> (std::string::String, std::string::String) {
    (
        "warn".into(),
        format!("`{key}` is managed by Settings; the value written here was discarded"),
    )
}

/// 手动 merge/script 前保存 app 最终控制面值,只记录当前存在的键。
pub(crate) fn snapshot_control_plane(config: &Mapping) -> Mapping {
    let mut snapshot = Mapping::new();
    for &key in CONTROL_PLANE_KEYS {
        let key = Value::from(key);
        if let Some(value) = config.get(&key) {
            snapshot.insert(key, value.clone());
        }
    }
    snapshot
}

/// 手动覆盖后恢复控制面快照;快照缺失的控制面键从最终配置删除。
pub(crate) fn enforce_control_plane(mut config: Mapping, snapshot: Mapping) -> Mapping {
    for &key in CONTROL_PLANE_KEYS {
        let key = Value::from(key);
        if !snapshot.contains_key(&key) {
            config.remove(&key);
        }
    }
    config.extend(snapshot);
    config
}

/// Only saved GUI fields and the verge switch override profile settings.
pub(crate) fn gui_tun_keys(clash_config: &Mapping) -> Vec<Value> {
    let mut keys = vec![Value::from("enable")];
    if let Some(Value::Mapping(tun)) = clash_config.get("tun") {
        keys.extend(
            crate::tun::GUI_KEYS
                .iter()
                .filter(|key| tun.get(**key).is_some_and(|value| !value.is_null()))
                .map(|key| Value::from(*key)),
        );
    }
    keys
}

fn snapshot_tun(config: &Mapping, gui_tun_keys: &[Value]) -> Mapping {
    let mut snapshot = Mapping::new();
    if let Some(Value::Mapping(tun)) = config.get("tun") {
        for key in gui_tun_keys {
            if let Some(value) = tun.get(key) {
                snapshot.insert(key.clone(), value.clone());
            }
        }
    }
    snapshot
}

fn enforce_tun(mut config: Mapping, snapshot: Mapping) -> Mapping {
    if snapshot.is_empty() {
        return config;
    }
    let mut tun = take_mapping(&mut config, "tun");
    tun.extend(snapshot);
    config.insert(Value::from("tun"), Value::Mapping(tun));
    config
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod authoritative_field_tests {
    use super::{AuthoritativeFields, Mapping, Value};
    use crate::dns::constrain_dns_ipv6;

    fn config_with(pairs: &[(&str, Value)]) -> Mapping {
        let mut config = Mapping::new();
        for (key, value) in pairs {
            config.insert(Value::from(*key), value.clone());
        }
        config
    }

    fn dns_with_ipv6(enabled: bool) -> Value {
        let mut dns = Mapping::new();
        dns.insert(Value::from("ipv6"), Value::from(enabled));
        dns.insert(Value::from("enable"), Value::from(true));
        Value::Mapping(dns)
    }

    #[test]
    fn an_override_cannot_change_a_field_the_app_owns() {
        let derived = config_with(&[("mode", Value::from("rule")), ("secret", Value::from("ours"))]);
        let authoritative = AuthoritativeFields::capture(&derived, &[], Mapping::new());

        let overridden = config_with(&[("mode", Value::from("global")), ("secret", Value::from("theirs"))]);
        let result = authoritative.enforce(overridden);

        assert_eq!(result.get(Value::from("mode")), Some(&Value::from("rule")));
        assert_eq!(result.get(Value::from("secret")), Some(&Value::from("ours")));
    }

    #[test]
    fn an_override_cannot_introduce_a_field_the_app_left_out() {
        // The app decided not to expose the external controller; a profile must not re-add it.
        let derived = Mapping::new();
        let authoritative = AuthoritativeFields::capture(&derived, &[], Mapping::new());

        let overridden = config_with(&[("external-controller", Value::from("0.0.0.0:9090"))]);
        let result = authoritative.enforce(overridden);

        assert!(!result.contains_key(Value::from("external-controller")));
    }

    #[test]
    fn fields_the_app_does_not_own_survive_an_override() {
        let derived = config_with(&[("mode", Value::from("rule"))]);
        let authoritative = AuthoritativeFields::capture(&derived, &[], Mapping::new());

        let overridden = config_with(&[("mode", Value::from("global")), ("profile-key", Value::from(1))]);
        let result = authoritative.enforce(overridden);

        assert_eq!(result.get(Value::from("profile-key")), Some(&Value::from(1)));
    }

    #[test]
    fn omitting_owned_fields_is_not_a_discarded_write() {
        let mut tun = Mapping::new();
        tun.insert(Value::from("stack"), Value::from("mips"));
        tun.insert(Value::from("mtu"), Value::from(1500));
        let derived = config_with(&[("mode", Value::from("rule")), ("tun", Value::Mapping(tun))]);
        let gui_tun_keys = vec![Value::from("stack"), Value::from("mtu")];
        let authoritative = AuthoritativeFields::capture(&derived, &gui_tun_keys, Mapping::new());

        // A script replaces the tun block with unrelated keys and drops the app-owned ones.
        let mut scripted_tun = Mapping::new();
        scripted_tun.insert(Value::from("gso"), Value::from(true));
        let replaced = config_with(&[("mode", Value::from("rule")), ("tun", Value::Mapping(scripted_tun))]);
        assert!(
            authoritative
                .overridden(&authoritative, &authoritative.current(&replaced))
                .is_empty(),
            "dropping an owned key is not a write; enforcement restores it silently"
        );

        // An explicit conflicting value is still reported.
        let conflicting = config_with(&[("mode", Value::from("global"))]);
        let discarded = authoritative.overridden(&authoritative, &authoritative.current(&conflicting));
        assert_eq!(discarded.len(), 1);
        assert!(discarded[0] == "mode");
    }

    #[test]
    fn dns_ipv6_is_only_reclaimed_when_the_dns_page_owns_it() {
        let derived = config_with(&[("dns", dns_with_ipv6(true))]);

        let owned = AuthoritativeFields::capture(&derived, &[], derived.clone());
        let restored = owned.enforce(config_with(&[("dns", dns_with_ipv6(false))]));
        assert_eq!(
            restored.get(Value::from("dns")).and_then(|dns| dns.get("ipv6")),
            Some(&Value::from(true)),
            "with the DNS page on, the app's value wins"
        );

        let unowned = AuthoritativeFields::capture(&derived, &[], Mapping::new());
        let left_alone = unowned.enforce(config_with(&[("dns", dns_with_ipv6(false))]));
        assert_eq!(
            left_alone.get(Value::from("dns")).and_then(|dns| dns.get("ipv6")),
            Some(&Value::from(false)),
            "with the DNS page off, an override may set it"
        );
    }

    #[test]
    fn auto_ipv4_only_owns_dns_ipv6_until_ipv6_returns() {
        let page_value = config_with(&[("dns", dns_with_ipv6(true))]);
        let constrained_base = constrain_dns_ipv6(page_value.clone());
        assert_eq!(
            constrained_base.get(Value::from("dns")).and_then(|dns| dns.get("ipv6")),
            Some(&Value::from(false)),
            "extensions must see the constrained base value"
        );

        let mut authoritative = AuthoritativeFields::capture(&page_value, &[], page_value.clone());
        authoritative.constrain_dns_ipv6();
        let enforced = authoritative.enforce(config_with(&[("dns", dns_with_ipv6(true))]));
        assert_eq!(
            enforced.get(Value::from("dns")).and_then(|dns| dns.get("ipv6")),
            Some(&Value::from(false)),
            "an extension must not restore the DNS page's AAAA policy"
        );

        // The DNS page's value is not rewritten: without the constraint it still wins.
        let unconstrained = AuthoritativeFields::capture(&page_value, &[], page_value.clone());
        let restored = unconstrained.enforce(config_with(&[("dns", dns_with_ipv6(true))]));
        assert_eq!(
            restored.get(Value::from("dns")).and_then(|dns| dns.get("ipv6")),
            Some(&Value::from(true))
        );

        let bare = constrain_dns_ipv6(config_with(&[("mode", Value::from("rule"))]));
        assert!(!bare.contains_key(Value::from("dns")), "no DNS block to constrain");
    }

    #[test]
    fn restoring_dns_settings_reinstates_a_removed_dns_block() {
        let derived = config_with(&[("dns", dns_with_ipv6(true))]);
        let authoritative = AuthoritativeFields::capture(&derived, &[], derived.clone());

        let result = authoritative.enforce(Mapping::new());

        assert_eq!(result["dns"], derived["dns"]);
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::panic, reason = "tests assert by panicking")]
mod gui_tun_field_tests {
    use super::{Mapping, Value, enforce_tun, gui_tun_keys, snapshot_tun};

    fn mapping(yaml: &str) -> Mapping {
        clash_verge_yaml::from_str(yaml).expect("test config should be valid")
    }

    fn tun_mapping(config: &Mapping) -> &Mapping {
        config
            .get(Value::from("tun"))
            .and_then(Value::as_mapping)
            .expect("tun should be a mapping")
    }

    fn capture_gui_tun(config: &Mapping) -> Mapping {
        snapshot_tun(config, &gui_tun_keys(config))
    }

    #[test]
    fn dns_mode_is_one_of_the_saved_gui_tun_keys() {
        assert!(crate::tun::GUI_KEYS.contains(&"dns-mode"));
    }

    #[test]
    fn only_saved_gui_tun_keys_are_captured() {
        let gui_config = mapping("tun: {'dns-mode': native, mtu: 1400, gso: false}");

        let keys = gui_tun_keys(&gui_config);
        let names = keys.iter().filter_map(Value::as_str).collect::<Vec<_>>();

        assert_eq!(names, vec!["enable", "dns-mode", "mtu"]);
    }

    #[test]
    fn saved_dns_mode_overrides_the_profile_value() {
        let gui_config = mapping("tun: {'dns-mode': native}");
        let merged = mapping("tun: {'dns-mode': hijack, stack: gvisor}");

        let enforced = enforce_tun(merged, capture_gui_tun(&gui_config));
        let tun = tun_mapping(&enforced);

        assert_eq!(tun.get(Value::from("dns-mode")), Some(&Value::from("native")));
        assert_eq!(tun.get(Value::from("stack")), Some(&Value::from("gvisor")));
    }

    #[test]
    fn profile_dns_mode_survives_when_the_gui_has_not_saved_one() {
        let gui_config = mapping("tun: {'auto-route': true}");
        let merged = mapping("tun: {'dns-mode': hijack}");

        let enforced = enforce_tun(merged, capture_gui_tun(&gui_config));
        let tun = tun_mapping(&enforced);

        assert_eq!(tun.get(Value::from("dns-mode")), Some(&Value::from("hijack")));
    }
}
