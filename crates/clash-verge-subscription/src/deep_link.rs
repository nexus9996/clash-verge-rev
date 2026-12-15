use percent_encoding::percent_decode_str;
use std::borrow::Cow;
use url::Url;

pub struct SubscriptionLink<'a> {
    pub url: Cow<'a, str>,
    pub name: Option<Cow<'a, str>>,
}

pub fn decode_subscription_link(link: &Url) -> Option<SubscriptionLink<'_>> {
    if !matches!(link.scheme(), "clash" | "clash-verge") {
        return None;
    }

    // The embedded URL can contain unescaped query separators of its own, so find the
    // outer `url` parameter by boundary instead of matching `url=` inside another value.
    let raw_url = raw_param_value(link.query()?, "url")?.trim();
    let name = link.query_pairs().find(|(key, _)| key == "name").map(|(_, name)| name);
    Some(SubscriptionLink {
        url: decode_subscription_url(raw_url),
        name,
    })
}

fn raw_param_value<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    let needle = format!("{name}=");
    let mut offset = 0;
    while let Some(relative) = query[offset..].find(&needle) {
        let start = offset + relative;
        if start == 0 || query.as_bytes()[start - 1] == b'&' {
            return Some(&query[start + needle.len()..]);
        }
        offset = start + needle.len();
    }
    None
}

fn decode_subscription_url(raw_url: &str) -> Cow<'_, str> {
    let mut candidate = Cow::Borrowed(raw_url);
    if Url::parse(raw_url).is_ok() {
        return candidate;
    }

    for _ in 0..2 {
        let decoded = percent_decode_str(&candidate).decode_utf8_lossy();
        if decoded == candidate {
            break;
        }
        candidate = Cow::Owned(decoded.into_owned());
        if Url::parse(&candidate).is_ok() {
            break;
        }
    }
    candidate
}

#[cfg(test)]
#[allow(clippy::expect_used, reason = "tests assert by panicking")]
mod tests {
    use super::*;

    #[test]
    fn preserves_nested_query_separators_and_decodes_wrapped_links() -> Result<(), url::ParseError> {
        let plain = Url::parse("clash://install-config?name=Work%20VPN&url=https://example.invalid/sub?a=1&b=2")?;
        let link = decode_subscription_link(&plain).expect("plain subscription link");
        assert_eq!(link.name.as_deref(), Some("Work VPN"));
        assert!(matches!(link.url, Cow::Borrowed("https://example.invalid/sub?a=1&b=2")));

        let encoded = Url::parse("clash-verge://install-config?url=https%253A%252F%252Fexample.invalid%252Fsub")?;
        let link = decode_subscription_link(&encoded).expect("double-encoded subscription link");
        assert_eq!(link.url, "https://example.invalid/sub");
        Ok(())
    }

    #[test]
    fn anchors_url_parameter_boundary() -> Result<(), url::ParseError> {
        let link = Url::parse("clash://install-config?name=url=evil&url=https://example.invalid/sub?a=1&b=2")?;
        let decoded = decode_subscription_link(&link).expect("subscription link");
        assert_eq!(decoded.url, "https://example.invalid/sub?a=1&b=2");
        assert_eq!(decoded.name.as_deref(), Some("url=evil"));

        let link = Url::parse("clash://install-config?xurl=https://wrong.invalid&url=https://right.invalid")?;
        let decoded = decode_subscription_link(&link).expect("subscription link");
        assert_eq!(decoded.url, "https://right.invalid");
        Ok(())
    }
}
