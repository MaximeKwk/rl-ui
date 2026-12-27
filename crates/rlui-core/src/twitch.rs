//! Commandes du chat Twitch (`!wl`, `!mmr`…) : connexion par code (twitch.tv/activate) puis chat IRC
//! (copie de `core/twitch.js`).
//!
//! Le jeton est rangé à part (`twitch-auth.json` dans le dossier de données), jamais envoyé aux pages.
//! Le fichier contient `{ "enc": "enc:v2:…" }` (connexion scellée par le coffre) ou, sans chiffrement, la connexion
//! en clair. Une connexion de la v2 (`enc:v1:`) ou en clair est relue puis rescellée au format actuel.
//! Les événements `status` et `command` de la v2 arrivent sur le canal rendu par [`TwitchChat::new`].

use crate::fetch::{Fetch, HttpClient, Request};
use crate::jsval::{self, to_js_string, to_number, truthy};
use crate::util::now_ms;
use crate::vault::Vault;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// Identifiant PUBLIC de l'application Twitch « RL-UI » (type « Public »). Remplaçable par `RLUI_TWITCH_CLIENT_ID`.
pub const TWITCH_CLIENT_ID: &str = "tr82baux8w08dbceriq6q0ilyn47zw";
const SCOPES: &str = "chat:read chat:edit";
pub const IRC_URL: &str = "wss://irc-ws.chat.twitch.tv:443";

// ---------------------------------------------------------------- IRC

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IrcMessage {
    pub tags: Vec<(String, String)>,
    pub prefix: String,
    pub command: String,
    pub params: Vec<String>,
}

impl IrcMessage {
    pub fn tag(&self, k: &str) -> Option<&str> {
        self.tags.iter().rev().find(|(t, _)| t == k).map(|(_, v)| v.as_str())
    }
}

/// `s.slice(start, end)` avec un `end` négatif possible (comme `indexOf` qui renvoie -1).
fn js_slice(s: &str, start: usize, end: Option<isize>) -> &str {
    let len = s.len() as isize;
    let e = match end {
        None => len,
        Some(e) if e < 0 => (len + e).max(0),
        Some(e) => e.min(len),
    } as usize;
    let mut e = e.max(start.min(s.len()));
    while !s.is_char_boundary(e) {
        e -= 1;
    }
    let st = start.min(e);
    &s[st..e]
}

fn index_of(s: &str, pat: &str) -> isize {
    s.find(pat).map_or(-1, |i| i as isize)
}

/// Lit une ligne IRC de Twitch : tags, auteur, commande, paramètres.
pub fn parse_irc(line: &str) -> IrcMessage {
    let mut m = IrcMessage::default();
    let mut rest = line.to_owned();
    if rest.starts_with('@') {
        let i = index_of(&rest, " ");
        for kv in js_slice(&rest, 1, Some(i)).split(';') {
            let (k, v) = match kv.find('=') {
                None => (kv.to_owned(), String::new()),
                Some(j) => (kv[..j].to_owned(), kv[j + 1..].replace("\\s", " ").replace("\\:", ";").replace("\\\\", "\\")),
            };
            m.tags.retain(|(t, _)| *t != k);
            m.tags.push((k, v));
        }
        rest = js_slice(&rest, (i + 1) as usize, None).to_owned();
    }
    if rest.starts_with(':') {
        let i = index_of(&rest, " ");
        m.prefix = js_slice(&rest, 1, Some(i)).to_owned();
        rest = js_slice(&rest, (i + 1) as usize, None).to_owned();
    }
    let t = rest.find(" :");
    let head = t.map_or(rest.as_str(), |t| &rest[..t]);
    let mut parts: Vec<String> = head.split(' ').filter(|p| !p.is_empty()).map(str::to_owned).collect();
    m.command = if parts.is_empty() { String::new() } else { parts.remove(0) };
    m.params = parts;
    if let Some(t) = t {
        m.params.push(rest[t + 2..].to_owned());
    }
    m
}

/// Commande reconnue dans un message (`!wl`, `!WL please` → `wl`), selon la liste des commandes.
pub fn match_command<'a>(text: &str, commands: &'a [Value]) -> Option<&'a Value> {
    let t = jsval::js_trim(text);
    let rest = t.strip_prefix('!')?;
    let word: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-').take(30).collect();
    if word.is_empty() {
        return None;
    }
    let word = word.to_lowercase();
    let norm = |s: &str| {
        let l = jsval::js_trim(s).to_lowercase();
        l.strip_prefix('!').map(str::to_owned).unwrap_or(l)
    };
    commands.iter().find(|c| {
        if c.get("enabled") == Some(&Value::Bool(false)) {
            return false;
        }
        let aliases = c.get("aliases").filter(|a| truthy(Some(a))).map(|a| to_js_string(Some(a))).unwrap_or_default();
        let name = c.get("name").and_then(Value::as_str).map(norm);
        name.as_deref() == Some(word.as_str()) || aliases.split(',').any(|a| norm(a) == word)
    })
}

/// Texte envoyé dans le chat : une seule ligne, longueur limitée par Twitch.
pub fn chat_safe(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut nl = false;
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            if !nl {
                out.push(' ');
            }
            nl = true;
        } else {
            nl = false;
            out.push(c);
        }
    }
    jsval::slice16(jsval::js_trim(&out), 480)
}

// ---------------------------------------------------------------- WebSocket (ws:// ou wss:// en rustls)

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

type Ws = tokio_tungstenite::WebSocketStream<Box<dyn Io>>;

/// Délai pour établir la connexion au chat, puis pour qu'un envoi parte.
const NET_TIMEOUT: Duration = Duration::from_secs(15);

async fn connect_ws(url: &str) -> Result<Ws, String> {
    tokio::time::timeout(NET_TIMEOUT, open_ws(url)).await.map_err(|_| "timeout".to_owned())?
}

async fn open_ws(url: &str) -> Result<Ws, String> {
    let u = url::Url::parse(url).map_err(|e| e.to_string())?;
    let host = u.host_str().ok_or("host")?.to_owned();
    let tls = u.scheme() == "wss";
    let port = u.port().unwrap_or(if tls { 443 } else { 80 });
    let tcp = tokio::net::TcpStream::connect((host.as_str(), port)).await.map_err(|e| e.to_string())?;
    let stream: Box<dyn Io> = if tls {
        use tokio_rustls::rustls;
        // ring (comme reqwest) : aws-lc demanderait CMake et NASM pour compiler sous Windows ; ring n.a pas
        // d.échange de clés post-quantique, ce qui ne change rien pour le chat de Twitch.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config =
            rustls::ClientConfig::builder_with_provider(Arc::new(provider)).with_safe_default_protocol_versions().map_err(|e| e.to_string())?.with_root_certificates(roots).with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(host).map_err(|e| e.to_string())?;
        Box::new(tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, tcp).await.map_err(|e| e.to_string())?)
    } else {
        Box::new(tcp)
    };
    let req = url.into_client_request().map_err(|e| e.to_string())?;
    let (ws, _) = tokio_tungstenite::client_async(req, stream).await.map_err(|e| e.to_string())?;
    Ok(ws)
}

// ---------------------------------------------------------------- client

/// Réglages complets de l'app (le chat lit `chat`).
pub type GetSettings = Arc<dyn Fn() -> Value + Send + Sync>;
/// Texte de réponse à une commande (l'objet commande des réglages).
pub type Render = Arc<dyn Fn(&Value) -> String + Send + Sync>;

pub struct TwitchOptions {
    pub data_dir: PathBuf,
    pub get_settings: GetSettings,
    pub render: Render,
    pub fetch: Arc<dyn Fetch>,
    pub irc_url: String,
    /// Tests : délai entre deux vérifications du code.
    pub poll_ms: Option<u64>,
    /// Sans nouvelles du chat pendant ce temps, on lui demande s'il est là ; sans réponse, on se reconnecte.
    pub quiet: Duration,
    pub vault: Vault,
    pub client_id: String,
}

impl TwitchOptions {
    /// Les valeurs de l'app : vrai client HTTP, chat de Twitch, identifiant public (ou `RLUI_TWITCH_CLIENT_ID`).
    pub fn new(data_dir: impl Into<PathBuf>, get_settings: GetSettings, render: Render, vault: Vault) -> TwitchOptions {
        TwitchOptions {
            data_dir: data_dir.into(),
            get_settings,
            render,
            fetch: Arc::new(HttpClient::new()),
            irc_url: IRC_URL.into(),
            poll_ms: None,
            quiet: Duration::from_secs(60),
            vault,
            client_id: std::env::var("RLUI_TWITCH_CLIENT_ID").unwrap_or_else(|_| TWITCH_CLIENT_ID.into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TwitchStatus {
    pub available: bool,
    /// `off` | `code` | `connecting` | `connected` | `error`
    pub state: String,
    pub login: Option<String>,
    pub channel: String,
    pub code: Option<String>,
    pub uri: Option<String>,
    pub error: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TwitchEvent {
    Status(TwitchStatus),
    /// Une commande a reçu sa réponse dans le chat.
    Command {
        name: String,
        user: String,
        text: String,
    },
}

struct Device {
    id: u64,
    code: String,
    uri: String,
    expires_at: f64,
    device_code: String,
    interval: f64,
}

struct Conn {
    id: u64,
    task: JoinHandle<()>,
}

struct State {
    auth: Option<Map<String, Value>>,
    conn: Option<Conn>,
    state: &'static str,
    error: String,
    device: Option<Device>,
    last_use: HashMap<String, i64>,
    retry: u32,
    /// Jeton déjà renouvelé depuis la dernière connexion réussie : un second refus demande de se reconnecter.
    renewed: bool,
    timer: Option<JoinHandle<()>>,
    poll: Option<JoinHandle<()>>,
}

struct Inner {
    o: TwitchOptions,
    file: PathBuf,
    tx: UnboundedSender<TwitchEvent>,
    st: Mutex<State>,
    ids: AtomicU64,
}

#[derive(Clone)]
pub struct TwitchChat {
    inner: Arc<Inner>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `{ ok, status, body }` d'un formulaire envoyé à Twitch.
struct Posted {
    ok: bool,
    status: u16,
    body: Value,
}

fn msg_of(body: &Value, status: u16) -> String {
    body.get("message").filter(|m| truthy(Some(m))).map_or_else(|| format!("Twitch {status}"), |m| to_js_string(Some(m)))
}

impl Inner {
    fn channel(st: &State) -> String {
        st.auth.as_ref().map(|a| jsval::str_or_empty(a.get("login")).to_lowercase()).unwrap_or_default()
    }

    fn status_of(&self, st: &State) -> TwitchStatus {
        TwitchStatus {
            available: !self.o.client_id.is_empty(),
            state: st.state.into(),
            login: st.auth.as_ref().and_then(|a| a.get("login")).filter(|l| !l.is_null()).map(|l| to_js_string(Some(l))),
            channel: Self::channel(st),
            code: st.device.as_ref().map(|d| d.code.clone()),
            uri: st.device.as_ref().map(|d| d.uri.clone()),
            error: st.error.clone(),
        }
    }

    fn changed(&self, st: &State) {
        let _ = self.tx.send(TwitchEvent::Status(self.status_of(st)));
    }

    fn chat(&self) -> Value {
        (self.o.get_settings)().get("chat").cloned().unwrap_or_else(|| json!({}))
    }

    /// Lit `twitch-auth.json` ; une connexion en clair ou de la v2 est rescellée au format actuel.
    fn load_auth(&self) -> Option<Map<String, Value>> {
        let raw = jsval::parse(&std::fs::read(&self.file).ok()?)?;
        let enc = raw.get("enc").filter(|e| truthy(Some(e)));
        let a = match enc {
            Some(e) => {
                let opened = match e.as_str() {
                    Some(s) => self.o.vault.open(s),
                    None => to_js_string(Some(e)),
                };
                serde_json::from_str::<Value>(if opened.is_empty() { "null" } else { &opened }).ok()?
            }
            None => raw.clone(),
        };
        let a = a.as_object().filter(|a| truthy(a.get("access_token")))?.clone();
        let legacy = enc.and_then(Value::as_str).is_some_and(Vault::is_legacy);
        if (enc.is_none() || legacy) && self.o.vault.available() {
            self.write(&a); // ancienne version (en clair ou v2) : on rescelle
        }
        Some(a)
    }

    fn write(&self, a: &Map<String, Value>) {
        let a = Value::Object(a.clone());
        let body = if self.o.vault.available() { json!({ "enc": self.o.vault.seal(&jsval::stringify(&a)) }) } else { a };
        if let Err(e) = crate::store::write_atomic(&self.file, jsval::stringify(&body).as_bytes()) {
            eprintln!("[twitch] connexion non enregistrée : {e}");
        }
    }

    fn save_auth(&self, st: &mut State, a: Option<Map<String, Value>>) {
        match &a {
            None => {
                let _ = std::fs::remove_file(&self.file);
            }
            Some(a) => self.write(a),
        }
        st.auth = a;
    }

    async fn post(&self, url: &str, form: &[(&str, &str)]) -> Result<Posted, String> {
        let r = self.o.fetch.fetch(Request::post(url).form(form)).await.map_err(|e| e.to_string())?;
        Ok(Posted { ok: r.ok(), status: r.status, body: r.json() })
    }

    async fn use_tokens(&self, tok: &Value) -> Result<(), String> {
        let at = to_js_string(tok.get("access_token"));
        let v = self.o.fetch.fetch(Request::get("https://id.twitch.tv/oauth2/validate").header("Authorization", format!("OAuth {at}"))).await.map_err(|e| e.to_string())?;
        let info = v.json();
        if !v.ok() || !truthy(info.get("login")) {
            return Err("invalid-token".into());
        }
        let mut st = lock(&self.st);
        let refresh = tok.get("refresh_token").filter(|r| truthy(Some(r))).cloned().or_else(|| st.auth.as_ref().and_then(|a| a.get("refresh_token")).filter(|r| !r.is_null()).cloned());
        let mut a = Map::new();
        a.insert("access_token".into(), Value::from(at));
        if let Some(r) = refresh {
            a.insert("refresh_token".into(), r);
        }
        a.insert("login".into(), info["login"].clone());
        if let Some(u) = info.get("user_id") {
            a.insert("userId".into(), u.clone());
        }
        self.save_auth(&mut st, Some(a));
        Ok(())
    }

    /// Renouvelle le jeton. `Ok(false)` : Twitch refuse, il faut se reconnecter ; `Err` : Twitch injoignable, à réessayer.
    async fn refresh(&self) -> Result<bool, String> {
        let rt = lock(&self.st).auth.as_ref().and_then(|a| a.get("refresh_token")).filter(|r| truthy(Some(r))).map(|r| to_js_string(Some(r)));
        let Some(rt) = rt else { return Ok(false) };
        let r = self.post("https://id.twitch.tv/oauth2/token", &[("client_id", &self.o.client_id), ("grant_type", "refresh_token"), ("refresh_token", &rt)]).await?;
        if matches!(r.status, 400 | 401 | 403) {
            return Ok(false);
        }
        if !r.ok || !truthy(r.body.get("access_token")) {
            return Err(msg_of(&r.body, r.status));
        }
        // enregistré tout de suite : l'ancien jeton de renouvellement ne resservira pas
        let mut st = lock(&self.st);
        let Some(mut a) = st.auth.clone() else { return Ok(false) };
        for k in ["access_token", "refresh_token"] {
            if let Some(v) = r.body.get(k).filter(|v| truthy(Some(v))) {
                a.insert(k.into(), v.clone());
            }
        }
        self.save_auth(&mut st, Some(a));
        Ok(true)
    }

    fn poll(self: &Arc<Self>, st: &mut State) {
        let Some(dev) = &st.device else { return };
        let (id, ms) = (dev.id, self.o.poll_ms.unwrap_or((dev.interval * 1000.0) as u64));
        let me = self.clone();
        st.poll = Some(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            me.poll_once(id).await;
        }));
    }

    async fn poll_once(self: &Arc<Self>, id: u64) {
        let device_code = {
            let mut st = lock(&self.st);
            let Some(dev) = st.device.as_ref().filter(|d| d.id == id) else { return };
            if (now_ms() as f64) > dev.expires_at {
                st.device = None;
                st.state = "off";
                st.error = "expired".into();
                return self.changed(&st);
            }
            dev.device_code.clone()
        };
        let form = [("client_id", self.o.client_id.as_str()), ("scopes", SCOPES), ("device_code", device_code.as_str()), ("grant_type", "urn:ietf:params:oauth:grant-type:device_code")];
        match self.post("https://id.twitch.tv/oauth2/token", &form).await {
            Ok(r) if r.ok && truthy(r.body.get("access_token")) => {
                lock(&self.st).device = None;
                if let Err(e) = self.use_tokens(&r.body).await {
                    let mut st = lock(&self.st);
                    st.state = "error";
                    st.error = e;
                    return self.changed(&st);
                }
                return self.connect();
            }
            Ok(r) => {
                // "authorization_pending" tant que l'utilisateur n'a pas validé
                let m = jsval::str_or_empty(r.body.get("message")).to_lowercase();
                if !m.contains("pending") && !m.contains("slow_down") {
                    let mut st = lock(&self.st);
                    st.device = None;
                    st.state = "error";
                    st.error = msg_of(&r.body, r.status);
                    return self.changed(&st);
                }
            }
            Err(e) => lock(&self.st).error = e,
        }
        let mut st = lock(&self.st);
        self.poll(&mut st);
    }

    fn disconnect(&self, st: &mut State, keep_state: bool) {
        if let Some(t) = st.timer.take() {
            t.abort();
        }
        if let Some(c) = st.conn.take() {
            c.task.abort();
        }
        if !keep_state {
            st.state = "off";
            self.changed(st);
        }
    }

    fn connect(self: &Arc<Self>) {
        let mut st = lock(&self.st);
        self.disconnect(&mut st, true);
        let Some(auth) = st.auth.clone() else { return };
        let channel = Self::channel(&st);
        st.state = "connecting";
        self.changed(&st);
        let id = self.ids.fetch_add(1, Ordering::SeqCst) + 1;
        let (out, out_rx) = unbounded_channel();
        let task = tokio::spawn(run(self.clone(), id, auth, channel, out.clone(), out_rx));
        st.conn = Some(Conn { id, task });
    }

    fn on_close(self: &Arc<Self>, id: u64) {
        let mut st = lock(&self.st);
        if st.conn.as_ref().is_none_or(|c| c.id != id) {
            return;
        }
        st.conn = None;
        if st.state == "off" {
            return;
        }
        self.reconnect_later(&mut st);
    }

    /// Nouvel essai, de plus en plus espacé (2 s à 1 min).
    fn reconnect_later(self: &Arc<Self>, st: &mut State) {
        st.state = "connecting";
        self.changed(st);
        let ms = (2000u64.saturating_mul(1u64 << st.retry.min(20))).min(60_000);
        st.retry += 1;
        let me = self.clone();
        st.timer = Some(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            me.connect();
        }));
    }

    fn line(self: &Arc<Self>, line: &str, out: &UnboundedSender<String>) {
        let m = parse_irc(line);
        let p = |i: usize| m.params.get(i).map(String::as_str);
        if m.command == "PING" {
            let _ = out.send(format!("PONG :{}", p(0).filter(|s| !s.is_empty()).unwrap_or("tmi.twitch.tv")));
            return;
        }
        let notice = p(1).unwrap_or("").to_lowercase();
        if m.command == "NOTICE" && (notice.contains("authentication failed") || notice.contains("improperly formatted auth")) {
            // jeton expiré : on le renouvelle une fois, sinon il faut se reconnecter
            let mut st = lock(&self.st);
            self.disconnect(&mut st, true);
            let again = std::mem::replace(&mut st.renewed, true);
            let me = self.clone();
            // (dans `timer` : une déconnexion demandée entre-temps annule la suite)
            st.timer = Some(tokio::spawn(async move {
                let r = if again { Ok(false) } else { me.refresh().await };
                if r == Ok(true) {
                    return me.connect();
                }
                let mut st = lock(&me.st);
                if r.is_err() {
                    // Twitch injoignable : le compte reste relié, on réessaie plus tard
                    st.renewed = false;
                    return me.reconnect_later(&mut st);
                }
                st.renewed = false;
                me.save_auth(&mut st, None);
                st.state = "error";
                st.error = "auth".into();
                me.changed(&st);
            }));
            return;
        }
        let login = lock(&self.st).auth.as_ref().map(|a| to_js_string(a.get("login"))).unwrap_or_else(|| "null".into());
        if m.command == "ROOMSTATE" || (m.command == "JOIN" && m.prefix.starts_with(&format!("{login}!"))) {
            let mut st = lock(&self.st);
            if st.state != "connected" {
                st.state = "connected";
                st.error = String::new();
                st.retry = 0;
                st.renewed = false;
                self.changed(&st);
            }
            return;
        }
        if m.command == "PRIVMSG" {
            self.on_message(&m, out);
        }
    }

    fn on_message(&self, m: &IrcMessage, out: &UnboundedSender<String>) {
        let s = self.chat();
        if s.get("enabled") == Some(&Value::Bool(false)) {
            return;
        }
        let empty = vec![];
        let commands = s.get("commands").and_then(Value::as_array).unwrap_or(&empty);
        let Some(cmd) = match_command(m.params.get(1).map_or("", String::as_str), commands) else { return };
        let name = to_js_string(cmd.get("name"));
        let now = now_ms();
        let cd = {
            let n = to_number(s.get("cooldown"));
            ((if n.is_nan() { 0.0 } else { n }).max(0.0) * 1000.0) as i64
        };
        {
            let mut st = lock(&self.st);
            if now - st.last_use.get(&name).copied().unwrap_or(0) < cd {
                return;
            }
            st.last_use.insert(name.clone(), now);
        }
        let text = chat_safe(&(self.o.render)(cmd));
        if text.is_empty() {
            return;
        }
        let reply = m.tag("id").filter(|i| !i.is_empty()).map(|i| format!("@reply-parent-msg-id={i} ")).unwrap_or_default();
        let _ = out.send(format!("{reply}PRIVMSG {} :{text}", m.params.first().map_or("", String::as_str)));
        let user = m.tag("display-name").filter(|u| !u.is_empty()).map(str::to_owned).unwrap_or_else(|| m.prefix.split('!').next().unwrap_or("").to_owned());
        let _ = self.tx.send(TwitchEvent::Command { name, user, text });
    }
}

/// Une connexion au chat, de l'ouverture à la fermeture.
async fn run(inner: Arc<Inner>, id: u64, auth: Map<String, Value>, channel: String, out: UnboundedSender<String>, mut out_rx: UnboundedReceiver<String>) {
    let Ok(ws) = connect_ws(&inner.o.irc_url).await else { return inner.on_close(id) };
    let (mut sink, mut stream) = ws.split();
    for l in [
        "CAP REQ :twitch.tv/tags twitch.tv/commands".to_owned(),
        format!("PASS oauth:{}", to_js_string(auth.get("access_token"))),
        format!("NICK {}", to_js_string(auth.get("login"))),
        format!("JOIN #{channel}"),
    ] {
        let _ = out.send(l);
    }
    // une connexion coupée sans prévenir (veille, Wi-Fi changé) reste ouverte en apparence : on vérifie qu'elle répond
    let quiet = inner.o.quiet;
    let mut check = tokio::time::interval_at(tokio::time::Instant::now() + quiet, quiet);
    let mut silent = 0;
    loop {
        tokio::select! {
            l = out_rx.recv() => match l {
                Some(l) => { if !matches!(tokio::time::timeout(NET_TIMEOUT, sink.send(Message::text(l))).await, Ok(Ok(()))) { break; } }
                None => break,
            },
            _ = check.tick() => {
                silent += 1;
                if silent > 2 {
                    break;
                }
                if silent == 2 {
                    let _ = out.send("PING :rl-ui".into());
                }
            }
            m = stream.next() => { silent = 0; match m {
                Some(Ok(Message::Text(t))) => {
                    for line in t.as_str().split("\r\n").filter(|l| !l.is_empty()) {
                        inner.line(line, &out);
                    }
                }
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            } }
        }
    }
    inner.on_close(id);
}

impl TwitchChat {
    pub fn new(o: TwitchOptions) -> (TwitchChat, UnboundedReceiver<TwitchEvent>) {
        let (tx, rx) = unbounded_channel();
        let file = o.data_dir.join("twitch-auth.json");
        let st = State { auth: None, conn: None, state: "off", error: String::new(), device: None, last_use: HashMap::new(), retry: 0, renewed: false, timer: None, poll: None };
        let inner = Arc::new(Inner { o, file, tx, st: Mutex::new(st), ids: AtomicU64::new(0) });
        let auth = inner.load_auth();
        lock(&inner.st).auth = auth;
        (TwitchChat { inner }, rx)
    }

    /// État pour les pages : jamais le jeton.
    pub fn status(&self) -> TwitchStatus {
        self.inner.status_of(&lock(&self.inner.st))
    }

    /// Connexion par code : demande un code à afficher (twitch.tv/activate), puis attend que l'utilisateur le valide.
    pub async fn start_login(&self) -> Result<TwitchStatus, String> {
        let inner = &self.inner;
        if inner.o.client_id.is_empty() {
            return Err("twitch-unavailable".into());
        }
        if let Some(p) = lock(&inner.st).poll.take() {
            p.abort();
        }
        let r = inner.post("https://id.twitch.tv/oauth2/device", &[("client_id", &inner.o.client_id), ("scopes", SCOPES)]).await?;
        if !r.ok {
            return Err(msg_of(&r.body, r.status));
        }
        let d = &r.body;
        let interval = {
            let n = to_number(d.get("interval"));
            (if n.is_nan() || n == 0.0 { 5.0 } else { n }).max(2.0)
        };
        let mut st = lock(&inner.st);
        inner.disconnect(&mut st, true);
        st.device = Some(Device {
            id: inner.ids.fetch_add(1, Ordering::SeqCst) + 1,
            code: to_js_string(d.get("user_code")),
            uri: to_js_string(d.get("verification_uri")),
            expires_at: now_ms() as f64 + to_number(d.get("expires_in")) * 1000.0,
            device_code: to_js_string(d.get("device_code")),
            interval,
        });
        st.state = "code";
        st.error = String::new();
        inner.changed(&st);
        inner.poll(&mut st);
        Ok(inner.status_of(&st))
    }

    pub fn logout(&self) {
        let inner = &self.inner;
        let mut st = lock(&inner.st);
        inner.disconnect(&mut st, false);
        inner.save_auth(&mut st, None);
        st.device = None;
        if let Some(p) = st.poll.take() {
            p.abort();
        }
        st.state = "off";
        st.error = String::new();
        inner.changed(&st);
    }

    /// Au démarrage : se connecte au chat si un compte est relié et le chat activé.
    pub fn start(&self) {
        let ok = lock(&self.inner.st).auth.is_some() && !self.inner.o.client_id.is_empty() && self.inner.chat().get("enabled") != Some(&Value::Bool(false));
        if ok {
            self.connect();
        }
    }

    /// Réglages changés : (re)connexion ou arrêt selon `chat.enabled`.
    pub fn configure(&self) {
        if self.inner.chat().get("enabled") == Some(&Value::Bool(false)) {
            self.disconnect(false);
        } else if lock(&self.inner.st).conn.is_none() {
            self.start();
        }
    }

    pub fn connect(&self) {
        self.inner.connect();
    }

    pub fn disconnect(&self, keep_state: bool) {
        let mut st = lock(&self.inner.st);
        self.inner.disconnect(&mut st, keep_state);
    }

    pub fn stop(&self) {
        let mut st = lock(&self.inner.st);
        if let Some(p) = st.poll.take() {
            p.abort();
        }
        self.inner.disconnect(&mut st, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::{FetchFuture, Response};
    use crate::themes::tests::Tmp;
    use tokio::net::TcpListener;

    #[test]
    fn lecture_des_messages_irc() {
        let m = parse_irc("@badge-info=;display-name=Viewer\\s1;id=abc-123 :viewer1!viewer1@viewer1.tmi.twitch.tv PRIVMSG #zoxam :!wl stp");
        assert_eq!(m.command, "PRIVMSG");
        assert_eq!(m.params, ["#zoxam", "!wl stp"]);
        assert_eq!(m.tag("display-name"), Some("Viewer 1"));
        assert_eq!(m.tag("id"), Some("abc-123"));
        assert_eq!(m.tag("badge-info"), Some(""));
        assert_eq!(parse_irc("PING :tmi.twitch.tv").params[0], "tmi.twitch.tv");
        assert_eq!(parse_irc(":tmi.twitch.tv 001 zoxam :Welcome").params, ["zoxam", "Welcome"]);
        assert_eq!(parse_irc("").command, "");
    }

    #[test]
    fn commandes_alias_et_desactivees() {
        let cmds = vec![json!({ "name": "wl", "aliases": "record, !score", "enabled": true }), json!({ "name": "ot", "aliases": "", "enabled": false })];
        assert_eq!(match_command("!WL", &cmds).unwrap()["name"], "wl");
        assert_eq!(match_command("!score please", &cmds).unwrap()["name"], "wl");
        assert!(match_command("!ot", &cmds).is_none());
        assert!(match_command("hello !wl", &cmds).is_none());
        assert_eq!(chat_safe("a\r\nPRIVMSG #x :pirate"), "a PRIVMSG #x :pirate");
    }

    /// Faux Twitch (OAuth) : code, deux attentes, puis le jeton.
    struct FakeTwitch {
        polls: Mutex<u32>,
    }

    impl Fetch for FakeTwitch {
        fn fetch(&self, req: Request) -> FetchFuture<'_> {
            Box::pin(async move {
                let json = |status: u16, body: Value| Ok(Response { status, headers: vec![], body: body.to_string().into_bytes() });
                if req.url.ends_with("/oauth2/device") {
                    return json(200, json!({ "device_code": "DEV", "user_code": "ABCD-EFGH", "verification_uri": "https://www.twitch.tv/activate", "expires_in": 600, "interval": 5 }));
                }
                if req.url.ends_with("/oauth2/token") {
                    let mut p = self.polls.lock().unwrap();
                    *p += 1;
                    return if *p < 2 { json(400, json!({ "message": "authorization_pending" })) } else { json(200, json!({ "access_token": "tok", "refresh_token": "ref" })) };
                }
                if req.url.ends_with("/oauth2/validate") {
                    assert!(req.headers.iter().any(|(k, v)| k == "Authorization" && v == "OAuth tok"));
                    return json(200, json!({ "login": "zoxam", "user_id": "42" }));
                }
                Err(crate::fetch::FetchError::Network(req.url))
            })
        }
    }

    async fn wait_for(f: impl Fn() -> bool) -> bool {
        for _ in 0..200 {
            if f() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[tokio::test]
    async fn connexion_par_code_puis_reponse_dans_le_chat() {
        let dir = Tmp::new("rlui-tw-");
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let received = Arc::new(Mutex::new(Vec::<String>::new()));
        let (to_client, mut from_test) = unbounded_channel::<String>();
        let rec = received.clone();
        tokio::spawn(async move {
            let (sock, _) = l.accept().await.unwrap();
            let ws = tokio_tungstenite::accept_async(sock).await.unwrap();
            let (mut sink, mut stream) = ws.split();
            loop {
                tokio::select! {
                    m = stream.next() => match m {
                        Some(Ok(Message::Text(t))) => {
                            let line = t.as_str().to_owned();
                            rec.lock().unwrap().push(line.clone());
                            if let Some(ch) = line.strip_prefix("JOIN ") {
                                sink.send(Message::text(format!("@room-id=1 :tmi.twitch.tv ROOMSTATE {ch}\r\n"))).await.unwrap();
                            }
                        }
                        _ => break,
                    },
                    l = from_test.recv() => match l { Some(l) => sink.send(Message::text(l)).await.unwrap(), None => break },
                }
            }
        });
        let settings = json!({ "chat": { "enabled": true, "channel": "autre_chaine", "cooldown": 30, "commands": [{ "name": "wl", "aliases": "", "enabled": true, "text": "" }] } });
        let mut o = TwitchOptions::new(&dir.0, Arc::new(move || settings.clone()), Arc::new(|_| "Zoxam: 12W - 5L".to_owned()), Vault::none());
        o.fetch = Arc::new(FakeTwitch { polls: Mutex::new(0) });
        o.client_id = "test".into();
        o.irc_url = format!("ws://127.0.0.1:{port}");
        o.poll_ms = Some(30);
        let (chat, mut rx) = TwitchChat::new(o);
        let st = chat.start_login().await.unwrap();
        assert_eq!(st.code.as_deref(), Some("ABCD-EFGH"));
        assert!(wait_for(|| chat.status().state == "connected").await, "{:?}", chat.status());
        {
            let r = received.lock().unwrap();
            assert!(r.contains(&"PASS oauth:tok".to_string()));
            assert!(r.contains(&"JOIN #zoxam".to_string()));
        }
        assert!(!serde_json::to_string(&chat.status()).unwrap().contains("tok"), "le jeton ne sort jamais vers les pages");
        assert!(dir.0.join("twitch-auth.json").exists());

        to_client.send("@display-name=Viewer;id=m1 :viewer!viewer@viewer.tmi.twitch.tv PRIVMSG #zoxam :!wl\r\n".into()).unwrap();
        to_client.send("@display-name=Viewer;id=m2 :viewer!viewer@viewer.tmi.twitch.tv PRIVMSG #zoxam :!wl\r\n".into()).unwrap(); // délai : ignoré
        assert!(wait_for(|| received.lock().unwrap().iter().any(|l| l.contains("PRIVMSG #zoxam :"))).await);
        tokio::time::sleep(Duration::from_millis(100)).await;
        let replies: Vec<String> = received.lock().unwrap().iter().filter(|l| l.contains("PRIVMSG #zoxam :")).cloned().collect();
        assert_eq!(replies, ["@reply-parent-msg-id=m1 PRIVMSG #zoxam :Zoxam: 12W - 5L"]);
        let mut cmds = vec![];
        while let Ok(e) = rx.try_recv() {
            if let TwitchEvent::Command { name, user, text } = e {
                cmds.push((name, user, text));
            }
        }
        assert_eq!(cmds, [("wl".to_string(), "Viewer".to_string(), "Zoxam: 12W - 5L".to_string())]);

        chat.logout();
        assert!(!dir.0.join("twitch-auth.json").exists());
        assert_eq!(chat.status().state, "off");
    }

    /// Faux Twitch dont le renouvellement échoue d'abord sans réponse, puis répond `status`.
    struct Renewal {
        calls: Mutex<u32>,
        status: u16,
    }

    impl Fetch for Renewal {
        fn fetch(&self, req: Request) -> FetchFuture<'_> {
            Box::pin(async move {
                let mut n = self.calls.lock().unwrap();
                *n += 1;
                if *n == 1 {
                    return Err(crate::fetch::FetchError::Network(req.url));
                }
                let body = if self.status == 200 { json!({ "access_token": "neuf", "refresh_token": "r2" }) } else { json!({ "message": "Invalid refresh token" }) };
                Ok(Response { status: self.status, headers: vec![], body: body.to_string().into_bytes() })
            })
        }
    }

    /// Faux chat : refuse tout jeton sauf `neuf` ; muet ensuite. Compte les connexions.
    async fn strict_chat() -> (u16, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let log = Arc::new(Mutex::new(Vec::new()));
        let rec = log.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = l.accept().await {
                let rec = rec.clone();
                tokio::spawn(async move {
                    let mut ws = tokio_tungstenite::accept_async(sock).await.unwrap();
                    let mut ok = false;
                    while let Some(Ok(Message::Text(t))) = ws.next().await {
                        let l = t.as_str().to_owned();
                        rec.lock().unwrap().push(l.clone());
                        ok |= l == "PASS oauth:neuf";
                        if l.starts_with("JOIN") {
                            let r = if ok { ":tmi.twitch.tv ROOMSTATE #zoxam" } else { ":tmi.twitch.tv NOTICE * :Login authentication failed" };
                            let _ = ws.send(Message::text(format!("{r}\r\n"))).await;
                        }
                    }
                });
            }
        });
        (port, log)
    }

    async fn renewal(status: u16) -> (Tmp, TwitchChat, Arc<Mutex<Vec<String>>>, UnboundedReceiver<TwitchEvent>) {
        let dir = Tmp::new("rlui-tw-r-");
        std::fs::write(dir.0.join("twitch-auth.json"), r#"{"access_token":"vieux","refresh_token":"r1","login":"zoxam"}"#).unwrap();
        let (port, log) = strict_chat().await;
        let mut o = TwitchOptions::new(&dir.0, Arc::new(|| json!({ "chat": { "enabled": true } })), Arc::new(|_| String::new()), Vault::none());
        o.fetch = Arc::new(Renewal { calls: Mutex::new(0), status });
        o.client_id = "test".into();
        o.irc_url = format!("ws://127.0.0.1:{port}");
        o.quiet = Duration::from_millis(400);
        let (chat, rx) = TwitchChat::new(o);
        chat.start();
        (dir, chat, log, rx)
    }

    #[tokio::test]
    async fn twitch_injoignable_ne_deconnecte_pas_le_compte() {
        let (dir, chat, log, _rx) = renewal(200).await;
        let file = dir.0.join("twitch-auth.json");
        // premier renouvellement sans réponse : le compte reste relié, puis le second essai aboutit
        assert!(wait_for(|| chat.status().state == "connected").await, "{:?}", chat.status());
        let disk = std::fs::read_to_string(&file).unwrap();
        assert!(disk.contains("neuf") && disk.contains("r2") && disk.contains("zoxam"), "{disk}");
        // le chat ne répond plus à rien : la connexion morte est remplacée
        let logins = || log.lock().unwrap().iter().filter(|l| *l == "PASS oauth:neuf").count();
        assert!(wait_for(|| logins() >= 2).await);
        assert!(log.lock().unwrap().iter().any(|l| l == "PING :rl-ui"));
        chat.stop();
    }

    #[tokio::test]
    async fn renouvellement_refuse_demande_de_se_reconnecter() {
        let (dir, chat, _log, _rx) = renewal(400).await;
        assert!(wait_for(|| chat.status().state == "error").await, "{:?}", chat.status());
        assert_eq!((chat.status().error.as_str(), chat.status().login), ("auth", None));
        assert!(!dir.0.join("twitch-auth.json").exists());
    }

    #[cfg(windows)]
    #[test]
    fn connexion_rangee_scellee_et_relue() {
        let dir = Tmp::new("rlui-tw-v-");
        let file = dir.0.join("twitch-auth.json");
        let opts = |v: Vault| TwitchOptions::new(&dir.0, Arc::new(|| json!({})), Arc::new(|_| String::new()), v);
        // ancienne version en clair : relue puis scellée sur le disque
        std::fs::write(&file, r#"{"access_token":"a","refresh_token":"r","login":"Zoxam","userId":"1"}"#).unwrap();
        let (chat, _rx) = TwitchChat::new(opts(Vault::system(&dir.0)));
        assert_eq!(chat.status().login.as_deref(), Some("Zoxam"));
        assert_eq!(chat.status().channel, "zoxam");
        let disk = std::fs::read_to_string(&file).unwrap();
        assert!(disk.contains("enc:v2:") && !disk.contains("\"access_token\""), "scellé");
        // relu depuis le format scellé
        let (again, _rx) = TwitchChat::new(opts(Vault::system(&dir.0)));
        assert_eq!(again.status().login.as_deref(), Some("Zoxam"));
        // illisible ici (pas de coffre) : aucune connexion, comme la v2
        let (none, _rx) = TwitchChat::new(opts(Vault::none()));
        assert_eq!(none.status().login, None);
        // fichier abîmé : aucune connexion
        std::fs::write(&file, "pas du json").unwrap();
        assert_eq!(TwitchChat::new(opts(Vault::system(&dir.0))).0.status().login, None);
    }
}
