//! Requêtes et réponses HTTP du serveur : les aides `_json`, `_text`, `_file`, `_page`, `_body` de la v2,
//! avec les mêmes en-têtes et la même table des types MIME.

use crate::tr;
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::{HeaderName, HeaderValue};
use hyper::{Method, Request, Response, StatusCode};
use serde_json::{Map, Value};
use std::path::Path;

pub type Resp = Response<Full<Bytes>>;

/// Taille maximale d'un corps JSON (256 Ko, comme la v2).
pub const BODY_LIMIT: usize = 256 * 1024;

const MIME: [(&str, &str); 22] = [
    ("html", "text/html; charset=utf-8"),
    ("js", "text/javascript; charset=utf-8"),
    ("css", "text/css; charset=utf-8"),
    ("json", "application/json; charset=utf-8"),
    ("svg", "image/svg+xml"),
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("webp", "image/webp"),
    ("ico", "image/x-icon"),
    ("woff2", "font/woff2"),
    ("txt", "text/plain; charset=utf-8"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/wav"),
    ("ogg", "audio/ogg"),
    ("m4a", "audio/mp4"),
    ("gif", "image/gif"),
    ("jpeg", "image/jpeg"),
    ("woff", "font/woff"),
    ("ttf", "font/ttf"),
    ("otf", "font/otf"),
    ("md", "text/plain; charset=utf-8"),
    ("zip", "application/zip"),
];

pub const JSON_TYPE: &str = "application/json; charset=utf-8";
pub const TEXT_TYPE: &str = "text/plain; charset=utf-8";
pub const HTML_TYPE: &str = "text/html; charset=utf-8";

/// Type MIME d'après l'extension (`application/octet-stream` sinon).
pub fn mime_of(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    MIME.iter().find(|(e, _)| *e == ext).map_or("application/octet-stream", |(_, t)| t)
}

/// Requête reçue : en-têtes lus tout de suite, corps lu à la demande (une seule fois).
pub struct Req {
    parts: hyper::http::request::Parts,
    body: Option<Incoming>,
}

impl Req {
    pub fn new(req: Request<Incoming>) -> Req {
        let (parts, body) = req.into_parts();
        Req { parts, body: Some(body) }
    }

    pub fn method(&self) -> &Method {
        &self.parts.method
    }

    /// Valeur d'un en-tête (absente si elle n'est pas du texte lisible).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.parts.headers.get(name).and_then(|v| v.to_str().ok())
    }

    /// Partie après `?` (sans décodage).
    pub fn query(&self) -> &str {
        self.parts.uri.query().unwrap_or("")
    }

    /// Chemin normalisé comme `new URL(...).pathname` (segments `.` / `..`, `\` → `/`), sans décodage.
    pub fn pathname(&self) -> String {
        normalize_path(self.parts.uri.path())
    }

    /// `decodeURIComponent(pathname)` ; `None` si un `%` est mal formé ou si le résultat n'est pas de l'UTF-8.
    pub fn decoded_path(&self) -> Option<String> {
        percent_decode(&self.pathname(), false)
    }

    /// Demande de passage en WebSocket (`Connection: Upgrade` + `Upgrade: websocket`).
    pub fn wants_websocket(&self) -> bool {
        let has = |name: &str, token: &str| {
            self.parts.headers.get_all(name).iter().filter_map(|v| v.to_str().ok()).any(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
        };
        has("connection", "upgrade") && has("upgrade", "websocket")
    }

    /// La requête d'origine, pour le passage en WebSocket (corps pas encore lu).
    pub fn into_request(self) -> Option<Request<Incoming>> {
        let body = self.body?;
        Some(Request::from_parts(self.parts, body))
    }
}

/// Lit le corps entier, refusé au-delà de `limit` octets.
pub async fn read_body(req: &mut Req, limit: usize) -> Result<Vec<u8>, String> {
    let Some(mut body) = req.body.take() else { return Ok(Vec::new()) };
    let mut buf = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|e| e.to_string())?;
        if let Ok(data) = frame.into_data() {
            if buf.len() + data.len() > limit {
                return Err(tr!("s.tooBig"));
            }
            buf.extend_from_slice(&data);
        }
    }
    Ok(buf)
}

/// Corps JSON (`{}` s'il est vide).
pub async fn read_json(req: &mut Req, limit: usize) -> Result<Value, String> {
    let buf = read_body(req, limit).await?;
    if buf.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_str(&String::from_utf8_lossy(&buf)).map_err(|_| tr!("s.badJson"))
}

/// `Object.fromEntries(new URLSearchParams(query))` : `+` pour espace, la dernière valeur l'emporte.
pub fn parse_query(query: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let k = percent_decode(k, true).unwrap_or_default();
        let v = percent_decode(v, true).unwrap_or_default();
        out.insert(k, Value::String(v));
    }
    out
}

/// Décodage `%XX`. `form` : `+` devient une espace et les octets invalides sont remplacés (URLSearchParams) ;
/// sinon un `%` mal formé ou de l'UTF-8 invalide donnent `None` (decodeURIComponent).
pub(crate) fn percent_decode(s: &str, form: bool) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' => {
                let hex = b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    None if form => out.push(b'%'),
                    None => return None,
                }
            }
            b'+' if form => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    if form { Some(String::from_utf8_lossy(&out).into_owned()) } else { String::from_utf8(out).ok() }
}

/// Segments `.` et `..` résolus (aussi sous la forme `%2e`), `\` lu comme `/` : le chemin que verrait la v2.
pub fn normalize_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    let is_dot = |s: &str| s == "." || s.eq_ignore_ascii_case("%2e");
    let is_dotdot = |s: &str| {
        let l = s.to_ascii_lowercase();
        l == ".." || l == ".%2e" || l == "%2e." || l == "%2e%2e"
    };
    let raw: Vec<&str> = path.split('/').skip(1).collect();
    let n = raw.len();
    let mut segs: Vec<&str> = Vec::new();
    for (i, s) in raw.iter().enumerate() {
        let last = i + 1 == n;
        if is_dotdot(s) {
            segs.pop();
            if last {
                segs.push("");
            }
        } else if is_dot(s) {
            if last {
                segs.push("");
            }
        } else {
            segs.push(s);
        }
    }
    format!("/{}", segs.join("/"))
}

/// Réponse avec les en-têtes communs (`no-store`, `nosniff`) et d'éventuels en-têtes en plus.
pub fn respond(code: u16, ty: &str, body: Vec<u8>, extra: &[(&str, &str)]) -> Resp {
    let mut res = Response::new(Full::new(Bytes::from(body)));
    *res.status_mut() = StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let h = res.headers_mut();
    let mut set = |k: &str, v: &str| {
        if let (Ok(k), Ok(v)) = (HeaderName::try_from(k), HeaderValue::try_from(v)) {
            h.insert(k, v);
        }
    };
    set("Content-Type", ty);
    set("Cache-Control", "no-store");
    set("X-Content-Type-Options", "nosniff");
    for (k, v) in extra {
        set(k, v);
    }
    res
}

pub fn json(code: u16, v: &Value) -> Resp {
    let body = serde_json::to_vec(v).unwrap_or_else(|_| b"null".to_vec());
    respond(code, JSON_TYPE, body, &[])
}

pub fn text(code: u16, s: &str) -> Resp {
    respond(code, TEXT_TYPE, s.as_bytes().to_vec(), &[])
}

/// Fichier du disque (404 « Introuvable » s'il ne se lit pas).
pub async fn file(path: &Path, extra: &[(&str, &str)]) -> Resp {
    match tokio::fs::read(path).await {
        Ok(buf) => respond(200, mime_of(path), buf, extra),
        Err(_) => text(404, "Introuvable"),
    }
}

/// Page HTML avec `{{NOM}}` remplacés (les noms inconnus restent tels quels).
pub async fn page(path: &Path, vars: &[(&str, String)], csp: Option<&str>) -> Resp {
    let Ok(buf) = tokio::fs::read(path).await else { return text(404, "Page introuvable") };
    let html = fill_vars(&String::from_utf8_lossy(&buf), vars);
    let extra: Vec<(&str, &str)> = csp.map(|c| ("Content-Security-Policy", c)).into_iter().collect();
    respond(200, HTML_TYPE, html.into_bytes(), &extra)
}

/// `html.replace(/\{\{(\w+)\}\}/g, (m, k) => (k in vars ? String(vars[k]) : m))`
pub fn fill_vars(html: &str, vars: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(i) = rest.find("{{") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let name_len = after.bytes().take_while(|b| b.is_ascii_alphanumeric() || *b == b'_').count();
        if name_len > 0 && after[name_len..].starts_with("}}") {
            let name = &after[..name_len];
            match vars.iter().find(|(k, _)| *k == name) {
                Some((_, v)) => out.push_str(v),
                None => out.push_str(&rest[i..i + 2 + name_len + 2]),
            }
            rest = &after[name_len + 2..];
        } else {
            out.push('{');
            rest = &rest[i + 1..];
        }
    }
    out.push_str(rest);
    out
}
