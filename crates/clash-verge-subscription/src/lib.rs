mod deep_link;
mod error;

pub use deep_link::{SubscriptionLink, decode_subscription_link};
pub use error::SubscriptionError;

use clash_verge_yaml::Mapping;
use http::HeaderMap;
use percent_encoding::percent_decode_str;
use url::Url;

pub struct SubscriptionDocument<'a> {
    pub body: &'a str,
    pub filename: Option<String>,
    pub usage: Option<SubscriptionUsage>,
    pub update_interval_minutes: Option<u64>,
    pub home: Option<String>,
}

pub struct SubscriptionUsage {
    pub upload: u64,
    pub download: u64,
    pub total: u64,
    pub expire: u64,
}

pub fn decode_subscription<'a>(
    url: &Url,
    headers: &HeaderMap,
    body: &'a str,
) -> Result<SubscriptionDocument<'a>, SubscriptionError> {
    let body = body.trim_start_matches('\u{feff}');
    let yaml = clash_verge_yaml::from_str::<Mapping>(body).map_err(SubscriptionError::InvalidYaml)?;

    if !yaml.contains_key("proxies") && !yaml.contains_key("proxy-providers") {
        return Err(SubscriptionError::MissingProviders);
    }

    let usage = headers.iter().find_map(|(name, value)| {
        let prefix = name.as_str().strip_suffix("subscription-userinfo")?;
        if !prefix.is_empty() && !prefix.ends_with('-') {
            return None;
        }

        let value = value.to_str().ok()?;
        Some(SubscriptionUsage {
            upload: find_field(value, "upload", parse_usage_value).unwrap_or(0),
            download: find_field(value, "download", parse_usage_value).unwrap_or(0),
            total: find_field(value, "total", |field| field.parse().ok()).unwrap_or(0),
            expire: find_field(value, "expire", |field| field.parse().ok()).unwrap_or(0),
        })
    });
    let update_interval_minutes = headers.get("profile-update-interval").and_then(|value| {
        let hours = value.to_str().ok()?.parse::<u64>().ok()?;
        hours.checked_mul(60)
    });
    let home = headers
        .get("profile-web-page-url")
        .and_then(|value| value.to_str().ok())
        .and_then(normalize_profile_home_url);

    Ok(SubscriptionDocument {
        body,
        filename: subscription_filename(url, headers),
        usage,
        update_interval_minutes,
        home,
    })
}

fn subscription_filename(url: &Url, headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers.get("content-disposition").and_then(|value| value.to_str().ok()) {
        let params = parse_disposition_params(value);
        if let Some(encoded) = params
            .iter()
            .find(|(name, _)| name == "filename*")
            .map(|(_, value)| value)
            && let Some(filename) = decode_extended_filename(encoded)
            && !filename.trim().is_empty()
        {
            return Some(filename);
        }
        if let Some(filename) = params
            .iter()
            .find(|(name, _)| name == "filename")
            .map(|(_, value)| value.trim().to_owned())
            && !filename.trim().is_empty()
        {
            return Some(filename);
        }
    }

    let url = url.as_str();
    let path = url.split_once('?').map_or(url, |(path, _)| path);
    let filename = path.rsplit_once('/').map_or(path, |(_, filename)| filename);
    let filename = percent_decode_str(filename).decode_utf8_lossy();
    if filename.trim().is_empty() {
        return None;
    }
    Some(filename.into_owned())
}

fn parse_disposition_params(header: &str) -> Vec<(String, String)> {
    let mut params = Vec::new();
    let mut chars = header.chars().peekable();
    // Skip the disposition type up to the first unquoted parameter separator.
    for ch in chars.by_ref() {
        if ch == ';' {
            break;
        }
    }

    loop {
        while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
            chars.next();
        }
        if chars.peek().is_none() {
            break;
        }

        let mut name = String::new();
        let mut has_value = false;
        while let Some(&ch) = chars.peek() {
            if ch == '=' {
                chars.next();
                has_value = true;
                break;
            }
            if ch == ';' {
                chars.next();
                break;
            }
            name.push(ch);
            chars.next();
        }
        if !has_value {
            continue;
        }
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }

        while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
            chars.next();
        }
        let mut value = String::new();
        if chars.peek() == Some(&'"') {
            chars.next();
            while let Some(ch) = chars.next() {
                match ch {
                    '"' => break,
                    '\\' => value.extend(chars.next()),
                    _ => value.push(ch),
                }
            }
        } else {
            while let Some(&ch) = chars.peek() {
                if ch == ';' {
                    break;
                }
                value.push(ch);
                chars.next();
            }
            value = value.trim().to_owned();
        }
        params.push((name, value));
        if chars.peek() == Some(&';') {
            chars.next();
        }
    }
    params
}

fn decode_extended_filename(encoded: &str) -> Option<String> {
    let (_, rest) = encoded.split_once('\'')?;
    let (_, value) = rest.split_once('\'')?;
    percent_decode_str(value)
        .decode_utf8()
        .ok()
        .map(|value| value.into_owned())
}

pub fn normalize_profile_home_url(raw: &str) -> Option<String> {
    let url = Url::parse(raw.trim()).ok()?;

    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }

    url.host_str()?;
    Some(url.as_str().into())
}

fn find_field<'a, T>(target: &'a str, key: &str, mut parse: impl FnMut(&'a str) -> Option<T>) -> Option<T> {
    target.split(';').map(str::trim).find_map(|s| {
        let (name, value) = s.split_once('=')?;
        if name != key {
            return None;
        }

        parse(value)
    })
}

fn parse_usage_value(field: &str) -> Option<u64> {
    field.parse::<u64>().ok().or_else(|| {
        field
            .parse::<f64>()
            .ok()
            .filter(|value| value.is_finite() && *value >= 0.0 && *value < u64::MAX as f64)
            .map(|value| value as u64)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    #[test]
    fn decodes_metadata_and_preserves_provider_only_yaml() -> Result<(), Box<dyn std::error::Error>> {
        let url = Url::parse("https://example.com/fallback.yaml")?;
        let mut headers = HeaderMap::new();
        headers.insert(
            "content-disposition",
            HeaderValue::from_static("attachment; filename*=UTF-8''My%20Profile.yaml; filename=fallback.yaml"),
        );
        headers.insert(
            "x-amz-meta-subscription-userinfo",
            HeaderValue::from_static("upload=1; download=2; total=3; expire=4"),
        );
        headers.insert("profile-update-interval", HeaderValue::from_static("2"));
        headers.insert(
            "profile-web-page-url",
            HeaderValue::from_static(" https://example.com "),
        );
        let yaml = "# keep this comment\nproxy-providers: {}\n";
        let body = format!("\u{feff}{yaml}");

        let document = decode_subscription(&url, &headers, &body)?;
        assert_eq!(document.body, yaml);
        assert_eq!(document.filename.as_deref(), Some("My Profile.yaml"));
        assert_eq!(document.update_interval_minutes, Some(120));
        assert_eq!(document.home.as_deref(), Some("https://example.com/"));
        let usage = document.usage.ok_or("missing subscription usage")?;
        assert_eq!((usage.upload, usage.download, usage.total, usage.expire), (1, 2, 3, 4));
        Ok(())
    }

    // Fractional upload/download values used to parse as 0 (#8850).
    #[test]
    fn parses_fractional_usage_values() -> Result<(), Box<dyn std::error::Error>> {
        let url = Url::parse("https://example.com/sub.yaml")?;
        let mut headers = HeaderMap::new();
        headers.insert(
            "subscription-userinfo",
            HeaderValue::from_static(
                "upload=21679083060.1; download=5684389285.4; total=85899345920; expire=1800801383",
            ),
        );

        let document = decode_subscription(&url, &headers, "proxies: []")?;
        let usage = document.usage.ok_or("missing subscription usage")?;
        assert_eq!(
            (usage.upload, usage.download, usage.total, usage.expire),
            (21679083060, 5684389285, 85899345920, 1800801383)
        );
        Ok(())
    }

    #[test]
    fn falls_back_when_suggested_filename_is_invalid_or_empty() -> Result<(), Box<dyn std::error::Error>> {
        let url = Url::parse("https://example.com/url.yaml?token=value")?;
        let root_url = Url::parse("https://example.com/")?;
        for (disposition, url, expected) in [
            (
                "attachment; filename*=UTF-8''%FF; filename=valid.yaml",
                &url,
                Some("valid.yaml"),
            ),
            (
                "attachment; filename*=UTF-8''; filename=valid.yaml",
                &url,
                Some("valid.yaml"),
            ),
            ("attachment; filename*=UTF-8''%FF", &url, Some("url.yaml")),
            ("attachment; filename=", &root_url, None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("content-disposition", HeaderValue::from_static(disposition));
            let document = decode_subscription(url, &headers, "proxies: []")?;
            assert_eq!(document.filename.as_deref(), expected);
        }
        Ok(())
    }

    #[test]
    fn parses_quoted_and_extended_disposition_filenames() -> Result<(), Box<dyn std::error::Error>> {
        let url = Url::parse("https://example.com/url.yaml")?;
        for (disposition, expected) in [
            (
                r#"attachment; filename="My \"quoted\" profile.yaml""#,
                Some("My \"quoted\" profile.yaml"),
            ),
            (r#"attachment; filename="a;b.yaml""#, Some("a;b.yaml")),
            (
                r"attachment; filename=fallback.yaml; filename*=UTF-8''My%20Profile.yaml",
                Some("My Profile.yaml"),
            ),
            (r#"attachment; filename="a\\b.yaml""#, Some("a\\b.yaml")),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("content-disposition", HeaderValue::from_str(disposition)?);
            let document = decode_subscription(&url, &headers, "proxies: []")?;
            assert_eq!(document.filename.as_deref(), expected, "{disposition}");
        }
        Ok(())
    }

    #[test]
    fn ignores_non_ascii_usage_headers() -> Result<(), Box<dyn std::error::Error>> {
        let url = Url::parse("https://example.com/url.yaml")?;
        let mut headers = HeaderMap::new();
        headers.insert(
            "subscription-userinfo",
            HeaderValue::from_bytes(b"upload=1; download=2; total=3; expire=4; note=\xff")?,
        );
        let document = decode_subscription(&url, &headers, "proxies: []")?;
        assert!(document.usage.is_none());
        Ok(())
    }

    #[test]
    fn ignores_overflowing_server_interval() -> Result<(), Box<dyn std::error::Error>> {
        let url = Url::parse("https://example.com/My%20Profile.yaml?token=value")?;
        let mut headers = HeaderMap::new();
        headers.insert("profile-update-interval", HeaderValue::from_str(&u64::MAX.to_string())?);

        let document = decode_subscription(&url, &headers, "proxies: []")?;
        assert_eq!(document.update_interval_minutes, None);
        assert_eq!(document.filename.as_deref(), Some("My Profile.yaml"));
        Ok(())
    }
}
