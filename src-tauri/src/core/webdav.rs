//! Minimal WebDAV client for backup storage.
//!
//! Only the operations the backup flow needs are implemented: `PROPFIND` (depth 1),
//! `GET`, `PUT`, `MKCOL`, and `DELETE`. Responses are parsed with `quick-xml` so the
//! dependency tree stays free of a second XML stack.

use std::fmt;

use quick_xml::{
    Reader,
    escape::{resolve_predefined_entity, unescape},
    events::Event,
};
use reqwest::{Client as HttpClient, Method, Response};

const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<d:propfind xmlns:d="DAV:">
  <d:prop>
    <d:getcontentlength/>
    <d:getlastmodified/>
    <d:resourcetype/>
  </d:prop>
</d:propfind>"#;

#[derive(Clone)]
pub enum Auth {
    Basic(String, String),
}

#[derive(Debug)]
pub enum Error {
    Http(reqwest::Error),
    Status { status: u16, body: String },
    Decode(String),
}

impl Error {
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Status { status, .. } => Some(*status),
            Self::Http(err) => err.status().map(|status| status.as_u16()),
            Self::Decode(_) => None,
        }
    }

    pub fn message(&self) -> Option<&str> {
        match self {
            Self::Status { body, .. } => Some(body),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(err) => write!(f, "WebDAV request failed: {err}"),
            Self::Status { status, body } if body.is_empty() => {
                write!(f, "WebDAV server returned status {status}")
            }
            Self::Status { status, body } => write!(f, "WebDAV server returned status {status}: {body}"),
            Self::Decode(message) => write!(f, "WebDAV response decode failed: {message}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Http(err) => Some(err),
            _ => None,
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(err: reqwest::Error) -> Self {
        Self::Http(err)
    }
}

pub struct ClientBuilder {
    http: Option<HttpClient>,
    host: String,
    auth: Option<Auth>,
}

impl ClientBuilder {
    pub const fn new() -> Self {
        Self {
            http: None,
            host: String::new(),
            auth: None,
        }
    }

    pub fn set_agent(mut self, http: HttpClient) -> Self {
        self.http = Some(http);
        self
    }

    pub fn set_host(mut self, host: impl Into<String>) -> Self {
        self.host = host.into();
        self
    }

    pub fn set_auth(mut self, auth: Auth) -> Self {
        self.auth = Some(auth);
        self
    }

    pub fn build(self) -> Result<Client, Error> {
        let host = self.host.trim_end_matches('/');
        if host.is_empty() {
            return Err(Error::Decode("WebDAV host is empty".into()));
        }
        Ok(Client {
            http: self.http.unwrap_or_default(),
            host: host.to_owned(),
            auth: self.auth,
        })
    }
}

impl Default for ClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone)]
pub struct Client {
    http: HttpClient,
    host: String,
    auth: Option<Auth>,
}

impl Client {
    pub async fn list_raw(&self, path: &str) -> Result<Response, Error> {
        let response = self
            .request(Method::from_bytes(b"PROPFIND").map_err(decode)?, path)
            .header("Depth", "1")
            .header(reqwest::header::CONTENT_TYPE, "application/xml; charset=utf-8")
            .body(PROPFIND_BODY)
            .send()
            .await?;
        ensure_success(response).await
    }

    pub async fn get(&self, path: &str) -> Result<Response, Error> {
        ensure_success(self.request(Method::GET, path).send().await?).await
    }

    pub async fn put(&self, path: &str, body: bytes::Bytes) -> Result<(), Error> {
        ensure_success(self.request(Method::PUT, path).body(body).send().await?)
            .await
            .map(|_| ())
    }

    pub async fn mkcol(&self, path: &str) -> Result<(), Error> {
        let method = Method::from_bytes(b"MKCOL").map_err(decode)?;
        ensure_success(self.request(method, path).send().await?)
            .await
            .map(|_| ())
    }

    pub async fn delete(&self, path: &str) -> Result<(), Error> {
        ensure_success(self.request(Method::DELETE, path).send().await?)
            .await
            .map(|_| ())
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let url = format!("{}/{}", self.host, path.trim_start_matches('/'));
        let request = self.http.request(method, url);
        match &self.auth {
            Some(Auth::Basic(username, password)) => request.basic_auth(username, Some(password)),
            None => request,
        }
    }
}

async fn ensure_success(response: Response) -> Result<Response, Error> {
    if response.status().is_success() {
        return Ok(response);
    }
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    Err(Error::Status { status, body })
}

fn decode(err: impl ToString) -> Error {
    Error::Decode(err.to_string())
}

pub struct ListFile {
    pub href: String,
    pub last_modified: jiff::Timestamp,
}

pub fn parse_webdav_list(xml: &str) -> Result<Vec<ListFile>, Error> {
    // Some WebDAV servers emit RFC 2822's numeric UTC offset instead of HTTP-date's `GMT`.
    let normalized = xml.replace(" +0000</", " GMT</");
    let mut reader = Reader::from_str(&normalized);

    let mut files = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut in_response = false;
    let mut is_collection = false;
    let mut href = String::new();
    let mut last_modified = String::new();

    loop {
        match reader.read_event().map_err(decode)? {
            Event::Start(event) => {
                let name = event.local_name().as_ref().to_ascii_lowercase();
                if name == "response" {
                    in_response = true;
                    is_collection = false;
                    href.clear();
                    last_modified.clear();
                } else if in_response && name == "collection" {
                    is_collection = true;
                }
                stack.push(name);
            }
            Event::Empty(event) => {
                let name = event.local_name();
                if in_response && name.as_ref().eq_ignore_ascii_case("collection") {
                    is_collection = true;
                }
            }
            Event::End(event) => {
                stack.pop();
                if event.local_name().as_ref().eq_ignore_ascii_case("response") {
                    if in_response && !is_collection && !href.trim().is_empty() {
                        files.push(ListFile {
                            href: href.trim().to_owned(),
                            last_modified: parse_http_date(last_modified.trim()),
                        });
                    }
                    in_response = false;
                }
            }
            Event::Text(text) => {
                if in_response {
                    let raw = text.into_inner();
                    let decoded = unescape(raw.as_ref()).map_err(decode)?;
                    match stack.last() {
                        Some(name) if name.as_str() == "href" => href.push_str(&decoded),
                        Some(name) if name.as_str() == "getlastmodified" => {
                            last_modified.push_str(&decoded);
                        }
                        _ => {}
                    }
                }
            }
            Event::GeneralRef(reference) => {
                if in_response {
                    let resolved = match reference.resolve_char_ref().map_err(decode)? {
                        Some(ch) => ch.to_string(),
                        None => resolve_predefined_entity(reference.as_ref())
                            .map_or_else(|| format!("&{};", reference.as_ref()), str::to_owned),
                    };
                    match stack.last() {
                        Some(name) if name.as_str() == "href" => href.push_str(&resolved),
                        Some(name) if name.as_str() == "getlastmodified" => last_modified.push_str(&resolved),
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }

    Ok(files)
}

fn parse_http_date(value: &str) -> jiff::Timestamp {
    httpdate::parse_http_date(value)
        .ok()
        .and_then(|time| jiff::Timestamp::try_from(time).ok())
        .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
}

#[cfg(test)]
mod tests {
    use super::parse_webdav_list;

    const SAMPLE: &str = r#"<?xml version="1.0"?>
<d:multistatus xmlns:d="DAV:" xmlns:D="DAV:">
  <d:response>
    <d:href>/dav/clash-verge-rev-backup/</d:href>
    <d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <d:href>/dav/clash-verge-rev-backup/a.zip</d:href>
    <d:propstat><d:prop><d:getcontentlength>12</d:getcontentlength>
      <d:getlastmodified>Wed, 21 Oct 2015 07:28:00 GMT</d:getlastmodified>
      <d:resourcetype/></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
  <d:response>
    <D:href>/dav/clash-verge-rev-backup/b &amp; c.zip</D:href>
    <d:propstat><d:prop>
      <d:getlastmodified>Mon, 02 Jan 2006 15:04:05 +0000</d:getlastmodified>
      <d:resourcetype/></d:prop>
      <d:status>HTTP/1.1 200 OK</d:status></d:propstat>
  </d:response>
</d:multistatus>"#;

    #[test]
    fn parses_files_and_skips_collections() -> anyhow::Result<()> {
        let files = parse_webdav_list(SAMPLE)?;
        assert_eq!(files.len(), 2, "the directory entry itself must be skipped");
        assert_eq!(files[0].href, "/dav/clash-verge-rev-backup/a.zip");
        assert_eq!(files[0].last_modified.to_string(), "2015-10-21T07:28:00Z");
        assert_eq!(files[1].href, "/dav/clash-verge-rev-backup/b & c.zip");
        assert_eq!(files[1].last_modified.to_string(), "2006-01-02T15:04:05Z");
        Ok(())
    }

    #[test]
    fn missing_last_modified_falls_back_to_epoch() -> anyhow::Result<()> {
        let files = parse_webdav_list(
            r#"<d:multistatus xmlns:d="DAV:"><d:response><d:href>/a.zip</d:href></d:response></d:multistatus>"#,
        )?;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].last_modified, jiff::Timestamp::UNIX_EPOCH);
        Ok(())
    }
}
