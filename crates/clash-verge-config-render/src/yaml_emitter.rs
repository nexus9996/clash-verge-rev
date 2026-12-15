use anyhow::{Context as _, Result};
use granit_parser::{Event, Parser, ScalarStyle};
use serde::Serialize;

#[tracing::instrument(name = "yaml_mihomo_serialize", skip_all, level = "debug")]
pub fn to_mihomo_config_string<T: Serialize>(data: &T) -> Result<String> {
    let yaml = to_runtime_config_string(data)?;
    if !yaml.contains("fake-ip-filter:") {
        return Ok(yaml);
    }
    Ok(quote_fake_ip_filter_wildcards(&yaml))
}

/// Applies only the mihomo-specific rewrite to an already runtime-serialized document.
#[tracing::instrument(
    name = "yaml_mihomo_rewrite",
    skip_all,
    level = "debug",
    fields(bytes = yaml.len())
)]
pub fn to_mihomo_config_string_from_yaml(yaml: &str) -> String {
    if !yaml.contains("fake-ip-filter:") {
        return yaml.to_owned();
    }
    quote_fake_ip_filter_wildcards(yaml)
}

#[tracing::instrument(name = "yaml_runtime_serialize", skip_all, level = "debug")]
pub fn to_runtime_config_string<T: Serialize>(data: &T) -> Result<String> {
    let yaml = clash_verge_yaml::to_string(data)?;
    if !may_contain_date_like_scalar(&yaml) {
        return Ok(yaml);
    }
    quote_date_like_strings(&yaml)
}

/// A plain date-like scalar is the only shape the rewrite below can match, so documents
/// without one do not need a second full parse.
fn may_contain_date_like_scalar(yaml: &str) -> bool {
    yaml.as_bytes()
        .windows(5)
        .any(|window| window[4] == b'-' && window[..4].iter().all(u8::is_ascii_digit))
}

#[tracing::instrument(
    name = "yaml_quote_date_like",
    skip_all,
    level = "debug",
    fields(bytes = yaml.len())
)]
fn quote_date_like_strings(yaml: &str) -> Result<String> {
    let mut result = String::with_capacity(yaml.len());
    let mut copied = 0;

    for event in Parser::new_from_str(yaml) {
        let (Event::Scalar(value, ScalarStyle::Plain, _, None), span) = event? else {
            continue;
        };
        if !value
            .as_bytes()
            .get(..5)
            .is_some_and(|prefix| prefix[4] == b'-' && prefix[..4].iter().all(u8::is_ascii_digit))
        {
            continue;
        }

        let range = span.byte_range().context("missing YAML scalar byte range")?;
        result.push_str(&yaml[copied..range.start]);
        result.push_str(&serde_json::to_string(value.as_ref())?);
        copied = range.end;
    }

    result.push_str(&yaml[copied..]);
    Ok(result)
}

#[tracing::instrument(
    name = "yaml_quote_fake_ip_filter",
    skip_all,
    level = "debug",
    fields(bytes = yaml.len())
)]
fn quote_fake_ip_filter_wildcards(yaml: &str) -> String {
    enum Frame {
        Mapping {
            path: Vec<String>,
            pending_key: Option<String>,
        },
        Sequence {
            path: Vec<String>,
        },
    }

    fn child_path(frames: &mut [Frame]) -> Vec<String> {
        match frames.last_mut() {
            Some(Frame::Mapping { path, pending_key }) => {
                let mut child = path.clone();
                child.push(pending_key.take().unwrap_or_default());
                child
            }
            Some(Frame::Sequence { path }) => path.clone(),
            None => Vec::new(),
        }
    }

    let mut replacements: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let mut frames: Vec<Frame> = Vec::new();
    for event in Parser::new_from_str(yaml) {
        let Ok((event, span)) = event else {
            return yaml.to_owned();
        };
        match event {
            Event::MappingStart(..) => {
                let path = child_path(&mut frames);
                frames.push(Frame::Mapping {
                    path,
                    pending_key: None,
                });
            }
            Event::SequenceStart(..) => {
                let path = child_path(&mut frames);
                frames.push(Frame::Sequence { path });
            }
            Event::MappingEnd | Event::SequenceEnd => {
                frames.pop();
            }
            Event::Scalar(value, style, _, tag) => {
                let path = match frames.last_mut() {
                    Some(Frame::Mapping { path, pending_key }) => {
                        if pending_key.is_none() {
                            *pending_key = Some(value.as_ref().to_owned());
                            continue;
                        }
                        let mut child = path.clone();
                        child.push(pending_key.take().unwrap_or_default());
                        child
                    }
                    Some(Frame::Sequence { path }) => path.clone(),
                    None => Vec::new(),
                };
                if !matches!(style, ScalarStyle::Plain)
                    || tag.is_some()
                    || !contains_wildcard(value.as_ref())
                    || path.len() != 2
                    || path[0] != "dns"
                    || path[1] != "fake-ip-filter"
                {
                    continue;
                }
                let Some(range) = span.byte_range() else {
                    continue;
                };
                let Some(raw) = yaml.get(range.clone()) else {
                    continue;
                };
                if raw.contains('\n') {
                    continue;
                }
                let mut quoted = String::with_capacity(raw.len() + 2);
                quoted.push('\'');
                for ch in raw.chars() {
                    if ch == '\'' {
                        quoted.push('\'');
                    }
                    quoted.push(ch);
                }
                quoted.push('\'');
                replacements.push((range, quoted));
            }
            Event::Alias(_) => {
                if let Some(Frame::Mapping { pending_key, .. }) = frames.last_mut() {
                    pending_key.take();
                }
            }
            _ => {}
        }
    }

    if replacements.is_empty() {
        return yaml.to_owned();
    }
    let mut result = String::with_capacity(yaml.len() + replacements.len() * 2);
    let mut copied = 0;
    for (range, replacement) in replacements {
        if range.start < copied || range.end > yaml.len() {
            return yaml.to_owned();
        }
        result.push_str(&yaml[copied..range.start]);
        result.push_str(&replacement);
        copied = range.end;
    }
    result.push_str(&yaml[copied..]);
    result
}

fn contains_wildcard(value: &str) -> bool {
    value.contains('*') || value.starts_with('+') || value.starts_with('.')
}

#[cfg(test)]
#[allow(
    clippy::expect_used,
    clippy::needless_raw_string_hashes,
    reason = "tests assert by panicking and keep YAML fixtures readable"
)]
mod tests {
    use super::{
        may_contain_date_like_scalar, to_mihomo_config_string, to_mihomo_config_string_from_yaml,
        to_runtime_config_string,
    };

    #[test]
    fn rewriting_a_runtime_document_matches_the_value_path() {
        for input in [
            "dns: {enable: true, enhanced-mode: fake-ip}\n",
            "dns:\n  fake-ip-filter:\n    - '*.lan'\n    - '+.market.xiaomi.com'\n",
        ] {
            let value: clash_verge_yaml::Value = clash_verge_yaml::from_str(input).expect("input yaml should parse");
            let runtime = to_runtime_config_string(&value).expect("runtime yaml should serialize");

            assert_eq!(
                to_mihomo_config_string_from_yaml(&runtime),
                to_mihomo_config_string(&value).expect("mihomo yaml should serialize")
            );
        }
    }

    #[test]
    fn detects_only_prefixed_date_like_scalars() {
        assert!(!may_contain_date_like_scalar("password: baseline\n"));
        assert!(!may_contain_date_like_scalar("202-09-14\n"));
        assert!(may_contain_date_like_scalar("password: 2026-09-14\n"));
        assert!(may_contain_date_like_scalar("2026-09-14: value\n"));
    }

    #[test]
    fn plain_documents_are_returned_unchanged() {
        let input = "proxies:\n  - name: p1\n    password: baseline\n";
        let value: clash_verge_yaml::Value = clash_verge_yaml::from_str(input).expect("input yaml should parse");
        let serialized = clash_verge_yaml::to_string(&value).expect("yaml should serialize");

        assert_eq!(
            to_runtime_config_string(&value).expect("runtime yaml should serialize"),
            serialized
        );
        assert_eq!(
            to_mihomo_config_string(&value).expect("mihomo yaml should serialize"),
            serialized
        );
    }

    fn roundtrip(input: &str) {
        let value: clash_verge_yaml::Value = clash_verge_yaml::from_str(input).expect("input yaml should parse");
        let output = to_mihomo_config_string(&value).expect("yaml should serialize");
        let reparsed: clash_verge_yaml::Value =
            clash_verge_yaml::from_str(&output).expect("serialized yaml should parse");

        assert_eq!(reparsed, value);
    }

    #[test]
    fn quotes_fake_ip_filter_wildcards_without_changing_values() {
        let input = r#"
dns:
  fake-ip-filter:
    - "*.lan"
    - "+.market.xiaomi.com"
    - ".example.com"
    - "time.*.com"
    - "plain.example.com"
"#;

        roundtrip(input);

        let value: clash_verge_yaml::Value = clash_verge_yaml::from_str(input).expect("input yaml should parse");
        let output = to_mihomo_config_string(&value).expect("yaml should serialize");

        assert!(
            output.contains("- '*.lan'") || output.contains("- \"*.lan\""),
            "{output}"
        );
        assert!(output.contains("- '+.market.xiaomi.com'"));
        assert!(output.contains("- '.example.com'"));
        assert!(output.contains("- 'time.*.com'"));
        assert!(output.contains("- plain.example.com"));
    }

    #[test]
    fn quotes_only_top_level_dns_fake_ip_filter_wildcards() {
        let input = "dns:\n  fake-ip-filter:\n    - +.market.xiaomi.com\n    - .example.com\nscript: |\n  dns:\n    fake-ip-filter:\n      - +.inside.com\n      - .inside.com\n";
        let output = to_mihomo_config_string_from_yaml(input);

        assert_eq!(
            output,
            "dns:\n  fake-ip-filter:\n    - '+.market.xiaomi.com'\n    - '.example.com'\nscript: |\n  dns:\n    fake-ip-filter:\n      - +.inside.com\n      - .inside.com\n"
        );
    }

    #[test]
    fn nested_multiline_strings_roundtrip() {
        roundtrip(
            r"
items:
  - name: demo
    desc: |
      line1
      line2
",
        );
    }

    #[test]
    fn quotes_date_like_strings_without_changing_other_yaml_values() {
        let input = r#"
name: 香港🚀
proxies:
  - password: '2026-9-14'
  - password: '2026-09-14'
  - password: '2026-09-14T12:34:56Z'
  - password: '2026-9-14t12:34:56.123+08:00'
  - password: '2026-09-14 12:34:56'
'2026-09-14': 7897
enabled: true
script: |
  password: 2026-9-14
  fake-ip-filter:
  - *.lan
explicit: !custom 2026-9-14
"#;
        let value: clash_verge_yaml::Value = clash_verge_yaml::from_str(input).expect("input should parse");
        let output = to_runtime_config_string(&value).expect("runtime yaml should serialize");

        for date in [
            "2026-9-14",
            "2026-09-14",
            "2026-09-14T12:34:56Z",
            "2026-9-14t12:34:56.123+08:00",
            "2026-09-14 12:34:56",
        ] {
            assert!(output.contains(&format!("\"{date}\"")), "{output}");
        }
        assert!(output.contains("\"2026-09-14\": 7897"));
        assert!(output.contains("script: |\n  password: 2026-9-14\n  fake-ip-filter:\n  - *.lan\n"));
        assert!(
            output.contains("explicit: !custom \"2026-9-14\"") || output.contains("explicit: !custom 2026-9-14"),
            "{output}"
        );

        let reparsed: clash_verge_yaml::Value = clash_verge_yaml::from_str(&output).expect("output should parse");
        assert_eq!(reparsed, value);
        assert_eq!(
            to_runtime_config_string(&reparsed).expect("yaml should serialize"),
            output
        );
    }
}
