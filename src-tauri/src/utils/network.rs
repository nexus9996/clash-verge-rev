use crate::config::{Config, MixedPort};
use anyhow::{Context as _, Result};
use base64::{Engine as _, engine::general_purpose};
use encoding_rs::{Encoding, UTF_8};
use reqwest::{
    Client, Proxy, StatusCode,
    header::{CONTENT_TYPE, HeaderMap, HeaderValue, USER_AGENT},
};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use sysproxy::Sysproxy;
use tauri::Url;
use tristr::alias::String;

const MAX_TEXT_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

/// Building a client loads the platform trust store, so identical requests
/// (subscription updates, core downloads) share one client and its connection pool.
const MAX_CACHED_CLIENTS: usize = 16;

fn append_limited_chunk(body: &mut Vec<u8>, chunk: &[u8], max_bytes: usize) -> Result<()> {
    if body.len().saturating_add(chunk.len()) > max_bytes {
        anyhow::bail!("response exceeded the {max_bytes} byte limit");
    }
    body.extend_from_slice(chunk);
    Ok(())
}

fn decode_text_response(body: &[u8], headers: &HeaderMap) -> String {
    let encoding = headers
        .get(CONTENT_TYPE)
        .and_then(|content_type| content_type.to_str().ok())
        .and_then(|content_type| {
            content_type.split(';').skip(1).find_map(|parameter| {
                let (name, value) = parameter.split_once('=')?;
                name.trim()
                    .eq_ignore_ascii_case("charset")
                    .then(|| value.trim().trim_matches(['"', '\'']))
            })
        })
        .and_then(|label| Encoding::for_label(label.as_bytes()))
        .unwrap_or(UTF_8);

    encoding.decode(body).0.into_owned().into()
}

#[derive(Debug)]
pub struct HttpResponse {
    status: StatusCode,
    headers: HeaderMap,
    body: String,
}

impl HttpResponse {
    const fn new(status: StatusCode, headers: HeaderMap, body: String) -> Self {
        Self { status, headers, body }
    }

    pub const fn status(&self) -> StatusCode {
        self.status
    }

    pub const fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    pub fn text(&self) -> &str {
        &self.body
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ProxyType {
    None,
    Localhost,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum TlsRootMode {
    PlatformVerifier,
    StaticWebpkiRoots,
}

/// ALPN stays unset: raw TLS connectors offer none, while reqwest needs the h2 offer.
/// The provider is passed explicitly: both rustls providers are compiled in, so the process default may vary.
pub(crate) fn build_webpki_rooted_tls_config() -> Result<rustls::ClientConfig> {
    let root_store = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(root_store)
        .with_no_client_auth();

    Ok(config)
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ClientKey {
    proxy_url: Option<std::string::String>,
    user_agent: std::string::String,
    accept_invalid_certs: bool,
    timeout_secs: Option<u64>,
    tls_root_mode: TlsRootMode,
}

static CLIENT_CACHE: OnceLock<Mutex<HashMap<ClientKey, Client>>> = OnceLock::new();

/// Host the app uses to reach its own Core's mixed inbound.
///
/// `bind-address` only takes effect when `allow-lan` is on; the Core otherwise
/// listens on loopback. Wildcard binds stay reachable through loopback.
fn local_proxy_host(allow_lan: bool, bind_address: Option<&str>) -> &str {
    const LOOPBACK: &str = "127.0.0.1";

    if !allow_lan {
        return LOOPBACK;
    }

    match bind_address {
        Some(address) if !matches!(address, "*" | "0.0.0.0" | "::") => address,
        _ => LOOPBACK,
    }
}

/// Builds the proxy URL for `ProxyType::Localhost`.
///
/// The mixed inbound can require basic auth (`authentication`), so the first
/// usable credential is embedded; `url` percent-encodes both parts.
fn local_proxy_url(
    port: u16,
    allow_lan: bool,
    bind_address: Option<&str>,
    authentication: &[std::string::String],
) -> Result<std::string::String> {
    let host = local_proxy_host(allow_lan, bind_address);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    let authority = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };

    let mut url = Url::parse(&format!("http://{authority}:{port}"))?;
    if let Some((user, password)) = authentication.iter().find_map(|entry| {
        let (user, password) = entry.split_once(':')?;
        (!user.is_empty() && !password.is_empty()).then_some((user, password))
    }) {
        url.set_username(user)
            .map_err(|()| anyhow::anyhow!("mixed inbound username is not a valid URL user"))?;
        url.set_password(Some(password))
            .map_err(|()| anyhow::anyhow!("mixed inbound password is not a valid URL password"))?;
    }

    Ok(url.to_string())
}

/// Reads the Core settings that decide how the app reaches the mixed inbound.
async fn local_proxy_options() -> (bool, Option<std::string::String>, Vec<std::string::String>) {
    let clash = Config::clash().await.latest_arc();

    let allow_lan = clash
        .0
        .get("allow-lan")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let bind_address = clash
        .0
        .get("bind-address")
        .and_then(|value| value.as_str())
        .map(str::trim)
        .filter(|address| !address.is_empty() && *address != "*")
        .map(ToOwned::to_owned);
    let authentication = clash
        .0
        .get("authentication")
        .and_then(|value| value.as_sequence())
        .map_or_else(Vec::new, |entries| {
            entries
                .iter()
                .filter_map(|entry| entry.as_str().map(ToOwned::to_owned))
                .collect()
        });

    (allow_lan, bind_address, authentication)
}

pub struct NetworkManager;

impl NetworkManager {
    pub const fn new() -> Self {
        Self
    }

    fn build_client(
        &self,
        proxy_url: Option<std::string::String>,
        user_agent: std::string::String,
        accept_invalid_certs: bool,
        timeout_secs: Option<u64>,
        tls_root_mode: TlsRootMode,
    ) -> Result<Client> {
        let mut builder = Client::builder()
            .tls_backend_rustls()
            .redirect(reqwest::redirect::Policy::limited(10))
            .tcp_keepalive(Duration::from_secs(60))
            // Keep a small idle pool: sequential fetches then reuse one TLS handshake
            // instead of paying a full handshake per request.
            .pool_max_idle_per_host(4)
            .pool_idle_timeout(Some(Duration::from_secs(90)));

        if matches!(tls_root_mode, TlsRootMode::StaticWebpkiRoots) {
            builder = builder.tls_backend_preconfigured(Self::build_static_webpki_tls_config()?);
        }

        // 设置代理
        if let Some(proxy_str) = proxy_url {
            let proxy = Proxy::all(proxy_str)?;
            builder = builder.proxy(proxy);
        } else {
            builder = builder.no_proxy();
        }

        let mut default_headers = HeaderMap::new();
        default_headers.insert(USER_AGENT, HeaderValue::from_str(user_agent.as_str())?);
        builder = builder.default_headers(default_headers);

        // SSL/TLS
        if accept_invalid_certs {
            builder = builder
                .danger_accept_invalid_certs(true)
                .danger_accept_invalid_hostnames(true);
        }

        // 超时设置
        if let Some(secs) = timeout_secs {
            builder = builder
                .timeout(Duration::from_secs(secs))
                .connect_timeout(Duration::from_secs(secs.min(30)));
        }

        Ok(builder.build()?)
    }

    fn build_static_webpki_tls_config() -> Result<rustls::ClientConfig> {
        let mut config = build_webpki_rooted_tls_config()?;
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];

        Ok(config)
    }

    fn should_retry_with_static_webpki_roots(err: &anyhow::Error) -> bool {
        if err.chain().any(Self::is_legacy_tls_protocol_error) {
            return false;
        }

        err.chain().any(|e| {
            let msg = e.to_string().to_ascii_lowercase();
            [
                "certificate",
                "cert",
                "tls",
                "ssl",
                "rustls",
                "webpki",
                "revocation",
                "ocsp",
                "crl",
                "issuer",
                "unknownissuer",
            ]
            .iter()
            .any(|kw| msg.contains(kw))
        })
    }

    fn context_reqwest_error(err: reqwest::Error, context: &'static str) -> anyhow::Error {
        let legacy_tls = Self::is_legacy_tls_protocol_error(&err);
        let err = anyhow::Error::new(err).context(context);

        if legacy_tls {
            err.context("Subscription server uses legacy TLS; only TLS 1.2/1.3 is supported. TLS 1.0/1.1 is insecure")
        } else {
            err
        }
    }

    fn is_legacy_tls_protocol_error(err: &(dyn std::error::Error + 'static)) -> bool {
        let detail = format!("{err:#?}").to_ascii_lowercase();
        detail.contains("protocolversion") || detail.contains("protocol version")
    }

    /// `allow_fallback` stays false when the caller already disabled certificate verification.
    async fn request_with_static_webpki_fallback<T, F, Fut>(allow_fallback: bool, mut request: F) -> Result<T>
    where
        F: FnMut(TlsRootMode) -> Fut,
        Fut: std::future::Future<Output = Result<T>>,
    {
        match request(TlsRootMode::PlatformVerifier).await {
            Ok(value) => Ok(value),
            Err(err) if allow_fallback && Self::should_retry_with_static_webpki_roots(&err) => {
                request(TlsRootMode::StaticWebpkiRoots).await.map_err(|fallback_err| {
                    fallback_err.context("static webpki roots fallback failed after platform TLS verifier failed")
                })
            }
            Err(err) => Err(err),
        }
    }

    async fn get_with_tls_mode(
        &self,
        url: &str,
        proxy_type: ProxyType,
        timeout_secs: Option<u64>,
        user_agent: Option<String>,
        accept_invalid_certs: bool,
        tls_root_mode: TlsRootMode,
    ) -> Result<HttpResponse> {
        let mut parsed = Url::parse(url)?;
        let mut extra_headers = HeaderMap::new();

        if !parsed.username().is_empty() {
            let username = percent_encoding::percent_decode_str(parsed.username())
                .decode_utf8_lossy()
                .into_owned();
            let password = percent_encoding::percent_decode_str(parsed.password().unwrap_or_default())
                .decode_utf8_lossy()
                .into_owned();
            let auth_str = format!("{}:{}", username, password);
            let encoded = general_purpose::STANDARD.encode(auth_str);
            extra_headers.insert("Authorization", HeaderValue::from_str(&format!("Basic {}", encoded))?);
        }

        parsed.set_username("").ok();
        parsed.set_password(None).ok();

        // 创建请求
        let client = self
            .create_request_with_tls_mode(
                proxy_type,
                timeout_secs,
                user_agent,
                accept_invalid_certs,
                tls_root_mode,
            )
            .await?;

        let mut request_builder = client.get(parsed);

        for (key, value) in extra_headers.iter() {
            request_builder = request_builder.header(key, value);
        }

        let response = match request_builder.send().await {
            Ok(resp) => resp,
            Err(e) => {
                return Err(Self::context_reqwest_error(e, "Request failed"));
            }
        };

        let response: tauri::http::Response<reqwest::Body> = response.into();
        let mut response = reqwest::Response::from(
            response.map(|body| reqwest::Body::wrap(http_body_util::Limited::new(body, 4 * 1024 * 1024))),
        );

        let status = response.status();
        let headers = response.headers().to_owned();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| Self::context_reqwest_error(e, "Failed to read response body"))?
        {
            append_limited_chunk(&mut bytes, &chunk, MAX_TEXT_RESPONSE_BYTES)?;
        }
        let body = decode_text_response(&bytes, &headers);

        Ok(HttpResponse::new(status, headers, body))
    }

    async fn create_request_with_tls_mode(
        &self,
        proxy_type: ProxyType,
        timeout_secs: Option<u64>,
        user_agent: Option<String>,
        accept_invalid_certs: bool,
        tls_root_mode: TlsRootMode,
    ) -> Result<Client> {
        let proxy_url: Option<std::string::String> = match proxy_type {
            ProxyType::None => None,
            ProxyType::Localhost => {
                let port = MixedPort::desired().await;
                let (allow_lan, bind_address, authentication) = local_proxy_options().await;
                Some(local_proxy_url(
                    port,
                    allow_lan,
                    bind_address.as_deref(),
                    &authentication,
                )?)
            }
            ProxyType::System => {
                // Reading the OS proxy spawns helper processes on Linux, so it
                // runs on a blocking worker instead of the async runtime.
                crate::process::AsyncHandler::spawn_blocking(|| match Sysproxy::get_system_proxy() {
                    Ok(Sysproxy {
                        enable: true,
                        host,
                        port,
                        ..
                    }) => Some(format!("http://{host}:{port}")),
                    _ => None,
                })
                .await
                .map_err(|join| anyhow::anyhow!("system proxy read task failed: {join}"))?
            }
        };

        // 设置 User-Agent
        let user_agent = user_agent.map_or_else(
            || format!("clash-verge/v{}", env!("CARGO_PKG_VERSION")),
            |user_agent| user_agent.to_string(),
        );

        self.client_for(proxy_url, user_agent, accept_invalid_certs, timeout_secs, tls_root_mode)
    }

    fn client_for(
        &self,
        proxy_url: Option<std::string::String>,
        user_agent: std::string::String,
        accept_invalid_certs: bool,
        timeout_secs: Option<u64>,
        tls_root_mode: TlsRootMode,
    ) -> Result<Client> {
        let key = ClientKey {
            proxy_url: proxy_url.as_ref().map(ToString::to_string),
            user_agent: user_agent.clone(),
            accept_invalid_certs,
            timeout_secs,
            tls_root_mode,
        };
        let cache = CLIENT_CACHE.get_or_init(Default::default);

        if let Some(client) = cache.lock().ok().and_then(|cache| cache.get(&key).cloned()) {
            return Ok(client);
        }

        let client = self.build_client(proxy_url, user_agent, accept_invalid_certs, timeout_secs, tls_root_mode)?;

        if let Ok(mut cache) = cache.lock() {
            if cache.len() >= MAX_CACHED_CLIENTS {
                cache.clear();
            }
            cache.insert(key, client.clone());
        }

        Ok(client)
    }

    pub async fn get(
        &self,
        url: &str,
        proxy_type: ProxyType,
        timeout_secs: Option<u64>,
        user_agent: Option<String>,
        accept_invalid_certs: bool,
    ) -> Result<HttpResponse> {
        Self::request_with_static_webpki_fallback(!accept_invalid_certs, |tls_root_mode| {
            let user_agent = user_agent.clone();
            async move {
                self.get_with_tls_mode(
                    url,
                    proxy_type,
                    timeout_secs,
                    user_agent,
                    accept_invalid_certs,
                    tls_root_mode,
                )
                .await
            }
        })
        .await
    }

    async fn get_bytes_with_tls_mode(
        &self,
        url: &str,
        proxy_type: ProxyType,
        stall_secs: u64,
        max_bytes: usize,
        on_chunk: &(dyn Fn(usize, Option<u64>) + Sync),
        tls_root_mode: TlsRootMode,
    ) -> Result<Vec<u8>> {
        let client = self
            .create_request_with_tls_mode(proxy_type, None, None, false, tls_root_mode)
            .await?;
        let stall = Duration::from_secs(stall_secs);
        let stalled = || format!("no data received for {stall_secs} s");

        let mut response = tokio::time::timeout(stall, client.get(url).send())
            .await
            .with_context(stalled)?
            .map_err(|e| Self::context_reqwest_error(e, "Request failed"))?;

        let status = response.status();
        if !status.is_success() {
            anyhow::bail!("request failed with status {status}");
        }

        let content_length = response.content_length();
        let mut body = Vec::new();
        while let Some(chunk) = tokio::time::timeout(stall, response.chunk())
            .await
            .with_context(stalled)?
            .map_err(|e| Self::context_reqwest_error(e, "Failed to read response body"))?
        {
            if body.len() + chunk.len() > max_bytes {
                anyhow::bail!("response exceeded the {max_bytes} byte limit");
            }
            body.extend_from_slice(&chunk);
            on_chunk(chunk.len(), content_length);
        }

        Ok(body)
    }

    /// Downloads a binary body, mirroring the TLS fallback of [`Self::get`].
    /// `on_chunk` receives each chunk's length and the announced total.
    /// Fails only after `stall_secs` without data, so a slow but steady download finishes.
    pub async fn get_bytes(
        &self,
        url: &str,
        proxy_type: ProxyType,
        stall_secs: u64,
        max_bytes: usize,
        on_chunk: &(dyn Fn(usize, Option<u64>) + Sync),
    ) -> Result<Vec<u8>> {
        Self::request_with_static_webpki_fallback(true, |tls_root_mode| async move {
            self.get_bytes_with_tls_mode(url, proxy_type, stall_secs, max_bytes, on_chunk, tls_root_mode)
                .await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::{append_limited_chunk, decode_text_response, local_proxy_url};
    use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderValue};

    #[test]
    fn text_response_limit_rejects_oversized_chunks_without_appending_them() {
        let mut body = Vec::new();
        assert!(append_limited_chunk(&mut body, b"abc", 2).is_err());
        assert!(body.is_empty());

        assert!(append_limited_chunk(&mut body, b"ab", 2).is_ok());
        assert_eq!(body, b"ab");
    }

    #[test]
    fn text_response_keeps_declared_charset_decoding() {
        let mut headers = HeaderMap::new();
        assert!(
            headers
                .insert(
                    CONTENT_TYPE,
                    HeaderValue::from_static("text/plain; charset=windows-1252")
                )
                .is_none()
        );
        assert_eq!(decode_text_response(&[0x80], &headers), "€");
    }

    #[test]
    fn local_proxy_url_defaults_to_loopback() {
        assert_eq!(
            local_proxy_url(7897, false, None, &[]).unwrap(),
            "http://127.0.0.1:7897/"
        );
    }

    #[test]
    fn local_proxy_url_uses_the_lan_bind_address_when_allowed() {
        assert_eq!(
            local_proxy_url(7897, true, Some("192.168.1.10"), &[]).unwrap(),
            "http://192.168.1.10:7897/"
        );
    }

    #[test]
    fn local_proxy_url_ignores_bind_address_without_allow_lan() {
        assert_eq!(
            local_proxy_url(7897, false, Some("192.168.1.10"), &[]).unwrap(),
            "http://127.0.0.1:7897/"
        );
    }

    #[test]
    fn local_proxy_url_keeps_wildcard_binds_reachable_through_loopback() {
        for bind in ["*", "0.0.0.0", "::"] {
            assert_eq!(
                local_proxy_url(7897, true, Some(bind), &[]).unwrap(),
                "http://127.0.0.1:7897/"
            );
        }
    }

    #[test]
    fn local_proxy_url_brackets_ipv6_binds() {
        for bind in ["fe80::1", "[fe80::1]"] {
            assert_eq!(
                local_proxy_url(7897, true, Some(bind), &[]).unwrap(),
                "http://[fe80::1]:7897/"
            );
        }
    }

    #[test]
    fn local_proxy_url_carries_mixed_inbound_credentials() {
        let url = local_proxy_url(7897, false, None, &[String::from("verge:s3cret")]).unwrap();
        assert_eq!(url, "http://verge:s3cret@127.0.0.1:7897/");
    }

    #[test]
    fn local_proxy_url_percent_encodes_credentials() {
        let url = local_proxy_url(7897, false, None, &[String::from("user:p@ss:word")]).unwrap();
        assert_eq!(url, "http://user:p%40ss%3Aword@127.0.0.1:7897/");
    }

    #[test]
    fn local_proxy_url_skips_unusable_authentication_entries() {
        let url = local_proxy_url(
            7897,
            false,
            None,
            &[
                String::from("no-colon"),
                String::from(":empty-user"),
                String::from("empty-password:"),
                String::from("user:pass"),
            ],
        )
        .unwrap();
        assert_eq!(url, "http://user:pass@127.0.0.1:7897/");
    }
}
