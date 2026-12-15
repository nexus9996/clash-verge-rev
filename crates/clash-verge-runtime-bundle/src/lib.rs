use anyhow::{Context as _, Result, bail};
use clash_verge_config_render::yaml_emitter;
use clash_verge_logging::{Type, logging};
use clash_verge_service_ipc::{RemoteProvider, RuntimeAsset, RuntimeBundle};
use clash_verge_yaml::{Mapping, Value};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path, PathBuf, Prefix};

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[usize::from(byte >> 4)] as char);
        out.push(HEX[usize::from(byte & 0x0f)] as char);
    }
    out
}

pub const GEO_ASSETS: &[&str] = &[
    "Country.mmdb",
    "ASN.mmdb",
    "geoip.dat",
    "geosite.dat",
    "geoip.metadb",
    "GeoSite.dat",
];

/// Provider identity used by the runtime config and core API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteProviderRef {
    pub section: &'static str,
    pub name: String,
    pub provider: RemoteProvider,
}

struct RuntimeParts {
    config: Value,
    assets: Vec<RuntimeAsset>,
    remote_providers: Vec<RemoteProviderRef>,
    /// Whether a provider path was actually changed.
    rewritten: bool,
}

#[tracing::instrument(
    name = "collect_runtime_bundle",
    skip_all,
    level = "debug",
    fields(config = %config_file.display(), core = %core_path.display())
)]
pub async fn collect_runtime_bundle(config_file: &Path, core_path: &Path) -> Result<RuntimeBundle> {
    let yaml = tokio::fs::read_to_string(config_file)
        .await
        .with_context(|| format!("failed to read runtime config {config_file:?}"))?;
    let config: Value =
        clash_verge_yaml::from_str(&yaml).with_context(|| format!("failed to parse runtime config {config_file:?}"))?;
    let config_root = config_file
        .parent()
        .ok_or_else(|| anyhow::anyhow!("runtime config has no parent directory"))?
        .to_path_buf();
    let core_path = core_path.to_path_buf();
    // Resolution canonicalizes provider paths and stats assets; keep that off the async runtime.
    tokio::task::spawn_blocking(move || runtime_bundle_from_parts(config, &config_root, &core_path, Some(&yaml)))
        .await
        .context("runtime bundle task failed")?
}

/// Builds the same bundle from the already generated mapping, skipping the file read and parse.
pub fn collect_runtime_bundle_from_config(
    config: Mapping,
    config_root: &Path,
    core_path: &Path,
    validated_yaml: Option<&str>,
) -> Result<RuntimeBundle> {
    runtime_bundle_from_parts(Value::Mapping(config), config_root, core_path, validated_yaml)
}

fn runtime_bundle_from_parts(
    config: Value,
    config_root: &Path,
    core_path: &Path,
    validated_yaml: Option<&str>,
) -> Result<RuntimeBundle> {
    let parts = collect_runtime_parts(config, config_root)?;
    let yaml = match validated_yaml {
        Some(yaml) if !parts.rewritten => yaml.to_owned(),
        _ => yaml_emitter::to_runtime_config_string(&parts.config)
            .context("failed to serialize service runtime config")?,
    };
    Ok(RuntimeBundle {
        yaml,
        assets: parts.assets,
        remote_providers: parts
            .remote_providers
            .into_iter()
            .map(|declared| declared.provider)
            .collect(),
        core_path: core_path.to_string_lossy().into_owned(),
    })
}

/// Reads the remote providers without cloning or rewriting the runtime config.
pub fn remote_providers_of(config: &Mapping, config_root: &Path) -> Result<Vec<RemoteProviderRef>> {
    let config_root = std::fs::canonicalize(config_root)?;
    // Start empty like `collect_runtime_parts`: geo assets are only reserved after providers,
    // so a provider may legitimately download into e.g. `geoip.dat`.
    let mut destinations = HashSet::new();
    let mut remote_providers = Vec::new();

    for section in ["proxy-providers", "rule-providers"] {
        let Some(providers) = config.get(section).and_then(Value::as_mapping) else {
            continue;
        };
        for (name, provider) in providers {
            let Some(provider) = provider.as_mapping() else {
                continue;
            };
            let Some(raw_path) = provider.get("path").and_then(Value::as_str) else {
                continue;
            };
            let is_remote = provider.get("type").and_then(Value::as_str) == Some("http");

            if !is_remote {
                if let Ok(source) = local_provider_source(&config_root, raw_path)
                    && let Ok(destination) = destination_below_root(&config_root, &source)
                {
                    destinations.insert(destination);
                }
                continue;
            }

            let Some(url) = provider.get("url").and_then(Value::as_str) else {
                logging!(
                    warn,
                    Type::Config,
                    "remote provider {name:?} declares no url; leaving its path to the core"
                );
                continue;
            };
            let destination = provider_destination(&config_root, raw_path)?;
            match remote_providers
                .iter()
                .find(|declared: &&RemoteProviderRef| declared.provider.destination == destination)
            {
                Some(declared) if declared.provider.url == url => {}
                Some(_) => bail!("runtime provider destination {destination:?} is declared for two different sources"),
                None => {
                    if !destinations.insert(destination.clone()) {
                        bail!("runtime provider destination {destination:?} is claimed more than once");
                    }
                    remote_providers.push(RemoteProviderRef {
                        section,
                        name: name.as_str().unwrap_or_default().to_owned(),
                        provider: RemoteProvider {
                            destination,
                            url: url.to_owned(),
                        },
                    });
                }
            }
        }
    }

    Ok(remote_providers)
}

#[derive(Default)]
struct ProviderPathOwners {
    remote: BTreeMap<String, Vec<(&'static str, Value)>>,
    local: bool,
}

pub fn resolve_provider_path_conflicts(config: &mut Mapping, config_root: &Path) -> Result<()> {
    let config_root = std::fs::canonicalize(config_root)?;
    let mut paths = BTreeMap::<String, ProviderPathOwners>::new();
    let mut reserved: HashSet<String> = GEO_ASSETS.iter().map(|name| (*name).to_owned()).collect();
    for section in ["proxy-providers", "rule-providers"] {
        let Some(providers) = config.get(section).and_then(Value::as_mapping) else {
            continue;
        };
        for (name, provider) in providers {
            let Some(raw_path) = provider.get("path").and_then(Value::as_str) else {
                continue;
            };
            let is_remote = provider.get("type").and_then(Value::as_str) == Some("http");
            let destination = if is_remote {
                provider_destination(&config_root, raw_path)
            } else {
                local_provider_source(&config_root, raw_path)
                    .and_then(|source| destination_below_root(&config_root, &source))
                    .or_else(|_| provider_destination(&config_root, raw_path))
            };
            let Ok(destination) = destination else {
                continue;
            };
            reserved.insert(destination.clone());
            let owners = paths.entry(destination).or_default();
            match (is_remote, provider.get("url").and_then(Value::as_str)) {
                (true, Some(url)) => owners
                    .remote
                    .entry(url.to_owned())
                    .or_default()
                    .push((section, name.clone())),
                _ => owners.local = true,
            }
        }
    }

    for (destination, owners) in paths {
        if owners.local || owners.remote.len() < 2 {
            continue;
        }
        // Allocate every source in a conflict group, so declaration order cannot select a cache's owner.
        for (url, providers) in owners.remote {
            let replacement = allocate_provider_destination(&destination, &url, &mut reserved);
            for (section, name) in providers {
                config[section][&name]["path"] = Value::String(replacement.clone());
                logging!(
                    warn,
                    Type::Config,
                    "provider {section}/{name:?} shared cache {destination:?} with another source; using {replacement:?}"
                );
            }
        }
    }
    Ok(())
}

fn allocate_provider_destination(destination: &str, url: &str, reserved: &mut HashSet<String>) -> String {
    let mut digest = Sha256::new();
    digest.update(destination.as_bytes());
    digest.update([0]);
    digest.update(url.as_bytes());
    let digest: String = hex_encode(&digest.finalize());
    let path = Path::new(destination);
    let extension = path
        .extension()
        .map_or_default(|ext| format!(".{}", ext.to_string_lossy()));
    let mut suffix = String::new();
    let mut sequence = 0;
    loop {
        let candidate = path
            .with_file_name(format!("cvr-{digest}{suffix}{extension}"))
            .to_string_lossy()
            .replace('\\', "/");
        if reserved.insert(candidate.clone()) {
            return candidate;
        }
        sequence += 1;
        suffix = format!("-{sequence}");
    }
}

#[tracing::instrument(name = "collect_runtime_parts", skip_all, level = "debug")]
fn collect_runtime_parts(mut config: Value, config_root: &Path) -> Result<RuntimeParts> {
    let config_root = std::fs::canonicalize(config_root)?;
    let mut assets = Vec::new();
    let mut destinations = HashSet::new();
    let mut remote_providers = Vec::new();
    let mut rewritten = false;

    collect_provider_assets(
        &mut config,
        "proxy-providers",
        &config_root,
        &mut destinations,
        &mut assets,
        &mut remote_providers,
        &mut rewritten,
    )?;
    collect_provider_assets(
        &mut config,
        "rule-providers",
        &config_root,
        &mut destinations,
        &mut assets,
        &mut remote_providers,
        &mut rewritten,
    )?;
    collect_ssh_private_keys(
        &mut config,
        &config_root,
        &mut destinations,
        &mut assets,
        &mut rewritten,
    );
    for filename in GEO_ASSETS {
        let source = config_root.join(filename);
        if source.is_file() && destinations.insert((*filename).to_string()) {
            assets.push(RuntimeAsset {
                source: std::fs::canonicalize(&source)?.to_string_lossy().into_owned(),
                destination: (*filename).to_string(),
            });
        }
    }

    Ok(RuntimeParts {
        config,
        assets,
        remote_providers,
        rewritten,
    })
}

/// Rewrites provider paths and records copied assets separately from core-downloaded providers.
/// Remote URLs let the service decide whether a core download cache remains reusable.
fn collect_provider_assets(
    config: &mut Value,
    section: &'static str,
    config_root: &Path,
    destinations: &mut HashSet<String>,
    assets: &mut Vec<RuntimeAsset>,
    remote_providers: &mut Vec<RemoteProviderRef>,
    rewritten: &mut bool,
) -> Result<()> {
    let Some(providers) = config
        .as_mapping_mut()
        .and_then(|mapping| mapping.get_mut(section))
        .and_then(Value::as_mapping_mut)
    else {
        return Ok(());
    };

    for (name, provider) in providers.iter_mut() {
        let Some(provider) = provider.as_mapping_mut() else {
            continue;
        };
        let Some(raw_path) = provider.get("path").and_then(Value::as_str) else {
            continue;
        };
        // Match mihomo's `type` classification and leave malformed-but-accepted providers untouched.
        let is_remote = provider.get("type").and_then(Value::as_str) == Some("http");
        let url = provider.get("url").and_then(Value::as_str).map(str::to_owned);
        let destination = match (is_remote, url) {
            (true, Some(url)) => {
                let destination = provider_destination(config_root, raw_path)?;
                // Reserve remote destinations too; copied and downloaded files must not collide.
                match remote_providers
                    .iter()
                    .find(|declared| declared.provider.destination == destination)
                {
                    Some(declared) if declared.provider.url == url => {}
                    Some(_) => {
                        bail!("runtime provider destination {destination:?} is declared for two different sources")
                    }
                    None => {
                        if !destinations.insert(destination.clone()) {
                            bail!("runtime provider destination {destination:?} is claimed more than once");
                        }
                        remote_providers.push(RemoteProviderRef {
                            section,
                            name: name.as_str().unwrap_or_default().to_owned(),
                            provider: RemoteProvider {
                                destination: destination.clone(),
                                url,
                            },
                        });
                    }
                }
                destination
            }
            (true, None) => {
                logging!(
                    warn,
                    Type::Config,
                    "remote provider {name:?} declares no url; leaving its path to the core"
                );
                continue;
            }
            (false, _) => {
                let Ok(source) = local_provider_source(config_root, raw_path) else {
                    logging!(
                        warn,
                        Type::Config,
                        "local provider {name:?} is unavailable at {raw_path:?}; leaving its path to the core"
                    );
                    continue;
                };
                let destination = destination_below_root(config_root, &source)?;
                if destinations.insert(destination.clone()) {
                    assets.push(RuntimeAsset {
                        source: source.to_string_lossy().into_owned(),
                        destination: destination.clone(),
                    });
                }
                destination
            }
        };
        let previous = provider.insert(Value::String("path".to_owned()), Value::String(destination.clone()));
        if previous.as_ref().and_then(Value::as_str) != Some(destination.as_str()) {
            *rewritten = true;
        }
    }
    Ok(())
}

/// Stages file-based ssh keys, which mihomo resolves against the core home directory.
fn collect_ssh_private_keys(
    config: &mut Value,
    config_root: &Path,
    destinations: &mut HashSet<String>,
    assets: &mut Vec<RuntimeAsset>,
    rewritten: &mut bool,
) {
    let Some(config) = config.as_mapping_mut() else {
        return;
    };
    // mihomo parses `payload` for every provider type, eagerly as fallback proxies for file and http.
    let mut proxy_lists = Vec::new();
    for (key, value) in config.iter_mut() {
        match key.as_str() {
            Some("proxies") => proxy_lists.extend(value.as_sequence_mut()),
            Some("proxy-providers") => proxy_lists.extend(
                value
                    .as_mapping_mut()
                    .into_iter()
                    .flat_map(Mapping::values_mut)
                    .filter_map(|provider| provider.get_mut("payload").and_then(Value::as_sequence_mut)),
            ),
            _ => {}
        }
    }

    for proxy in proxy_lists.into_iter().flatten().filter_map(Value::as_mapping_mut) {
        if proxy.get("type").and_then(Value::as_str) != Some("ssh") {
            continue;
        }
        // mihomo reads any value containing "PRIVATE KEY" as inline key material.
        let Some(raw_path) = proxy
            .get("private-key")
            .and_then(Value::as_str)
            .filter(|key| !key.is_empty() && !key.contains("PRIVATE KEY") && is_local_path(key))
        else {
            continue;
        };
        let Some(source) = local_provider_source(config_root, raw_path)
            .ok()
            .filter(|source| source.is_file())
        else {
            let name = proxy.get("name").and_then(Value::as_str).unwrap_or_default();
            logging!(
                warn,
                Type::Config,
                "ssh proxy {name:?} private key is unavailable below the config root; leaving it to the core"
            );
            continue;
        };
        // A root-level alias keeps the user's path away from service name rules and mihomo's inline-key test.
        let source = source.to_string_lossy().into_owned();
        let destination = allocate_provider_destination("ssh-private-key", &source, destinations);
        assets.push(RuntimeAsset {
            source,
            destination: destination.clone(),
        });
        proxy.insert(Value::String("private-key".to_owned()), Value::String(destination));
        *rewritten = true;
    }
}

/// Resolving a UNC or device path would authenticate to its server, so those stay with the core.
fn is_local_path(raw_path: &str) -> bool {
    match Path::new(raw_path).components().next() {
        Some(Component::Prefix(prefix)) => matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => true,
    }
}

fn local_provider_source(config_root: &Path, raw_path: &str) -> Result<PathBuf> {
    let path = Path::new(raw_path);
    let source = if path.is_absolute() {
        path.to_path_buf()
    } else {
        config_root.join(path)
    };
    let canonical_source =
        std::fs::canonicalize(&source).with_context(|| format!("local runtime provider is unavailable: {source:?}"))?;
    canonical_source
        .strip_prefix(config_root)
        .map_err(|_| anyhow::anyhow!("local runtime provider is outside the config root: {canonical_source:?}"))?;
    Ok(canonical_source)
}

fn provider_destination(config_root: &Path, raw_path: &str) -> Result<String> {
    let path = Path::new(raw_path);
    if path
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        bail!("runtime provider destination traverses outside the runtime");
    }
    if path.is_absolute() {
        let normalized = canonicalize_with_missing_tail(path)?;
        destination_below_root(config_root, &normalized)
    } else {
        normalized_destination(path)
    }
}

fn canonicalize_with_missing_tail(path: &Path) -> Result<PathBuf> {
    let mut ancestor = path;
    let mut tail = Vec::new();
    while !ancestor.exists() {
        let name = ancestor
            .file_name()
            .ok_or_else(|| anyhow::anyhow!("runtime provider path has no existing ancestor: {path:?}"))?;
        tail.push(name.to_owned());
        ancestor = ancestor
            .parent()
            .ok_or_else(|| anyhow::anyhow!("runtime provider path has no existing ancestor: {path:?}"))?;
    }
    let mut normalized = std::fs::canonicalize(ancestor)?;
    for component in tail.iter().rev() {
        normalized.push(component);
    }
    Ok(normalized)
}

fn destination_below_root(config_root: &Path, path: &Path) -> Result<String> {
    let relative = path
        .strip_prefix(config_root)
        .map_err(|_| anyhow::anyhow!("runtime provider path is outside the config root: {path:?}"))?;
    normalized_destination(relative)
}

fn normalized_destination(relative: &Path) -> Result<String> {
    let mut destination = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::Normal(component) => destination.push(component),
            Component::CurDir => {}
            _ => bail!("local runtime provider destination traverses outside the runtime"),
        }
    }
    if destination.as_os_str().is_empty() {
        bail!("local runtime provider destination is empty");
    }
    Ok(destination.to_string_lossy().replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::{
        collect_runtime_bundle, collect_runtime_bundle_from_config, collect_runtime_parts, remote_providers_of,
        resolve_provider_path_conflicts,
    };

    #[tokio::test]
    async fn in_memory_bundle_matches_the_file_bundle() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-memory-bundle-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "proxy-providers:\n  Alpha:\n    type: http\n    url: https://one.example/alpha.yaml\n    path: ./providers/alpha.yaml\n",
        )?;
        let file = root.join("config.yaml");
        let yaml = clash_verge_yaml::to_string(&config)?;
        std::fs::write(&file, &yaml)?;
        let core = root.join("mihomo");

        let from_file = collect_runtime_bundle(&file, &core).await?;
        let from_memory = collect_runtime_bundle_from_config(config, &root, &core, Some(&yaml))?;
        assert_eq!(from_memory, from_file);

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn validated_yaml_is_reused_when_no_provider_path_changes() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-yaml-reuse-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "mixed-port: 7897\nproxies:\n  - {name: one, type: ss}\nrules:\n  - MATCH,one\n",
        )?;
        let yaml = clash_verge_yaml::to_string(&config)?;
        let core = root.join("mihomo");

        let from_memory = collect_runtime_bundle_from_config(config, &root, &core, Some(&yaml))?;
        assert_eq!(from_memory.yaml, yaml);

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn ssh_private_key_rewrite_invalidates_validated_yaml() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-ssh-key-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        std::fs::write(root.join("id_ed25519"), b"key")?;
        let config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "proxies:\n  - {name: ssh, type: ssh, server: example.com, port: 22, username: root, private-key: id_ed25519}\n",
        )?;
        let yaml = clash_verge_yaml::to_string(&config)?;

        let bundle = collect_runtime_bundle_from_config(config, &root, &root.join("mihomo"), Some(&yaml))?;

        let bundled: clash_verge_yaml::Value = clash_verge_yaml::from_str(&bundle.yaml)?;
        let private_key = bundled["proxies"][0]["private-key"].as_str().unwrap_or_default();
        assert_ne!(private_key, "id_ed25519");
        assert_eq!(bundle.assets.len(), 1);
        assert_eq!(bundle.assets[0].destination, private_key);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn read_only_remote_provider_readback_matches_the_bundle() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-remote-readback-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "proxy-providers:\n  Alpha:\n    type: http\n    url: https://one.example/alpha.yaml\n    path: ./providers/alpha.yaml\n  Beta:\n    type: http\n    url: https://two.example/beta.yaml\n    path: providers/beta.yaml\n",
        )?;
        let root = std::fs::canonicalize(root)?;
        let expected = collect_runtime_parts(clash_verge_yaml::Value::Mapping(config.clone()), &root)?.remote_providers;

        assert_eq!(remote_providers_of(&config, &root)?, expected);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn remote_provider_destination_may_use_a_geo_asset_name() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-geo-provider-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let root = std::fs::canonicalize(root)?;
        let config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "proxy-providers:\n  Geo:\n    type: http\n    url: https://example.com/geoip.dat\n    path: geoip.dat\n",
        )?;

        let expected = collect_runtime_parts(clash_verge_yaml::Value::Mapping(config.clone()), &root)?.remote_providers;
        assert_eq!(expected.len(), 1);
        assert_eq!(remote_providers_of(&config, &root)?, expected);

        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn conflicting_sources_get_separate_paths_in_config_bundle_and_readback() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-provider-paths-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let mut config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "rule-providers:\n  AppleDev:\n    type: http\n    url: https://one.example/AppleDev.yaml\n    path: ./providers/rule/AppleDev.yaml\n  mirror:\n    type: http\n    url: https://two.example/AppleDev.yaml\n    path: providers/rule/AppleDev.yaml\n",
        )?;
        let original = config.clone();
        let root = std::fs::canonicalize(root)?;
        let mut reordered = config.clone();
        reordered["rule-providers"] = clash_verge_yaml::from_str(&format!(
            "mirror:\n  type: http\n  url: https://two.example/AppleDev.yaml\n  path: {}\nAppleDev:\n  type: http\n  url: https://one.example/AppleDev.yaml\n  path: providers/rule/AppleDev.yaml\n",
            root.join("providers/rule/AppleDev.yaml").display(),
        ))?;

        resolve_provider_path_conflicts(&mut config, &root)?;
        let config_file = root.join("config.yaml");
        std::fs::write(&config_file, clash_verge_yaml::to_string(&config)?)?;
        let bundle = collect_runtime_bundle(&config_file, &root.join("mihomo")).await?;
        let paths = &config["rule-providers"];
        assert_ne!(paths["AppleDev"]["path"], paths["mirror"]["path"]);
        resolve_provider_path_conflicts(&mut reordered, &root)?;
        assert_eq!(
            config, reordered,
            "path allocation must not depend on declaration order or path spelling"
        );
        let resolved = config.clone();
        resolve_provider_path_conflicts(&mut config, &root)?;
        assert_eq!(
            config, resolved,
            "resolving an already generated config must be idempotent"
        );

        assert_eq!(
            clash_verge_yaml::from_str::<clash_verge_yaml::Mapping>(&bundle.yaml)?,
            config
        );
        let readback = remote_providers_of(&config, &root)?;
        assert_eq!(bundle.remote_providers.len(), 2);
        for declared in readback {
            assert!(bundle.remote_providers.contains(&declared.provider));
            assert_eq!(
                config[declared.section][&declared.name]["path"],
                declared.provider.destination
            );
            assert_eq!(
                config[declared.section][&declared.name]["url"],
                original[declared.section][&declared.name]["url"]
            );
        }
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn allocated_provider_paths_do_not_claim_another_declared_path() -> anyhow::Result<()> {
        let root = std::env::temp_dir();
        let original: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "proxy-providers:\n  a:\n    type: http\n    url: https://one.example/p.yaml\n    path: ./providers/shared.yaml\nrule-providers:\n  b:\n    type: http\n    url: https://two.example/r.yaml\n    path: ./providers/shared.yaml\n",
        )?;
        let mut config = original.clone();
        resolve_provider_path_conflicts(&mut config, &root)?;
        let allocated = config["proxy-providers"]["a"]["path"].clone();
        let mut config = original;
        config["rule-providers"]["reserved"] = clash_verge_yaml::from_str("type: file\npath: placeholder")?;
        config["rule-providers"]["reserved"]["path"] = allocated.clone();
        resolve_provider_path_conflicts(&mut config, &root)?;
        assert_ne!(config["proxy-providers"]["a"]["path"], allocated);
        assert_ne!(
            config["proxy-providers"]["a"]["path"],
            config["rule-providers"]["b"]["path"]
        );
        assert_eq!(config["rule-providers"]["reserved"]["path"], allocated);
        Ok(())
    }

    #[test]
    fn provider_path_resolution_leaves_shared_sources_and_local_files_unchanged() -> anyhow::Result<()> {
        let mut config: clash_verge_yaml::Mapping = clash_verge_yaml::from_str(
            "rule-providers:\n  a:\n    type: http\n    url: https://one.example/r.yaml\n    path: ./rules/shared.yaml\n  b:\n    type: http\n    url: https://one.example/r.yaml\n    path: ./rules/shared.yaml\n  local:\n    type: file\n    path: ./rules/local.yaml\n  remote:\n    type: http\n    url: https://two.example/r.yaml\n    path: ./rules/local.yaml\n  mirror:\n    type: http\n    url: https://three.example/r.yaml\n    path: ./rules/local.yaml\n",
        )?;
        let original = config.clone();
        resolve_provider_path_conflicts(&mut config, &std::env::temp_dir())?;
        assert_eq!(config, original);
        Ok(())
    }

    #[tokio::test]
    async fn collects_only_local_providers_and_existing_geo_assets() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-runtime-bundle-{}", std::process::id()));
        std::fs::create_dir_all(root.join("providers"))?;
        std::fs::write(root.join("providers/local.yaml"), b"proxies: []\n")?;
        std::fs::write(root.join("Country.mmdb"), b"geo")?;
        let config = root.join("config.yaml");
        let absolute_local = root.join("providers/local.yaml");
        let absolute_remote = root.join("providers/remote.yaml");
        std::fs::write(
            &config,
            format!(
                "proxy-providers:\n  local:\n    type: file\n    path: {}\n  remote:\n    type: http\n    url: https://example.com/p.yaml\n    path: {}\nrule-providers: {{}}\n",
                absolute_local.display(),
                absolute_remote.display()
            ),
        )?;
        let core = root.join("mihomo");
        std::fs::write(&core, b"core")?;

        let bundle = collect_runtime_bundle(&config, &core).await?;

        let bundled_config: clash_verge_yaml::Value = clash_verge_yaml::from_str(&bundle.yaml)?;
        assert_eq!(
            bundled_config["proxy-providers"]["local"]["path"].as_str(),
            Some("providers/local.yaml")
        );
        assert_eq!(
            bundled_config["proxy-providers"]["remote"]["path"].as_str(),
            Some("providers/remote.yaml")
        );
        assert!(!bundle.yaml.contains(&root.to_string_lossy().into_owned()));
        assert!(
            bundle
                .assets
                .iter()
                .any(|asset| asset.destination == "providers/local.yaml")
        );
        assert!(bundle.assets.iter().any(|asset| asset.destination == "Country.mmdb"));
        assert!(!bundle.assets.iter().any(|asset| asset.destination.contains("remote")));
        // Remote declarations preserve service-side cache reuse.
        assert_eq!(
            bundle
                .remote_providers
                .iter()
                .map(|provider| (provider.destination.as_str(), provider.url.as_str()))
                .collect::<Vec<_>>(),
            [("providers/remote.yaml", "https://example.com/p.yaml")],
            "the declaration must pair the rewritten destination with the url, not the original path"
        );
        assert!(
            !bundle
                .assets
                .iter()
                .any(|asset| asset.destination.contains("geoip.dat"))
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn two_names_for_one_remote_file_are_folded_rather_than_refused() -> anyhow::Result<()> {
        // Identical repeats are one service-side file and are safe to fold.
        let root = std::env::temp_dir().join(format!("clash-verge-bundle-dup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        std::fs::write(
            &config,
            "rule-providers:\n  a:\n    type: http\n    url: https://one.example/x.yaml\n    path: ./rules/x.yaml\n  b:\n    type: http\n    url: https://one.example/x.yaml\n    path: ./rules/x.yaml\n",
        )?;
        let core = root.join("mihomo");
        std::fs::write(&core, b"core")?;

        let bundle = collect_runtime_bundle(&config, &core).await?;

        assert_eq!(bundle.remote_providers.len(), 1, "one file, declared twice");
        assert_eq!(bundle.remote_providers[0].destination, "rules/x.yaml");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn two_sources_for_one_remote_file_are_refused() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-bundle-conflict-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        std::fs::write(
            &config,
            "rule-providers:\n  a:\n    type: http\n    url: https://one.example/x.yaml\n    path: ./rules/x.yaml\n  b:\n    type: http\n    url: https://two.example/x.yaml\n    path: ./rules/x.yaml\n",
        )?;
        let core = root.join("mihomo");
        std::fs::write(&core, b"core")?;

        let Err(error) = collect_runtime_bundle(&config, &core).await else {
            anyhow::bail!("two sources cannot own one file");
        };

        assert!(error.to_string().contains("two different sources"), "{error}");
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn an_odd_provider_is_left_alone_instead_of_failing_the_whole_bundle() -> anyhow::Result<()> {
        // Odd providers accepted by mihomo must not block the rest of the bundle.
        let root = std::env::temp_dir().join(format!("clash-verge-bundle-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        std::fs::write(
            &config,
            "rule-providers:\n  nourl:\n    type: http\n    path: ./rules/nourl.yaml\n  missing:\n    type: inline\n    url: https://one.example/i.yaml\n    path: ./rules/missing.yaml\n  good:\n    type: http\n    url: https://one.example/g.yaml\n    path: ./rules/g.yaml\n",
        )?;
        let core = root.join("mihomo");
        std::fs::write(&core, b"core")?;

        let bundle = collect_runtime_bundle(&config, &core).await?;

        assert_eq!(
            bundle.remote_providers.len(),
            1,
            "only the provider that could be classified is declared"
        );
        assert_eq!(bundle.remote_providers[0].destination, "rules/g.yaml");
        let reserialized: clash_verge_yaml::Value = clash_verge_yaml::from_str(&bundle.yaml)?;
        assert_eq!(
            reserialized["rule-providers"]["nourl"]["path"].as_str(),
            Some("./rules/nourl.yaml"),
            "an unclassifiable provider keeps the path the core was given"
        );
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[tokio::test]
    async fn rejects_provider_paths_outside_the_config_root() -> anyhow::Result<()> {
        let root = std::env::temp_dir().join(format!("clash-verge-runtime-bundle-outside-{}", std::process::id()));
        std::fs::create_dir_all(&root)?;
        let config = root.join("config.yaml");
        let outside = root
            .parent()
            .ok_or_else(|| anyhow::anyhow!("test root has no parent"))?
            .join(format!("outside-{}.yaml", std::process::id()));
        std::fs::write(
            &config,
            format!(
                "proxy-providers:\n  remote:\n    type: http\n    url: https://example.com/p.yaml\n    path: {}\n",
                outside.display()
            ),
        )?;
        let core = root.join("mihomo");
        std::fs::write(&core, b"core")?;

        let Err(error) = collect_runtime_bundle(&config, &core).await else {
            anyhow::bail!("outside provider path must be rejected");
        };

        assert!(error.to_string().contains("outside the config root"));
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
