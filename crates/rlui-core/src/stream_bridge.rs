//! Actions automatiques dans le logiciel de stream, pour OBS Studio ou Streamlabs Desktop (copie de `core/streamBridge.js`) :
//! changer de scène (avec retour automatique) ou afficher une source pendant N secondes, à chaque événement
//! (overtime, victoire, défaite, OT gagné / perdu, série).
//!
//! - OBS Studio : obs-websocket v5 (intégré à OBS 28+), port 4455.
//! - Streamlabs Desktop : API de contrôle à distance, `ws://127.0.0.1:59650/api/websocket`, JSON-RPC 2.0, jeton.
//!
//! Les événements `status` et `log` de la v2 arrivent sur le canal rendu par [`StreamBridge::new`].
//! Toutes les méthodes s'appellent depuis le runtime tokio de l'application.

use crate::jsval::{self, to_js_string, to_number, truthy};
use crate::tr;
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// Réponse d'obs-websocket à l'identification : `base64(sha256(base64(sha256(mdp + sel)) + défi))`.
pub fn obs_auth_string(password: &str, salt: &str, challenge: &str) -> String {
    let b64 = base64::engine::general_purpose::STANDARD;
    let secret = b64.encode(Sha256::digest(format!("{password}{salt}").as_bytes()));
    b64.encode(Sha256::digest(format!("{secret}{challenge}").as_bytes()))
}

/// Réglages complets de l'app (le pont lit `obs`).
pub type GetSettings = Arc<dyn Fn() -> Value + Send + Sync>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct StreamStatus {
    /// `off` | `connecting` | `connected` | `error`
    pub state: String,
    pub error: String,
    /// `obs` | `streamlabs`
    pub software: String,
    pub name: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    Status(StreamStatus),
    /// Ligne pour le journal de l'app (action impossible…).
    Log(String),
}

/// Une source navigateur à poser dans la scène affichée.
#[derive(Clone, Debug, Default)]
pub struct BrowserSource {
    pub name: String,
    pub url: String,
    pub width: f64,
    pub height: f64,
    /// Son de la page renvoyé vers OBS.
    pub audio: bool,
    /// Taille du canevas d'OBS (alertes plein écran, compteur collé à la jauge de boost).
    pub canvas: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Obs,
    Streamlabs,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Obs => "OBS",
            Kind::Streamlabs => "Streamlabs",
        }
    }
}

type Reply = oneshot::Sender<Result<Value, String>>;

/// Une connexion (OBS ou Streamlabs) : file d'envoi, requêtes en attente de réponse.
struct Driver {
    id: u64,
    kind: Kind,
    out: UnboundedSender<Message>,
    pending: Mutex<HashMap<String, Reply>>,
    open: AtomicBool,
    next: AtomicU64,
    task: Mutex<Option<JoinHandle<()>>>,
    /// Version annoncée par OBS dans son « hello », rendue au pont avec « connecté ».
    version: Mutex<String>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Driver {
    fn reject_all(&self) {
        for (_, p) in lock(&self.pending).drain() {
            let _ = p.send(Err(tr!("s.disconnectedFrom", n = self.kind.name())));
        }
    }

    /// Coupe la connexion sans prévenir le pont (`terminate` de la v2).
    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
        self.reject_all();
        if let Some(t) = lock(&self.task).take() {
            t.abort();
        }
    }

    async fn send_and_wait(&self, key: String, text: String) -> Result<Value, String> {
        let n = self.kind.name();
        if !self.open.load(Ordering::SeqCst) {
            return Err(tr!("s.notConnected", n = n));
        }
        let (tx, rx) = oneshot::channel();
        lock(&self.pending).insert(key.clone(), tx);
        let _ = self.out.send(Message::text(text));
        match tokio::time::timeout(Duration::from_secs(5), rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(tr!("s.disconnectedFrom", n = n)),
            Err(_) => {
                lock(&self.pending).remove(&key);
                Err(tr!("s.noAnswer", n = n))
            }
        }
    }

    // ------------------------------------------------------------------ OBS

    async fn request(&self, request_type: &str, data: Option<Value>) -> Result<Value, String> {
        let id = crate::util::new_uuid();
        let mut d = json!({ "requestType": request_type, "requestId": id });
        if let Some(data) = data {
            d["requestData"] = data;
        }
        self.send_and_wait(id, json!({ "op": 6, "d": d }).to_string()).await
    }

    // ------------------------------------------------------------------ Streamlabs

    async fn call(&self, method: &str, resource: &str, args: Value) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": { "resource": resource, "args": args } });
        self.send_and_wait(id.to_string(), format!("{msg}\n")).await
    }

    async fn sl_scenes(&self) -> Result<Vec<Value>, String> {
        Ok(self.call("getScenes", "ScenesService", json!([])).await?.as_array().cloned().unwrap_or_default())
    }

    async fn sl_scene_by_name(&self, name: &Value) -> Result<Value, String> {
        self.sl_scenes().await?.into_iter().find(|x| jsval::strict_eq(x.get("name"), Some(name))).ok_or_else(|| tr!("s.sceneMissing", n = to_js_string(Some(name))))
    }

    fn sl_scene_res(sc: &Value) -> String {
        if truthy(sc.get("resourceId")) { to_js_string(sc.get("resourceId")) } else { format!("Scene[\"{}\"]", to_js_string(sc.get("id"))) }
    }

    // ------------------------------------------------------------------ commun

    async fn current_scene(&self) -> Result<Value, String> {
        match self.kind {
            Kind::Obs => {
                let r = self.request("GetCurrentProgramScene", None).await?;
                Ok(jsval::or_val(r.get("currentProgramSceneName"), r.get("sceneName").cloned().unwrap_or(Value::Null)))
            }
            Kind::Streamlabs => {
                let id = match self.call("activeSceneId", "ScenesService", json!([])).await {
                    Ok(id) => id,
                    Err(_) => {
                        let sc = self.call("activeScene", "ScenesService", json!([])).await?;
                        if truthy(Some(&sc)) { sc.get("id").cloned().unwrap_or(Value::Null) } else { sc }
                    }
                };
                let sc = self.sl_scenes().await?.into_iter().find(|x| jsval::strict_eq(x.get("id"), Some(&id)));
                Ok(sc.and_then(|s| s.get("name").cloned()).unwrap_or(Value::Null))
            }
        }
    }

    async fn set_scene(&self, name: &Value) -> Result<(), String> {
        match self.kind {
            Kind::Obs => self.request("SetCurrentProgramScene", Some(json!({ "sceneName": name }))).await.map(|_| ()),
            Kind::Streamlabs => {
                let sc = self.sl_scene_by_name(name).await?;
                self.call("makeSceneActive", "ScenesService", json!([sc.get("id")])).await.map(|_| ())
            }
        }
    }

    async fn set_source_visible(&self, scene: &Value, source: &Value, visible: bool) -> Result<(), String> {
        match self.kind {
            Kind::Obs => {
                let r = self.request("GetSceneItemId", Some(json!({ "sceneName": scene, "sourceName": source }))).await?;
                let mut d = json!({ "sceneName": scene, "sceneItemEnabled": visible });
                if let Some(id) = r.get("sceneItemId") {
                    d["sceneItemId"] = id.clone();
                }
                self.request("SetSceneItemEnabled", Some(d)).await.map(|_| ())
            }
            Kind::Streamlabs => {
                let sc = self.sl_scene_by_name(scene).await?;
                let items = self.call("getItems", &Self::sl_scene_res(&sc), json!([])).await?;
                let item = items
                    .as_array()
                    .and_then(|a| a.iter().find(|i| jsval::strict_eq(i.get("name"), Some(source))))
                    .cloned()
                    .ok_or_else(|| tr!("s.sourceMissing", s = to_js_string(Some(source)), c = to_js_string(Some(scene))))?;
                let res = if truthy(item.get("resourceId")) {
                    to_js_string(item.get("resourceId"))
                } else {
                    format!("SceneItem[\"{}\",\"{}\",\"{}\"]", to_js_string(sc.get("id")), to_js_string(item.get("sceneItemId")), to_js_string(item.get("sourceId")))
                };
                self.call("setVisibility", &res, json!([visible])).await.map(|_| ())
            }
        }
    }

    async fn add_browser_source(&self, src: &BrowserSource) -> Result<Value, String> {
        let (mut width, mut height) = (crate::util::num_value(src.width), crate::util::num_value(src.height));
        match self.kind {
            Kind::Obs => {
                let scene = self.current_scene().await?;
                if src.canvas
                    && let Ok(v) = self.request("GetVideoSettings", None).await
                    && to_number(v.get("baseWidth")) > 0.0
                    && to_number(v.get("baseHeight")) > 0.0
                {
                    width = v["baseWidth"].clone();
                    height = v["baseHeight"].clone();
                }
                let settings = json!({ "url": src.url, "width": width, "height": height, "reroute_audio": src.audio });
                let list = self.request("GetInputList", Some(json!({ "inputKind": "browser_source" }))).await?;
                let exists = list.get("inputs").and_then(Value::as_array).is_some_and(|a| a.iter().any(|i| i.get("inputName").and_then(Value::as_str) == Some(src.name.as_str())));
                if exists {
                    // déjà créée (peut-être dans une autre scène) : adresse mise à jour, posée dans la scène affichée
                    self.request("SetInputSettings", Some(json!({ "inputName": src.name, "inputSettings": settings, "overlay": true }))).await?;
                    let placed = self.request("GetSceneItemId", Some(json!({ "sceneName": scene, "sourceName": src.name }))).await.is_ok();
                    if !placed {
                        self.request("CreateSceneItem", Some(json!({ "sceneName": scene, "sourceName": src.name, "sceneItemEnabled": true }))).await?;
                    }
                    return Ok(json!({ "scene": scene, "created": false, "width": width, "height": height }));
                }
                self.request("CreateInput", Some(json!({ "sceneName": scene, "inputName": src.name, "inputKind": "browser_source", "inputSettings": settings, "sceneItemEnabled": true }))).await?;
                Ok(json!({ "scene": scene, "created": true, "width": width, "height": height }))
            }
            Kind::Streamlabs => {
                let cur = self.current_scene().await?;
                let sc = self.sl_scene_by_name(&cur).await?;
                let res = Self::sl_scene_res(&sc);
                let settings = json!({ "url": src.url, "width": width, "height": height });
                let items = self.call("getItems", &res, json!([])).await?;
                if let Some(item) = items.as_array().and_then(|a| a.iter().find(|i| i.get("name").and_then(Value::as_str) == Some(src.name.as_str()))) {
                    self.call("updateSettings", &format!("Source[\"{}\"]", to_js_string(item.get("sourceId"))), json!([settings])).await?;
                    return Ok(json!({ "scene": cur, "created": false, "width": width, "height": height }));
                }
                self.call("createAndAddSource", &res, json!([src.name, "browser_source", settings])).await?;
                Ok(json!({ "scene": cur, "created": true, "width": width, "height": height }))
            }
        }
    }

    async fn list_scenes(&self) -> Result<Value, String> {
        match self.kind {
            Kind::Obs => {
                let r = self.request("GetSceneList", None).await?;
                let mut out = Vec::new();
                for sc in r.get("scenes").and_then(Value::as_array).cloned().unwrap_or_default().iter().rev() {
                    let sources: Vec<Value> = match self.request("GetSceneItemList", Some(json!({ "sceneName": sc.get("sceneName") }))).await {
                        Ok(r) => r.get("sceneItems").and_then(Value::as_array).map(|a| a.iter().map(|i| i.get("sourceName").cloned().unwrap_or(Value::Null)).collect()).unwrap_or_default(),
                        Err(_) => vec![],
                    };
                    out.push(json!({ "name": sc.get("sceneName"), "sources": sources }));
                }
                Ok(json!({ "current": r.get("currentProgramSceneName"), "scenes": out }))
            }
            Kind::Streamlabs => {
                let mut out = Vec::new();
                for sc in self.sl_scenes().await? {
                    let sources: Vec<Value> = match self.call("getItems", &Self::sl_scene_res(&sc), json!([])).await {
                        Ok(items) => items.as_array().map(|a| a.iter().map(|i| i.get("name").cloned().unwrap_or(Value::Null)).collect()).unwrap_or_default(),
                        Err(_) => vec![],
                    };
                    out.push(json!({ "name": sc.get("name"), "sources": sources }));
                }
                let current = self.current_scene().await.unwrap_or(Value::Null);
                Ok(json!({ "current": current, "scenes": out }))
            }
        }
    }
}

struct State {
    driver: Option<Arc<Driver>>,
    state: &'static str,
    error: String,
    version: String,
    sig: String,
    retry: Option<JoinHandle<()>>,
    /// Retours programmés, un par cible (la scène affichée, ou une source) : une nouvelle action remplace le précédent.
    timers: HashMap<String, JoinHandle<()>>,
    /// Changement de scène en attente de retour : (scène de départ, scène temporaire).
    away: Option<(Value, Value)>,
}

struct Inner {
    get: GetSettings,
    tx: UnboundedSender<StreamEvent>,
    st: Mutex<State>,
    ids: AtomicU64,
    /// Une action à la fois : deux événements rapprochés (overtime puis victoire) ne se mélangent pas.
    acting: tokio::sync::Mutex<()>,
}

/// Le pont vers le logiciel de stream.
#[derive(Clone)]
pub struct StreamBridge {
    inner: Arc<Inner>,
}

impl Inner {
    fn obs(&self) -> Value {
        (self.get)().get("obs").cloned().unwrap_or_else(|| json!({}))
    }

    fn software(&self) -> &'static str {
        if self.obs().get("software").and_then(Value::as_str) == Some("streamlabs") { "streamlabs" } else { "obs" }
    }

    fn status_of(&self, st: &State) -> StreamStatus {
        let sw = self.software();
        StreamStatus { state: st.state.into(), error: st.error.clone(), software: sw.into(), name: if sw == "streamlabs" { "Streamlabs" } else { "OBS" }.into(), version: st.version.clone() }
    }

    fn set(&self, st: &mut State, state: &'static str, error: String) {
        st.state = state;
        st.error = error;
        let _ = self.tx.send(StreamEvent::Status(self.status_of(st)));
    }

    fn is_current(st: &State, id: u64) -> bool {
        st.driver.as_ref().is_some_and(|d| d.id == id)
    }

    fn connected(&self, id: u64, version: String) {
        let mut st = lock(&self.st);
        if !Self::is_current(&st, id) {
            return;
        }
        st.version = version;
        self.set(&mut st, "connected", String::new());
    }

    /// Erreur définitive tant que les réglages ne changent pas (mauvais mot de passe / jeton).
    fn fail(self: &Arc<Self>, id: u64, msg: String) {
        let mut st = lock(&self.st);
        if !Self::is_current(&st, id) {
            return;
        }
        if let Some(d) = st.driver.take() {
            d.close();
        }
        self.set(&mut st, "error", msg);
        self.schedule_retry(&mut st, 15_000);
    }

    fn closed(self: &Arc<Self>, id: u64, msg: String) {
        let mut st = lock(&self.st);
        if !Self::is_current(&st, id) {
            return;
        }
        st.driver = None;
        if st.state != "error" {
            self.set(&mut st, "error", msg);
        }
        self.schedule_retry(&mut st, 5_000);
    }

    fn schedule_retry(self: &Arc<Self>, st: &mut State, ms: u64) {
        if let Some(r) = st.retry.take() {
            r.abort();
        }
        if !truthy(self.obs().get("enabled")) {
            return;
        }
        let weak = Arc::downgrade(self);
        st.retry = Some(tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            if let Some(inner) = weak.upgrade() {
                let mut st = lock(&inner.st);
                st.retry = None;
                inner.connect(&mut st);
            }
        }));
    }

    fn disconnect(&self, st: &mut State) {
        if let Some(r) = st.retry.take() {
            r.abort();
        }
        for (_, t) in st.timers.drain() {
            t.abort();
        }
        st.away = None;
        if let Some(d) = st.driver.take() {
            d.close();
        }
    }

    fn connect(self: &Arc<Self>, st: &mut State) {
        let s = self.obs();
        st.version = String::new();
        self.set(st, "connecting", String::new());
        let kind = if self.software() == "streamlabs" { Kind::Streamlabs } else { Kind::Obs };
        let (out, out_rx) = unbounded_channel();
        let d = Arc::new(Driver {
            id: self.ids.fetch_add(1, Ordering::SeqCst) + 1,
            kind,
            out,
            pending: Mutex::new(HashMap::new()),
            open: AtomicBool::new(false),
            next: AtomicU64::new(1),
            task: Mutex::new(None),
            version: Mutex::new(String::new()),
        });
        st.driver = Some(d.clone());
        let task = tokio::spawn(run(Arc::downgrade(self), d.clone(), s, out_rx));
        *lock(&d.task) = Some(task);
    }
}

/// Une connexion, de l'ouverture à la fermeture.
async fn run(bridge: Weak<Inner>, d: Arc<Driver>, s: Value, mut out_rx: UnboundedReceiver<Message>) {
    let host = if truthy(s.get("host")) { to_js_string(s.get("host")) } else { "127.0.0.1".into() };
    let port = |k: &str, def: f64| {
        let p = to_number(s.get(k));
        if p.is_nan() || p == 0.0 { def } else { p }
    };
    let unreachable = || if d.kind == Kind::Obs { tr!("s.obsUnreachable") } else { tr!("s.slUnreachable") };
    let url = match d.kind {
        Kind::Obs => format!("ws://{host}:{}", crate::util::js_num_str(port("port", 4455.0))),
        Kind::Streamlabs => format!("ws://{host}:{}/api/websocket", crate::util::js_num_str(port("slPort", 59650.0))),
    };
    let closed = |msg: String| {
        d.open.store(false, Ordering::SeqCst);
        d.reject_all();
        if let Some(b) = bridge.upgrade() {
            b.closed(d.id, msg);
        }
    };
    let Ok(mut req) = url.as_str().into_client_request() else { return closed(unreachable()) };
    if d.kind == Kind::Obs {
        req.headers_mut().insert("Sec-WebSocket-Protocol", "obswebsocket.json".parse().expect("en-tête"));
    }
    let ws = match tokio::time::timeout(Duration::from_secs(4), tokio_tungstenite::connect_async(req)).await {
        Ok(Ok((ws, _))) => ws,
        _ => return closed(unreachable()),
    };
    d.open.store(true, Ordering::SeqCst);
    let (mut sink, mut stream) = ws.split();
    if d.kind == Kind::Streamlabs {
        // à l'ouverture : authentification par jeton
        let (b, d2, token) = (bridge.clone(), d.clone(), s.get("slToken").cloned());
        tokio::spawn(async move {
            let Some(inner) = b.upgrade() else { return };
            if !truthy(token.as_ref()) {
                return inner.fail(d2.id, tr!("s.slPasteToken"));
            }
            let token = jsval::js_trim(&to_js_string(token.as_ref())).to_owned();
            match d2.call("auth", "TcpServerService", json!([token])).await {
                Ok(_) => inner.connected(d2.id, String::new()),
                Err(e) => {
                    let l = e.to_lowercase();
                    let msg = if l.contains("auth") || l.contains("token") || l.contains("jeton") { tr!("s.slBadToken") } else { e };
                    inner.fail(d2.id, msg);
                }
            }
        });
    }
    let mut code = 1006u16;
    loop {
        tokio::select! {
            m = out_rx.recv() => match m {
                Some(m) => { if sink.send(m).await.is_err() { break; } }
                None => break,
            },
            m = stream.next() => match m {
                Some(Ok(Message::Text(t))) => on_message(&bridge, &d, &s, t.as_str()),
                Some(Ok(Message::Binary(b))) => on_message(&bridge, &d, &s, &String::from_utf8_lossy(&b)),
                Some(Ok(Message::Close(f))) => { code = f.map_or(1005, |f| u16::from(f.code)); break; }
                Some(Ok(_)) => {}
                _ => break,
            },
        }
    }
    closed(if code == 4009 && d.kind == Kind::Obs { tr!("s.obsBadPwd") } else { unreachable() });
}

fn on_message(bridge: &Weak<Inner>, d: &Arc<Driver>, s: &Value, text: &str) {
    match d.kind {
        Kind::Obs => {
            let Ok(msg) = serde_json::from_str::<Value>(text) else { return };
            match msg.get("op").and_then(Value::as_i64) {
                Some(0) => {
                    let mut dd = json!({ "rpcVersion": 1, "eventSubscriptions": 0 });
                    if let Some(auth) = msg.get("d").and_then(|x| x.get("authentication")).filter(|a| truthy(Some(a))) {
                        if !truthy(s.get("password")) {
                            if let Some(b) = bridge.upgrade() {
                                b.fail(d.id, tr!("s.obsNeedPwd"));
                            }
                            return;
                        }
                        dd["authentication"] = Value::from(obs_auth_string(&to_js_string(s.get("password")), &to_js_string(auth.get("salt")), &to_js_string(auth.get("challenge"))));
                    }
                    let v = msg.get("d").and_then(|x| x.get("obsWebSocketVersion")).filter(|v| truthy(Some(v))).map(|v| to_js_string(Some(v))).unwrap_or_default();

                    *lock(&d.version) = format!("websocket {v}").trim().to_owned();
                    let _ = d.out.send(Message::text(json!({ "op": 1, "d": dd }).to_string()));
                }
                Some(2) => {
                    let v = lock(&d.version).clone();
                    if let Some(b) = bridge.upgrade() {
                        b.connected(d.id, v);
                    }
                }
                Some(7) => {
                    let dd = msg.get("d").cloned().unwrap_or_default();
                    let id = to_js_string(dd.get("requestId"));
                    let Some(p) = lock(&d.pending).remove(&id) else { return };
                    let status = dd.get("requestStatus");
                    let r = if truthy(status.and_then(|s| s.get("result"))) {
                        Ok(dd.get("responseData").filter(|v| truthy(Some(v))).cloned().unwrap_or_else(|| json!({})))
                    } else {
                        let c = status.and_then(|s| s.get("comment")).filter(|c| truthy(Some(c)));
                        Err(c.map_or_else(|| tr!("s.obsRefused"), |c| to_js_string(Some(c))))
                    };
                    let _ = p.send(r);
                }
                _ => {}
            }
        }
        Kind::Streamlabs => {
            // plusieurs réponses peuvent arriver dans un même message, séparées par des retours ligne
            for line in text.split('\n') {
                if jsval::js_trim(line).is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(line) else { continue };
                let Some(id) = msg.get("id").filter(|v| !v.is_null()) else { continue };
                let Some(p) = lock(&d.pending).remove(&to_js_string(Some(id))) else { continue };
                let r = match msg.get("error").filter(|e| truthy(Some(e))) {
                    Some(e) => {
                        let m = e.get("message").filter(|m| truthy(Some(m))).map_or_else(|| tr!("s.slError"), |m| to_js_string(Some(m)));
                        Err(m.replacen("INTERNAL_JSON_RPC_ERROR ", "", 1))
                    }
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = p.send(r);
            }
        }
    }
}

impl StreamBridge {
    pub fn new(get_settings: GetSettings) -> (StreamBridge, UnboundedReceiver<StreamEvent>) {
        let (tx, rx) = unbounded_channel();
        let st = State { driver: None, state: "off", error: String::new(), version: String::new(), sig: String::new(), retry: None, timers: HashMap::new(), away: None };
        (StreamBridge { inner: Arc::new(Inner { get: get_settings, tx, st: Mutex::new(st), ids: AtomicU64::new(0), acting: tokio::sync::Mutex::new(()) }) }, rx)
    }

    pub fn status(&self) -> StreamStatus {
        self.inner.status_of(&lock(&self.inner.st))
    }

    /// Au démarrage et à chaque changement de réglages (`configure` du modèle de l'étape 2).
    pub fn apply(&self) {
        let s = self.inner.obs();
        let g = |k: &str| s.get(k).cloned().unwrap_or(Value::Null);
        let sig = jsval::stringify(&json!([g("enabled"), g("software"), g("host"), g("port"), g("password"), g("slPort"), g("slToken")]));
        let mut st = lock(&self.inner.st);
        if sig == st.sig {
            return;
        }
        st.sig = sig;
        self.inner.disconnect(&mut st);
        if truthy(s.get("enabled")) {
            self.inner.connect(&mut st);
        } else {
            self.inner.set(&mut st, "off", String::new());
        }
    }

    /// Alias de [`apply`](Self::apply) : démarre selon les réglages.
    pub fn start(&self) {
        self.apply();
    }

    pub fn configure(&self) {
        self.apply();
    }

    pub fn stop(&self) {
        let mut st = lock(&self.inner.st);
        st.sig = String::new();
        self.inner.disconnect(&mut st);
    }

    fn ready(&self) -> Result<Arc<Driver>, String> {
        let st = lock(&self.inner.st);
        match &st.driver {
            Some(d) if st.state == "connected" => Ok(d.clone()),
            _ => {
                let n = if self.inner.software() == "streamlabs" { "Streamlabs" } else { "OBS" };
                Err(tr!("s.notConnected", n = n))
            }
        }
    }

    /// `{ current, scenes: [{ name, sources }] }`
    pub async fn list_scenes(&self) -> Result<Value, String> {
        self.ready()?.list_scenes().await
    }

    /// Ajoute un overlay comme source navigateur dans la scène affichée (ou met à jour celle qui existe).
    /// Renvoie `{ scene, created, width, height }`.
    pub async fn add_browser_source(&self, source: &BrowserSource) -> Result<Value, String> {
        self.ready()?.add_browser_source(source).await
    }

    /// Programme `f` dans `ms`, à la place de ce qui était prévu pour cette cible.
    fn later(&self, key: String, ms: u64, f: impl std::future::Future<Output = ()> + Send + 'static) {
        let inner = Arc::downgrade(&self.inner);
        let t = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            let Some(inner) = inner.upgrade() else { return };
            let _turn = inner.acting.lock().await;
            f.await;
        });
        let mut st = lock(&self.inner.st);
        st.timers.retain(|_, t| !t.is_finished());
        if let Some(old) = st.timers.insert(key, t) {
            old.abort();
        }
    }

    /// Annule ce qui était prévu pour cette cible.
    fn cancel(&self, key: &str) {
        if let Some(t) = lock(&self.inner.st).timers.remove(key) {
            t.abort();
        }
    }

    /// Affiche une scène, avec retour à celle de départ après `back` ms. Pendant une scène temporaire, la scène de
    /// départ reste celle d'avant la première action, et le délai repart de la dernière.
    async fn show_scene(&self, d: &Arc<Driver>, scene: Value, back: Option<u64>) -> Result<(), String> {
        const KEY: &str = "scene";
        let cur = d.current_scene().await?;
        // (scène changée à la main entre-temps : c'est elle, la nouvelle scène de départ)
        let away = lock(&self.inner.st).away.clone().filter(|(_, temp)| *temp == cur);
        if away.is_none() && cur == scene {
            return Ok(());
        }
        let home = away.map_or_else(|| cur.clone(), |(home, _)| home);
        if cur != scene {
            d.set_scene(&scene).await?;
        }
        self.cancel(KEY);
        let Some(ms) = back.filter(|_| truthy(Some(&home)) && home != scene) else {
            lock(&self.inner.st).away = None;
            return Ok(());
        };
        lock(&self.inner.st).away = Some((home.clone(), scene.clone()));
        let (d, weak) = (d.clone(), Arc::downgrade(&self.inner));
        self.later(KEY.into(), ms, async move {
            // le streamer a changé de scène lui-même : on ne le ramène pas en arrière
            if d.current_scene().await.map_or(true, |c| c == scene) {
                let _ = d.set_scene(&home).await;
            }
            if let Some(inner) = weak.upgrade() {
                lock(&inner.st).away = None;
            }
        });
        Ok(())
    }

    /// Déclenche l'action configurée pour un événement (`win`, `loss`, `overtime`, `ot_win`, `ot_loss`, `streak`).
    pub async fn trigger(&self, ty: &str) -> bool {
        let s = self.inner.obs();
        let d = {
            let st = lock(&self.inner.st);
            match &st.driver {
                Some(d) if truthy(s.get("enabled")) && st.state == "connected" => d.clone(),
                _ => return false,
            }
        };
        let actions = s.get("actions").cloned().unwrap_or_default();
        let none = |a: Option<&Value>| !truthy(a) || jsval::is_str(a.and_then(|a| a.get("type")), "none");
        let mut a = actions.get(ty);
        // OT gagné / perdu sans action dédiée : on retombe sur victoire / défaite
        if none(a) && (ty == "ot_win" || ty == "ot_loss") {
            a = actions.get(if ty == "ot_win" { "win" } else { "loss" });
        }
        if none(a) {
            return false;
        }
        let a = a.cloned().unwrap_or_default();
        let dur = {
            let n = to_number(a.get("duration"));
            (if n.is_nan() { 0.0 } else { n }).max(0.0) * 1000.0
        };
        let ms = dur as u64;
        let _turn = self.inner.acting.lock().await;
        let res: Result<bool, String> = async {
            let (scene, source) = (a.get("scene").cloned().unwrap_or(Value::Null), a.get("source").cloned().unwrap_or(Value::Null));
            if jsval::is_str(a.get("type"), "scene") && truthy(Some(&scene)) {
                let back = (truthy(a.get("returnBack")) && dur > 0.0).then_some(ms);
                self.show_scene(&d, scene, back).await?;
                return Ok(true);
            }
            if jsval::is_str(a.get("type"), "source") && truthy(Some(&scene)) && truthy(Some(&source)) {
                d.set_source_visible(&scene, &source, true).await?;
                // source déjà affichée par un autre événement : la durée repart de maintenant
                let key = jsval::stringify(&json!([scene, source]));
                self.cancel(&key);
                if dur > 0.0 {
                    let d = d.clone();
                    self.later(key, ms, async move {
                        let _ = d.set_source_visible(&scene, &source, false).await;
                    });
                }
                return Ok(true);
            }
            Ok(false)
        }
        .await;
        match res {
            Ok(b) => b,
            Err(e) => {
                let n = if self.inner.software() == "streamlabs" { "Streamlabs" } else { "OBS" };
                let _ = self.inner.tx.send(StreamEvent::Log(format!("{n} : {e}")));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{Lang, set_thread_lang};
    use tokio::net::TcpListener;
    use tokio_tungstenite::tungstenite::handshake::server::{Request as HsReq, Response as HsRes};
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;

    async fn wait_for(f: impl Fn() -> bool) -> bool {
        for _ in 0..150 {
            if f() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    fn settings(obs: Value) -> Arc<Mutex<Value>> {
        let action = || json!({ "type": "none", "scene": "", "source": "", "duration": 0.15, "returnBack": true });
        let base = json!({ "enabled": true, "software": "obs", "host": "127.0.0.1", "port": 0, "password": "", "slPort": 0, "slToken": "",
            "actions": { "win": action(), "loss": action(), "overtime": action(), "ot_win": action(), "ot_loss": action(), "streak": action() } });
        Arc::new(Mutex::new(json!({ "obs": jsval::spread(&base, &obs) })))
    }

    fn bridge(s: &Arc<Mutex<Value>>) -> (StreamBridge, UnboundedReceiver<StreamEvent>) {
        let s = s.clone();
        StreamBridge::new(Arc::new(move || s.lock().unwrap().clone()))
    }

    // ---- faux OBS (obs-websocket v5)
    #[derive(Default)]
    struct ObsState {
        scene: String,
        inputs: serde_json::Map<String, Value>,
        items: HashMap<String, Vec<(i64, String, bool)>>,
        log: Vec<String>,
    }

    async fn fake_obs(password: &'static str) -> (u16, Arc<Mutex<ObsState>>) {
        let st = Arc::new(Mutex::new(ObsState { scene: "Jeu".into(), ..Default::default() }));
        st.lock().unwrap().items.insert("Jeu".into(), vec![(7, "Cam hype".into(), false)]);
        st.lock().unwrap().items.insert("Victoire".into(), vec![]);
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let state = st.clone();
        tokio::spawn(async move {
            while let Ok((sock, _)) = l.accept().await {
                let state = state.clone();
                tokio::spawn(async move {
                    let cb = |_: &HsReq, mut res: HsRes| {
                        res.headers_mut().insert("Sec-WebSocket-Protocol", "obswebsocket.json".parse().unwrap());
                        Ok(res)
                    };
                    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(sock, cb).await else { return };
                    let auth = if password.is_empty() { Value::Null } else { json!({ "salt": "sel", "challenge": "defi" }) };
                    let mut hello = json!({ "op": 0, "d": { "obsWebSocketVersion": "5.9.9", "rpcVersion": 1 } });
                    if !auth.is_null() {
                        hello["d"]["authentication"] = auth;
                    }
                    ws.send(Message::text(hello.to_string())).await.unwrap();
                    while let Some(Ok(Message::Text(raw))) = ws.next().await {
                        let m: Value = serde_json::from_str(raw.as_str()).unwrap();
                        if m["op"] == 1 {
                            if !password.is_empty() && m["d"]["authentication"] != obs_auth_string(password, "sel", "defi") {
                                let _ = ws.close(Some(CloseFrame { code: 4009u16.into(), reason: "".into() })).await;
                                return;
                            }
                            ws.send(Message::text(json!({ "op": 2, "d": { "negotiatedRpcVersion": 1 } }).to_string())).await.unwrap();
                            continue;
                        }
                        if m["op"] != 6 {
                            continue;
                        }
                        let (t, id, d) = (m["d"]["requestType"].as_str().unwrap().to_owned(), m["d"]["requestId"].clone(), m["d"]["requestData"].clone());
                        let mut ok = true;
                        let data = {
                            let mut s = state.lock().unwrap();
                            s.log.push(t.clone());
                            let scene = d["sceneName"].as_str().unwrap_or("").to_owned();
                            match t.as_str() {
                                "GetCurrentProgramScene" => json!({ "currentProgramSceneName": s.scene }),
                                "SetCurrentProgramScene" => {
                                    s.scene = scene;
                                    json!({})
                                }
                                "GetSceneItemId" => match s.items[&scene].iter().find(|i| i.1 == d["sourceName"].as_str().unwrap()) {
                                    Some(i) => json!({ "sceneItemId": i.0 }),
                                    None => {
                                        ok = false;
                                        json!({})
                                    }
                                },
                                "SetSceneItemEnabled" => {
                                    let it = s.items.get_mut(&scene).unwrap().iter_mut().find(|i| Some(i.0) == d["sceneItemId"].as_i64()).unwrap();
                                    it.2 = d["sceneItemEnabled"].as_bool().unwrap();
                                    json!({})
                                }
                                "GetSceneList" => json!({ "currentProgramSceneName": s.scene, "scenes": [{ "sceneName": "Victoire" }, { "sceneName": "Jeu" }] }),
                                "GetSceneItemList" => json!({ "sceneItems": s.items[&scene].iter().map(|i| json!({ "sourceName": i.1 })).collect::<Vec<_>>() }),
                                "GetVideoSettings" => json!({ "baseWidth": 2560, "baseHeight": 1440 }),
                                "GetInputList" => json!({ "inputs": s.inputs.keys().map(|k| json!({ "inputName": k, "inputKind": "browser_source" })).collect::<Vec<_>>() }),
                                "CreateInput" => {
                                    let name = d["inputName"].as_str().unwrap().to_owned();
                                    s.inputs.insert(name.clone(), d["inputSettings"].clone());
                                    let items = s.items.get_mut(&scene).unwrap();
                                    let n = 100 + items.len() as i64;
                                    items.push((n, name, true));
                                    json!({})
                                }
                                "SetInputSettings" => {
                                    let input = s.inputs.get_mut(d["inputName"].as_str().unwrap()).unwrap();
                                    for (k, v) in d["inputSettings"].as_object().unwrap() {
                                        input[k] = v.clone();
                                    }
                                    json!({})
                                }
                                "CreateSceneItem" => {
                                    let items = s.items.get_mut(&scene).unwrap();
                                    let n = 100 + items.len() as i64;
                                    items.push((n, d["sourceName"].as_str().unwrap().to_owned(), true));
                                    json!({})
                                }
                                _ => json!({}),
                            }
                        };
                        let reply = if ok {
                            json!({ "op": 7, "d": { "requestType": t, "requestId": id, "requestStatus": { "result": true, "code": 100 }, "responseData": data } })
                        } else {
                            json!({ "op": 7, "d": { "requestType": t, "requestId": id, "requestStatus": { "result": false, "code": 600, "comment": "No source was found" } } })
                        };
                        ws.send(Message::text(reply.to_string())).await.unwrap();
                    }
                });
            }
        });
        (port, st)
    }

    // ---- faux Streamlabs Desktop (JSON-RPC)
    #[derive(Default, Debug)]
    struct SlState {
        active: String,
        visible: bool,
        added: Value,
        updated: Value,
    }

    async fn fake_streamlabs(token: &'static str) -> (u16, Arc<Mutex<SlState>>) {
        let st = Arc::new(Mutex::new(SlState { active: "s1".into(), ..Default::default() }));
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let state = st.clone();
        let scenes = json!([{ "_type": "HELPER", "resourceId": "Scene[\"s1\"]", "id": "s1", "name": "Jeu" }, { "_type": "HELPER", "resourceId": "Scene[\"s2\"]", "id": "s2", "name": "Victoire" }]);
        tokio::spawn(async move {
            while let Ok((sock, _)) = l.accept().await {
                let (state, scenes) = (state.clone(), scenes.clone());
                tokio::spawn(async move {
                    let Ok(mut ws) = tokio_tungstenite::accept_async(sock).await else { return };
                    let mut authed = false;
                    while let Some(Ok(Message::Text(raw))) = ws.next().await {
                        for line in raw.as_str().split('\n').filter(|l| !l.is_empty()) {
                            let m: Value = serde_json::from_str(line).unwrap();
                            let (method, res, args) = (m["method"].as_str().unwrap(), m["params"]["resource"].as_str().unwrap(), &m["params"]["args"]);
                            let reply = |r: Value| json!({ "id": m["id"], "jsonrpc": "2.0", "result": r }).to_string();
                            let fail = |e: &str| json!({ "id": m["id"], "jsonrpc": "2.0", "error": { "code": -32603, "message": e } }).to_string();
                            let out = {
                                let mut s = state.lock().unwrap();
                                if method == "auth" {
                                    if args[0] != token {
                                        fail("INTERNAL_JSON_RPC_ERROR Invalid token")
                                    } else {
                                        authed = true;
                                        reply(json!(true))
                                    }
                                } else if !authed {
                                    fail("INTERNAL_JSON_RPC_ERROR Authorization required. Use TcpServerService.auth(token) method")
                                } else {
                                    match (method, res) {
                                        ("getScenes", _) => reply(scenes.clone()),
                                        ("activeSceneId", _) => reply(json!(s.active)),
                                        ("makeSceneActive", _) => {
                                            s.active = args[0].as_str().unwrap().into();
                                            reply(json!(true))
                                        }
                                        ("getItems", r) => reply(if r == "Scene[\"s1\"]" {
                                            json!([{ "_type": "HELPER", "resourceId": "SceneItem[\"s1\",\"i1\",\"src1\"]", "sceneItemId": "i1", "sourceId": "src1", "name": "Cam hype", "visible": s.visible }])
                                        } else {
                                            json!([])
                                        }),
                                        ("createAndAddSource", "Scene[\"s1\"]") => {
                                            s.added = json!({ "name": args[0], "type": args[1], "settings": args[2] });
                                            reply(json!({ "sceneItemId": "i2", "sourceId": "src2", "name": args[0] }))
                                        }
                                        ("updateSettings", "Source[\"src1\"]") => {
                                            s.updated = args[0].clone();
                                            reply(Value::Null)
                                        }
                                        ("setVisibility", "SceneItem[\"s1\",\"i1\",\"src1\"]") => {
                                            s.visible = args[0].as_bool().unwrap();
                                            reply(Value::Null)
                                        }
                                        _ => fail("méthode inconnue"),
                                    }
                                }
                            };
                            ws.send(Message::text(out)).await.unwrap();
                        }
                    }
                });
            }
        });
        (port, st)
    }

    fn set_action(s: &Arc<Mutex<Value>>, ty: &str, a: Value) {
        s.lock().unwrap()["obs"]["actions"][ty] = a;
    }

    #[test]
    fn empreinte_d_identification_obs() {
        // exemple de la documentation d.obs-websocket, vérifié avec le crypto de Node
        assert_ne!(obs_auth_string("secret", "sel", "defi"), obs_auth_string("faux", "sel", "defi"));
        assert_eq!(
            obs_auth_string("supersecretpassword", "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=", "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY="),
            "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4="
        );
    }

    #[tokio::test]
    async fn obs_mot_de_passe_source_puis_scene_avec_retour() {
        set_thread_lang(Some(Lang::En));
        let (port, fake) = fake_obs("secret").await;
        let s = settings(json!({ "port": port, "password": "secret" }));
        set_action(&s, "overtime", json!({ "type": "source", "scene": "Jeu", "source": "Cam hype", "duration": 0.15, "returnBack": true }));
        set_action(&s, "win", json!({ "type": "scene", "scene": "Victoire", "source": "", "duration": 0.15, "returnBack": true }));
        let (b, _rx) = bridge(&s);
        b.apply();
        assert!(wait_for(|| b.status().state == "connected").await, "{:?}", b.status());
        assert_eq!(b.status().name, "OBS");
        assert_eq!(b.status().version, "websocket 5.9.9");
        assert!(b.trigger("overtime").await);
        assert!(fake.lock().unwrap().items["Jeu"][0].2);
        assert!(wait_for(|| !fake.lock().unwrap().items["Jeu"][0].2).await, "source masquée après la durée");
        assert!(b.trigger("ot_win").await, "OT gagné sans action -> action de victoire");
        assert_eq!(fake.lock().unwrap().scene, "Victoire");
        assert!(wait_for(|| fake.lock().unwrap().scene == "Jeu").await, "retour à la scène précédente");
        let list = b.list_scenes().await.unwrap();
        let names: Vec<&str> = list["scenes"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Jeu", "Victoire"]);
        b.stop();
    }

    #[tokio::test]
    async fn actions_rapprochees_reviennent_a_la_bonne_scene() {
        set_thread_lang(Some(Lang::En));
        let (port, fake) = fake_obs("").await;
        fake.lock().unwrap().items.insert("Overtime".into(), vec![]);
        let s = settings(json!({ "port": port }));
        let scene = |n: &str| json!({ "type": "scene", "scene": n, "source": "", "duration": 0.4, "returnBack": true });
        set_action(&s, "overtime", scene("Overtime"));
        set_action(&s, "win", scene("Victoire"));
        set_action(&s, "streak", json!({ "type": "source", "scene": "Jeu", "source": "Cam hype", "duration": 0.4, "returnBack": true }));
        let (b, _rx) = bridge(&s);
        b.apply();
        assert!(wait_for(|| b.status().state == "connected").await);
        let now = || fake.lock().unwrap().scene.clone();
        // victoire pendant la scène d'overtime : retour à la scène de jeu, une seule fois, après la dernière action
        assert!(b.trigger("overtime").await);
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(b.trigger("win").await);
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert_eq!(now(), "Victoire", "le retour de l'overtime ne coupe pas la victoire");
        assert!(wait_for(|| now() == "Jeu").await);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(now(), "Jeu");
        // scène changée à la main pendant l'action : on n'y touche plus
        assert!(b.trigger("win").await);
        fake.lock().unwrap().scene = "Pause".into();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(now(), "Pause");
        // source réaffichée avant d'être masquée : la durée repart
        let visible = || fake.lock().unwrap().items["Jeu"][0].2;
        assert!(b.trigger("streak").await);
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(b.trigger("streak").await);
        tokio::time::sleep(Duration::from_millis(250)).await;
        assert!(visible());
        assert!(wait_for(|| !visible()).await);
        b.stop();
    }

    #[tokio::test]
    async fn obs_mauvais_mot_de_passe() {
        set_thread_lang(Some(Lang::En));
        let (port, _) = fake_obs("secret").await;
        let (b, _rx) = bridge(&settings(json!({ "port": port, "password": "faux" })));
        b.apply();
        assert!(wait_for(|| b.status().state == "error").await);
        assert!(b.status().error.to_lowercase().contains("password"), "{}", b.status().error);
        b.stop();
    }

    #[tokio::test]
    async fn streamlabs_jeton_source_et_scene() {
        set_thread_lang(Some(Lang::En));
        let (port, fake) = fake_streamlabs("jeton-123").await;
        let s = settings(json!({ "software": "streamlabs", "slPort": port, "slToken": "jeton-123" }));
        set_action(&s, "overtime", json!({ "type": "source", "scene": "Jeu", "source": "Cam hype", "duration": 0.15, "returnBack": true }));
        set_action(&s, "win", json!({ "type": "scene", "scene": "Victoire", "source": "", "duration": 0.15, "returnBack": true }));
        let (b, mut rx) = bridge(&s);
        b.apply();
        assert!(wait_for(|| b.status().state == "connected").await, "{:?}", b.status());
        assert_eq!(b.status().name, "Streamlabs");
        assert!(b.trigger("overtime").await);
        assert!(fake.lock().unwrap().visible);
        assert!(wait_for(|| !fake.lock().unwrap().visible).await, "source masquée après la durée");
        assert!(b.trigger("win").await);
        assert_eq!(fake.lock().unwrap().active, "s2");
        assert!(wait_for(|| fake.lock().unwrap().active == "s1").await, "retour à la scène précédente");
        let list = b.list_scenes().await.unwrap();
        assert_eq!(list["current"], "Jeu");
        let sc: Vec<String> = list["scenes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| format!("{}:{}", x["name"].as_str().unwrap(), x["sources"].as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect::<Vec<_>>().join("+")))
            .collect();
        assert_eq!(sc, ["Jeu:Cam hype", "Victoire:"]);
        // l'état est aussi annoncé sur le canal
        let mut states = vec![];
        while let Ok(StreamEvent::Status(st)) = rx.try_recv() {
            states.push(st.state);
        }
        assert_eq!(states, ["connecting", "connected"]);
        b.stop();
    }

    #[tokio::test]
    async fn streamlabs_jeton_refuse() {
        set_thread_lang(Some(Lang::En));
        let (port, _) = fake_streamlabs("bon").await;
        let (b, _rx) = bridge(&settings(json!({ "software": "streamlabs", "slPort": port, "slToken": "mauvais" })));
        b.apply();
        assert!(wait_for(|| b.status().state == "error").await);
        assert_eq!(b.status().error, "Streamlabs token rejected");
        b.stop();
    }

    #[tokio::test]
    async fn streamlabs_source_introuvable_signalee_dans_le_journal() {
        set_thread_lang(Some(Lang::En));
        let (port, _) = fake_streamlabs("t").await;
        let s = settings(json!({ "software": "streamlabs", "slPort": port, "slToken": "t" }));
        set_action(&s, "loss", json!({ "type": "source", "scene": "Jeu", "source": "Inexistante", "duration": 1, "returnBack": true }));
        let (b, mut rx) = bridge(&s);
        b.apply();
        assert!(wait_for(|| b.status().state == "connected").await);
        assert!(!b.trigger("loss").await);
        let mut logs = vec![];
        while let Ok(e) = rx.try_recv() {
            if let StreamEvent::Log(l) = e {
                logs.push(l);
            }
        }
        assert!(logs[0].contains("Source “Inexistante” not found"), "{logs:?}");
        b.stop();
    }

    #[tokio::test]
    async fn obs_ajouter_un_overlay_puis_le_mettre_a_jour_sans_doublon() {
        set_thread_lang(Some(Lang::En));
        let (port, fake) = fake_obs("").await;
        let (b, _rx) = bridge(&settings(json!({ "port": port })));
        b.apply();
        assert!(wait_for(|| b.status().state == "connected").await);
        let src = BrowserSource { name: "RL-UI Counter".into(), url: "http://127.0.0.1:5757/overlay/counter".into(), width: 1000.0, height: 220.0, ..Default::default() };
        let r1 = b.add_browser_source(&src).await.unwrap();
        assert_eq!(r1, json!({ "scene": "Jeu", "created": true, "width": 1000, "height": 220 }));
        assert_eq!(fake.lock().unwrap().inputs["RL-UI Counter"], json!({ "url": src.url, "width": 1000, "height": 220, "reroute_audio": false }));
        assert!(fake.lock().unwrap().items["Jeu"].iter().any(|i| i.1 == "RL-UI Counter"));
        // la même source dans une autre scène : adresse mise à jour, posée dans la scène affichée, pas recréée
        fake.lock().unwrap().scene = "Victoire".into();
        let r2 = b.add_browser_source(&BrowserSource { url: "http://127.0.0.1:5999/overlay/counter".into(), ..src.clone() }).await.unwrap();
        assert_eq!(r2["created"], false);
        {
            let f = fake.lock().unwrap();
            assert_eq!(f.inputs["RL-UI Counter"]["url"], "http://127.0.0.1:5999/overlay/counter");
            assert_eq!(f.items["Victoire"].iter().filter(|i| i.1 == "RL-UI Counter").count(), 1);
            assert_eq!(f.log.iter().filter(|t| *t == "CreateInput").count(), 1);
        }
        // alertes : taille du canevas d'OBS, son renvoyé vers OBS
        let r3 = b
            .add_browser_source(&BrowserSource { name: "RL-UI Alerts".into(), url: "http://127.0.0.1:5757/overlay/alerts".into(), width: 1920.0, height: 1080.0, audio: true, canvas: true })
            .await
            .unwrap();
        assert_eq!([&r3["width"], &r3["height"]], [&json!(2560), &json!(1440)]);
        assert_eq!(fake.lock().unwrap().inputs["RL-UI Alerts"]["reroute_audio"], true);
        b.stop();
    }

    #[tokio::test]
    async fn streamlabs_ajouter_un_overlay_ou_mettre_a_jour() {
        set_thread_lang(Some(Lang::En));
        let (port, fake) = fake_streamlabs("t").await;
        let (b, _rx) = bridge(&settings(json!({ "software": "streamlabs", "slPort": port, "slToken": "t" })));
        b.apply();
        assert!(wait_for(|| b.status().state == "connected").await);
        let r = b
            .add_browser_source(&BrowserSource { name: "RL-UI Counter".into(), url: "http://127.0.0.1:5757/overlay/counter".into(), width: 1000.0, height: 220.0, ..Default::default() })
            .await
            .unwrap();
        assert_eq!(r["created"], true);
        assert_eq!(
            fake.lock().unwrap().added,
            json!({ "name": "RL-UI Counter", "type": "browser_source", "settings": { "url": "http://127.0.0.1:5757/overlay/counter", "width": 1000, "height": 220 } })
        );
        let r2 = b.add_browser_source(&BrowserSource { name: "Cam hype".into(), url: "http://x/".into(), width: 10.0, height: 10.0, ..Default::default() }).await.unwrap();
        assert_eq!(r2["created"], false);
        assert_eq!(fake.lock().unwrap().updated, json!({ "url": "http://x/", "width": 10, "height": 10 }));
        b.stop();
    }

    #[tokio::test]
    async fn sans_logiciel_connecte_erreur_claire() {
        set_thread_lang(Some(Lang::En));
        let (b, _rx) = bridge(&settings(json!({ "enabled": false })));
        b.apply();
        assert_eq!(b.status().state, "off");
        let e = b.add_browser_source(&BrowserSource { name: "x".into(), url: "http://x/".into(), width: 1.0, height: 1.0, ..Default::default() }).await.unwrap_err();
        assert!(e.contains("OBS"), "{e}");
    }

    #[tokio::test]
    async fn injoignable_puis_nouvel_essai() {
        set_thread_lang(Some(Lang::En));
        // port libre : rien n'y écoute
        let port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let (b, _rx) = bridge(&settings(json!({ "port": port })));
        b.apply();
        assert!(wait_for(|| b.status().state == "error").await);
        assert!(!b.status().error.is_empty());
        assert!(lock(&b.inner.st).retry.is_some(), "nouvel essai programmé");
        b.stop();
        assert!(lock(&b.inner.st).retry.is_none());
    }
}
