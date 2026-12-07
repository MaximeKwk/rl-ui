//! Accès HTTP des intégrations (galerie de thèmes, connexion Twitch), derrière un petit trait pour que les tests
//! passent un faux client (la v2 recevait un `fetch` injectable). Client réel : reqwest + rustls, sans autre TLS.

use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    /// Le corps est lu jusqu'à `limit + 1` octets au plus (au-delà, l'appelant le refuse).
    pub limit: Option<usize>,
    pub timeout: Option<Duration>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Request {
        Request { method: "GET".into(), url: url.into(), ..Request::default() }
    }

    pub fn post(url: impl Into<String>) -> Request {
        Request { method: "POST".into(), url: url.into(), ..Request::default() }
    }

    pub fn header(mut self, k: &str, v: impl Into<String>) -> Request {
        self.headers.push((k.into(), v.into()));
        self
    }

    /// Formulaire `application/x-www-form-urlencoded` (comme `URLSearchParams`).
    pub fn form(mut self, fields: &[(&str, &str)]) -> Request {
        let body = fields.iter().map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v))).collect::<Vec<_>>().join("&");
        self.headers.push(("Content-Type".into(), "application/x-www-form-urlencoded".into()));
        self.body = Some(body.into_bytes());
        self
    }
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    /// `r.json().catch(() => ({}))`
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| Value::Object(Default::default()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchError {
    /// Délai dépassé.
    Timeout,
    /// Réseau injoignable, connexion coupée, adresse introuvable…
    Network(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Timeout => f.write_str("timeout"),
            FetchError::Network(e) => f.write_str(e),
        }
    }
}

pub type FetchFuture<'a> = Pin<Box<dyn Future<Output = Result<Response, FetchError>> + Send + 'a>>;

pub trait Fetch: Send + Sync {
    fn fetch(&self, req: Request) -> FetchFuture<'_>;
}

/// `encodeURIComponent`
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Encodage d'un champ de formulaire (`URLSearchParams` : espace → `+`).
fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.*".contains(&b) {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Le vrai client : reqwest (rustls, racines webpki), redirections suivies.
#[derive(Clone)]
pub struct HttpClient {
    client: reqwest::Client,
}

impl Default for HttpClient {
    fn default() -> Self {
        HttpClient::new()
    }
}

impl HttpClient {
    pub fn new() -> HttpClient {
        let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(20)).build().unwrap_or_default();
        HttpClient { client }
    }
}

fn map_err(e: reqwest::Error) -> FetchError {
    if e.is_timeout() { FetchError::Timeout } else { FetchError::Network(e.to_string()) }
}

impl Fetch for HttpClient {
    fn fetch(&self, req: Request) -> FetchFuture<'_> {
        Box::pin(async move {
            let method = reqwest::Method::from_bytes(req.method.as_bytes()).map_err(|e| FetchError::Network(e.to_string()))?;
            let mut b = self.client.request(method, &req.url);
            for (k, v) in &req.headers {
                b = b.header(k, v);
            }
            if let Some(body) = req.body {
                b = b.body(body);
            }
            if let Some(t) = req.timeout {
                b = b.timeout(t);
            }
            let mut r = b.send().await.map_err(map_err)?;
            let status = r.status().as_u16();
            let headers = r.headers().iter().map(|(k, v)| (k.as_str().to_owned(), v.to_str().unwrap_or("").to_owned())).collect();
            let mut body = Vec::new();
            while let Some(chunk) = r.chunk().await.map_err(map_err)? {
                body.extend_from_slice(&chunk);
                if req.limit.is_some_and(|l| body.len() > l) {
                    break;
                }
            }
            Ok(Response { status, headers, body })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn encodages() {
        assert_eq!(encode_uri_component("neon night/é"), "neon%20night%2F%C3%A9");
        assert_eq!(form_encode("chat:read chat:edit"), "chat%3Aread+chat%3Aedit");
        let r = Request::post("http://x/").form(&[("a", "1 2"), ("b", "é")]);
        assert_eq!(r.body.unwrap(), b"a=1+2&b=%C3%A9");
    }

    #[tokio::test]
    async fn client_reel_sur_un_serveur_local() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            for n in [10_000, 2_000_000] {
                let (mut s, _) = l.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let _ = s.read(&mut buf).await;
                let body = "x".repeat(n);
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nX-Test: oui\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        let c = HttpClient::new();
        let r = c.fetch(Request::get(format!("http://127.0.0.1:{port}/a"))).await.unwrap();
        assert!(r.ok() && r.body.len() == 10_000 && r.header("x-test") == Some("oui"));
        let mut req = Request::get(format!("http://127.0.0.1:{port}/b"));
        req.limit = Some(100);
        let r = c.fetch(req).await.unwrap();
        assert!(r.body.len() > 100 && r.body.len() < 2_000_000, "lecture arrêtée après la limite");
        // port fermé : injoignable
        let gone = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        assert!(matches!(c.fetch(Request::get(format!("http://127.0.0.1:{gone}/"))).await, Err(FetchError::Network(_))));
    }
}
