//! Client de la Stats API officielle de Rocket League, TCP + WebSocket (port de `core/statsApiClient.js`).
//!
//! Le jeu écoute en TCP (`Port`, 49123 par défaut : JSON concaténés) et en WebSocket (`WebPort`, 49124).
//! En mode `auto` on tente les deux en parallèle : le premier qui envoie un message valide devient le
//! transport actif, l'autre est fermé (sinon chaque événement arriverait deux fois).
//!
//! Le client tourne dans le runtime tokio de l'application (il n'en crée pas) ; ses méthodes peuvent
//! être appelées depuis n'importe quel fil. Les événements arrivent sur le canal rendu par
//! [`StatsApiClient::new`].

use crate::json_framer::{Envelope, JsonFramer, decode_envelope};
use crate::util::now_ms;
use futures_util::StreamExt;
use serde::Serialize;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};
use tokio_tungstenite::tungstenite::Message;

/// Délais du client (ceux de la v2 ; plus courts dans les tests).
#[derive(Clone, Copy, Debug)]
struct Timing {
    /// Nouvelle tentative de connexion d'un transport.
    retry: Duration,
    /// Sans message depuis ce délai, l'état repasse de `live` à `waiting`.
    live_timeout: Duration,
    /// Contrôle périodique de l'état.
    tick: Duration,
    /// Poignée de main WebSocket.
    handshake: Duration,
}

const TIMING: Timing = Timing {
    retry: Duration::from_millis(2000),
    live_timeout: Duration::from_millis(6000),
    tick: Duration::from_millis(1000),
    handshake: Duration::from_millis(4000),
};

/// Keep-alive TCP (`setKeepAlive(true, 5000)` en v2).
const KEEPALIVE: Duration = Duration::from_millis(5000);
/// Taille des lectures TCP.
const READ_BUF: usize = 64 * 1024;

/// Transport de la Stats API.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Tcp,
    Ws,
}

impl Transport {
    /// Dans l'ordre de la v2 (`connected` liste toujours `tcp` avant `ws`).
    pub const ALL: [Transport; 2] = [Transport::Tcp, Transport::Ws];

    pub fn as_str(self) -> &'static str {
        match self {
            Transport::Tcp => "tcp",
            Transport::Ws => "ws",
        }
    }

    fn idx(self) -> usize {
        self as usize
    }
}

/// État de la liaison avec le jeu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ApiState {
    /// Client arrêté.
    Off,
    /// Aucune connexion ouverte.
    Offline,
    /// Connecté, mais pas de message depuis plus de 6 s (ou jamais).
    Waiting,
    /// Messages reçus il y a moins de 6 s.
    Live,
}

/// Réglages de connexion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsApiOpts {
    pub host: String,
    /// Port TCP du jeu (`Port`) ; 0 = transport désactivé.
    pub tcp_port: u16,
    /// Port WebSocket du jeu (`WebPort`) ; 0 = transport désactivé.
    pub web_port: u16,
    /// `auto` (les deux), `tcp` ou `ws` ; toute autre valeur n'ouvre aucun transport, comme la v2.
    pub transport: String,
}

impl Default for StatsApiOpts {
    fn default() -> Self {
        StatsApiOpts { host: "127.0.0.1".into(), tcp_port: 49123, web_port: 49124, transport: "auto".into() }
    }
}

/// État du client, écrit comme le `status` de la v2.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatsApiStatus {
    pub state: ApiState,
    /// Transport actif (celui qui a envoyé le premier message valide).
    pub transport: Option<Transport>,
    /// Transports connectés.
    pub connected: Vec<Transport>,
    /// Heure du dernier message (ms, 0 = jamais).
    pub last_message_at: i64,
    pub messages: u64,
    pub host: String,
    pub tcp_port: u16,
    pub web_port: u16,
    pub transport_mode: String,
}

/// Événements du client (`message`, `connected`, `disconnected`, `status` de la v2).
#[derive(Clone, Debug, PartialEq)]
pub enum StatsApiEvent {
    Message(Envelope),
    /// Premier message valide reçu sur ce transport : il devient actif.
    Connected(Transport),
    /// Le transport actif s'est fermé (tous les transports sont rouverts).
    Disconnected(Transport),
    /// L'état a changé (état, transport actif ou transports connectés).
    Status(StatsApiStatus),
}

/// Connexion en cours sur un transport (candidat).
struct Cand {
    id: u64,
    connected: bool,
    task: JoinHandle<()>,
}

/// Minuterie annulable (`setTimeout` / `setInterval`) : une minuterie annulée ne se déclenche jamais.
struct Timer {
    id: u64,
    task: JoinHandle<()>,
}

/// Signature dédupliquant les événements `status` (`état|transport|connectés` en v2).
type Signature = (ApiState, Option<Transport>, Vec<Transport>);

struct Inner {
    me: Weak<Mutex<Inner>>,
    rt: Handle,
    timing: Timing,
    tx: UnboundedSender<StatsApiEvent>,
    opts: StatsApiOpts,
    running: bool,
    cands: [Option<Cand>; 2],
    active: Option<Transport>,
    last_message_at: i64,
    /// Horloge monotone du dernier message (état `live`).
    last_message: Option<Instant>,
    messages: u64,
    last_state: Option<ApiState>,
    sig: Option<Signature>,
    timers: [Option<Timer>; 2],
    tick: Option<Timer>,
    next_id: u64,
}

fn lock(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Exécute `f` sur l'état du client s'il existe encore.
fn with_inner<R>(weak: &Weak<Mutex<Inner>>, f: impl FnOnce(&mut Inner) -> R) -> Option<R> {
    let inner = weak.upgrade()?;
    let mut g = lock(&inner);
    Some(f(&mut g))
}

/// Client de la Stats API.
pub struct StatsApiClient {
    inner: Arc<Mutex<Inner>>,
}

impl StatsApiClient {
    /// À créer depuis le runtime tokio de l'application (sinon : [`with_runtime`](Self::with_runtime)).
    pub fn new(opts: StatsApiOpts) -> (Self, UnboundedReceiver<StatsApiEvent>) {
        Self::with_runtime(Handle::current(), opts)
    }

    pub fn with_runtime(rt: Handle, opts: StatsApiOpts) -> (Self, UnboundedReceiver<StatsApiEvent>) {
        Self::build(rt, opts, TIMING)
    }

    fn build(rt: Handle, opts: StatsApiOpts, timing: Timing) -> (Self, UnboundedReceiver<StatsApiEvent>) {
        let (tx, rx) = unbounded_channel();
        let inner = Arc::new_cyclic(|me| {
            Mutex::new(Inner {
                me: me.clone(),
                rt,
                timing,
                tx,
                opts,
                running: false,
                cands: [None, None],
                active: None,
                last_message_at: 0,
                last_message: None,
                messages: 0,
                last_state: None,
                sig: None,
                timers: [None, None],
                tick: None,
                next_id: 0,
            })
        });
        (StatsApiClient { inner }, rx)
    }

    /// Ouvre les transports et suit l'état (sans effet si déjà lancé).
    pub fn start(&self) {
        lock(&self.inner).start();
    }

    /// Ferme tout ; l'état passe à `off`.
    pub fn stop(&self) {
        lock(&self.inner).stop();
    }

    /// Nouveaux réglages ; relance seulement si l'hôte, un port ou le transport change pendant que le client tourne.
    pub fn configure(&self, opts: StatsApiOpts) {
        lock(&self.inner).configure(opts);
    }

    pub fn status(&self) -> StatsApiStatus {
        lock(&self.inner).status()
    }

    pub fn opts(&self) -> StatsApiOpts {
        lock(&self.inner).opts.clone()
    }

    pub fn is_running(&self) -> bool {
        lock(&self.inner).running
    }
}

impl Drop for StatsApiClient {
    fn drop(&mut self) {
        lock(&self.inner).halt();
    }
}

impl Inner {
    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn emit(&self, ev: StatsApiEvent) {
        let _ = self.tx.send(ev);
    }

    fn status(&self) -> StatsApiStatus {
        let connected: Vec<Transport> =
            Transport::ALL.into_iter().filter(|k| self.cands[k.idx()].as_ref().is_some_and(|c| c.connected)).collect();
        let state = if !self.running {
            ApiState::Off
        } else if self.active.is_some() && self.last_message.is_some_and(|t| t.elapsed() < self.timing.live_timeout) {
            ApiState::Live
        } else if !connected.is_empty() {
            ApiState::Waiting
        } else {
            ApiState::Offline
        };
        StatsApiStatus {
            state,
            transport: self.active,
            connected,
            last_message_at: self.last_message_at,
            messages: self.messages,
            host: self.opts.host.clone(),
            tcp_port: self.opts.tcp_port,
            web_port: self.opts.web_port,
            transport_mode: self.opts.transport.clone(),
        }
    }

    fn start(&mut self) {
        if self.running {
            return;
        }
        self.running = true;
        self.open_all();
        let (id, weak, period) = (self.new_id(), self.me.clone(), self.timing.tick);
        let task = self.rt.spawn(async move {
            let mut every = tokio::time::interval_at(Instant::now() + period, period);
            every.set_missed_tick_behavior(MissedTickBehavior::Skip);
            loop {
                every.tick().await;
                let alive = with_inner(&weak, |i| {
                    let current = i.tick.as_ref().is_some_and(|t| t.id == id);
                    if current {
                        i.emit_status();
                    }
                    current
                });
                if alive != Some(true) {
                    break;
                }
            }
        });
        self.tick = Some(Timer { id, task });
        self.emit_status();
    }

    /// Annule minuteries et connexions, sans rien émettre.
    fn halt(&mut self) {
        self.running = false;
        if let Some(t) = self.tick.take() {
            t.task.abort();
        }
        for t in &mut self.timers {
            if let Some(t) = t.take() {
                t.task.abort();
            }
        }
        for k in Transport::ALL {
            self.close(k);
        }
        self.active = None;
    }

    fn stop(&mut self) {
        self.halt();
        self.emit_status();
    }

    fn configure(&mut self, opts: StatsApiOpts) {
        // (hôte, ports et transport : tous les réglages comptent)
        let changed = opts != self.opts;
        self.opts = opts;
        if changed && self.running {
            self.stop();
            self.start();
        }
    }

    fn wants(&self, kind: Transport) -> bool {
        let t = self.opts.transport.as_str();
        match kind {
            Transport::Tcp => (t == "auto" || t == "tcp") && self.opts.tcp_port > 0,
            Transport::Ws => (t == "auto" || t == "ws") && self.opts.web_port > 0,
        }
    }

    fn open_all(&mut self) {
        for k in Transport::ALL {
            if self.wants(k) {
                self.open(k);
            }
        }
    }

    /// Nouvelle tentative de `kind` dans 2 s (une seule minuterie par transport).
    fn schedule(&mut self, kind: Transport) {
        if !self.running || self.timers[kind.idx()].is_some() {
            return;
        }
        let (id, weak, delay) = (self.new_id(), self.me.clone(), self.timing.retry);
        let task = self.rt.spawn(async move {
            tokio::time::sleep(delay).await;
            with_inner(&weak, |i| i.on_retry(kind, id));
        });
        self.timers[kind.idx()] = Some(Timer { id, task });
    }

    fn on_retry(&mut self, kind: Transport, id: u64) {
        if !self.timers[kind.idx()].as_ref().is_some_and(|t| t.id == id) {
            return; // minuterie annulée
        }
        self.timers[kind.idx()] = None;
        if !self.running || self.active.is_some_and(|a| a != kind) {
            return;
        }
        self.open(kind);
    }

    fn open(&mut self, kind: Transport) {
        if self.cands[kind.idx()].is_some() {
            return;
        }
        let (id, weak, host, handshake) = (self.new_id(), self.me.clone(), self.opts.host.clone(), self.timing.handshake);
        let port = match kind {
            Transport::Tcp => self.opts.tcp_port,
            Transport::Ws => self.opts.web_port,
        };
        let task = self.rt.spawn(async move {
            match kind {
                Transport::Tcp => run_tcp(&weak, id, &host, port).await,
                Transport::Ws => run_ws(&weak, id, &host, port, handshake).await,
            }
            with_inner(&weak, |i| i.on_close(kind, id));
        });
        self.cands[kind.idx()] = Some(Cand { id, connected: false, task });
    }

    /// Ferme un candidat sans nouvelle tentative (sa fin de connexion est ignorée).
    fn close(&mut self, kind: Transport) {
        if let Some(c) = self.cands[kind.idx()].take() {
            c.task.abort();
        }
    }

    /// Le candidat `id` est-il toujours celui de `kind` (pas fermé entre-temps) ?
    fn is_current(&self, kind: Transport, id: u64) -> bool {
        self.cands[kind.idx()].as_ref().is_some_and(|c| c.id == id)
    }

    fn on_connected(&mut self, kind: Transport, id: u64) {
        if let Some(c) = self.cands[kind.idx()].as_mut().filter(|c| c.id == id) {
            c.connected = true;
            self.emit_status();
        }
    }

    fn on_close(&mut self, kind: Transport, id: u64) {
        if !self.is_current(kind, id) {
            return;
        }
        self.cands[kind.idx()] = None;
        if self.active == Some(kind) {
            self.active = None;
            self.emit(StatsApiEvent::Disconnected(kind));
            self.open_all();
        }
        self.schedule(kind);
        self.emit_status();
    }

    fn on_message(&mut self, kind: Transport, id: u64, env: Envelope) {
        // (un candidat fermé ne délivre plus rien, comme un socket détruit en Node)
        if !self.is_current(kind, id) {
            return;
        }
        match self.active {
            None => {
                self.active = Some(kind);
                // on garde un seul transport pour ne pas recevoir chaque événement en double
                for other in Transport::ALL {
                    if other != kind {
                        self.close(other);
                    }
                }
                self.emit(StatsApiEvent::Connected(kind));
            }
            Some(a) if a != kind => return,
            Some(_) => {}
        }
        self.last_message_at = now_ms();
        self.last_message = Some(Instant::now());
        self.messages += 1;
        self.emit(StatsApiEvent::Message(env));
        if self.messages == 1 || self.last_state != Some(ApiState::Live) {
            self.emit_status();
        }
    }

    fn emit_status(&mut self) {
        let st = self.status();
        let sig = (st.state, st.transport, st.connected.clone());
        if self.sig.as_ref() != Some(&sig) {
            self.sig = Some(sig);
            self.last_state = Some(st.state);
            self.emit(StatsApiEvent::Status(st));
        }
    }
}

/// Découpe un paquet en messages et les remet au client ; `false` si le client n'existe plus.
fn deliver(weak: &Weak<Mutex<Inner>>, kind: Transport, id: u64, framer: &mut JsonFramer, chunk: &[u8]) -> bool {
    let envs: Vec<Envelope> = framer.push(chunk).iter().filter_map(|raw| decode_envelope(raw)).collect();
    if envs.is_empty() {
        return weak.strong_count() > 0;
    }
    with_inner(weak, |i| {
        for env in envs {
            i.on_message(kind, id, env);
        }
    })
    .is_some()
}

/// Connexion TCP : objets JSON concaténés.
async fn run_tcp(weak: &Weak<Mutex<Inner>>, id: u64, host: &str, port: u16) {
    let Ok(mut sock) = TcpStream::connect((host, port)).await else { return };
    let _ = sock.set_nodelay(true);
    let _ = socket2::SockRef::from(&sock).set_tcp_keepalive(&socket2::TcpKeepalive::new().with_time(KEEPALIVE));
    if with_inner(weak, |i| i.on_connected(Transport::Tcp, id)).is_none() {
        return;
    }
    let mut framer = JsonFramer::new();
    let mut buf = vec![0u8; READ_BUF];
    loop {
        match sock.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if !deliver(weak, Transport::Tcp, id, &mut framer, &buf[..n]) {
                    break;
                }
            }
        }
    }
}

/// Connexion WebSocket (sans compression) : trames texte ou binaires, passées elles aussi au découpeur.
async fn run_ws(weak: &Weak<Mutex<Inner>>, id: u64, host: &str, port: u16, handshake: Duration) {
    let url = format!("ws://{host}:{port}");
    let conn = tokio::time::timeout(handshake, tokio_tungstenite::connect_async_with_config(url, None, true)).await;
    let Ok(Ok((mut ws, _))) = conn else { return };
    if with_inner(weak, |i| i.on_connected(Transport::Ws, id)).is_none() {
        return;
    }
    let mut framer = JsonFramer::new();
    while let Some(msg) = ws.next().await {
        let alive = match msg {
            Ok(Message::Text(t)) => deliver(weak, Transport::Ws, id, &mut framer, t.as_bytes()),
            Ok(Message::Binary(b)) => deliver(weak, Transport::Ws, id, &mut framer, &b),
            Ok(_) => true,
            Err(_) => false,
        };
        if !alive {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::SinkExt;
    use serde_json::json;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;
    use tokio::sync::mpsc::error::TryRecvError;
    use tokio_tungstenite::WebSocketStream;

    const FAST: Timing = Timing {
        retry: Duration::from_millis(200),
        live_timeout: Duration::from_millis(600),
        tick: Duration::from_millis(100),
        handshake: Duration::from_millis(800),
    };
    const WAIT: Duration = Duration::from_secs(5);
    /// Ports du jeu et de la v2 : jamais utilisés par les tests.
    const RESERVED: [u16; 3] = [5757, 49123, 49124];

    /// Écoute sur 127.0.0.1, port éphémère (jamais un port réservé).
    async fn bind_local() -> TcpListener {
        loop {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            if !RESERVED.contains(&l.local_addr().unwrap().port()) {
                return l;
            }
        }
    }

    fn port(l: &TcpListener) -> u16 {
        l.local_addr().unwrap().port()
    }

    fn opts(tcp_port: u16, web_port: u16, transport: &str) -> StatsApiOpts {
        StatsApiOpts { host: "127.0.0.1".into(), tcp_port, web_port, transport: transport.into() }
    }

    fn client(o: StatsApiOpts) -> (StatsApiClient, UnboundedReceiver<StatsApiEvent>) {
        StatsApiClient::build(Handle::current(), o, FAST)
    }

    /// Attend un événement vérifiant `f` ; renvoie ceux reçus avant (et lui en dernier).
    async fn wait_for(rx: &mut UnboundedReceiver<StatsApiEvent>, what: &str, f: impl Fn(&StatsApiEvent) -> bool) -> Vec<StatsApiEvent> {
        let mut seen = Vec::new();
        let r = tokio::time::timeout(WAIT, async {
            while let Some(ev) = rx.recv().await {
                let hit = f(&ev);
                seen.push(ev);
                if hit {
                    return true;
                }
            }
            false
        })
        .await;
        assert_eq!(r, Ok(true), "attendu : {what} ; reçu : {seen:#?}");
        seen
    }

    fn is_status(ev: &StatsApiEvent, state: ApiState, transport: Option<Transport>, connected: &[Transport]) -> bool {
        matches!(ev, StatsApiEvent::Status(s) if s.state == state && s.transport == transport && s.connected == connected)
    }

    fn msg_event(ev: &StatsApiEvent) -> Option<&str> {
        match ev {
            StatsApiEvent::Message(e) => Some(e.event.as_str()),
            _ => None,
        }
    }

    async fn accept_ws(l: &TcpListener) -> WebSocketStream<TcpStream> {
        let (s, _) = tokio::time::timeout(WAIT, l.accept()).await.expect("connexion WebSocket attendue").unwrap();
        tokio_tungstenite::accept_async(s).await.unwrap()
    }

    async fn accept_tcp(l: &TcpListener) -> TcpStream {
        tokio::time::timeout(WAIT, l.accept()).await.expect("connexion TCP attendue").unwrap().0
    }

    /// La connexion a-t-elle été fermée par le client ?
    async fn tcp_closed(s: &mut TcpStream) -> bool {
        let mut b = [0u8; 16];
        matches!(tokio::time::timeout(WAIT, s.read(&mut b)).await, Ok(Ok(0) | Err(_)))
    }

    #[test]
    fn etat_ecrit_comme_la_v2() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let (c, _rx) = StatsApiClient::with_runtime(rt.handle().clone(), StatsApiOpts::default());
        assert_eq!(
            serde_json::to_value(c.status()).unwrap(),
            json!({
                "state": "off", "transport": null, "connected": [], "lastMessageAt": 0, "messages": 0,
                "host": "127.0.0.1", "tcpPort": 49123, "webPort": 49124, "transportMode": "auto"
            })
        );
        let st = StatsApiStatus { state: ApiState::Live, transport: Some(Transport::Ws), connected: vec![Transport::Tcp, Transport::Ws], ..c.status() };
        let v = serde_json::to_value(st).unwrap();
        assert_eq!((v["state"].clone(), v["transport"].clone(), v["connected"].clone()), (json!("live"), json!("ws"), json!(["tcp", "ws"])));
        assert!(!c.is_running());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn auto_premier_transport_qui_parle_puis_reconnexion() {
        let tcp_l = bind_local().await;
        let ws_l = bind_local().await;
        let (c, mut rx) = client(opts(port(&tcp_l), port(&ws_l), "auto"));
        c.start();
        c.start(); // sans effet
        wait_for(&mut rx, "offline", |e| is_status(e, ApiState::Offline, None, &[])).await;
        let mut tcp = accept_tcp(&tcp_l).await;
        let mut ws = accept_ws(&ws_l).await;
        wait_for(&mut rx, "waiting tcp+ws", |e| is_status(e, ApiState::Waiting, None, &[Transport::Tcp, Transport::Ws])).await;

        // le WebSocket parle en premier : il devient actif, la connexion TCP est fermée
        ws.send(Message::text(r#"{"Event":"A","Data":"{\"src\":\"ws\"}"}"#)).await.unwrap();
        let seen = wait_for(&mut rx, "message A", |e| msg_event(e) == Some("A")).await;
        assert!(seen.contains(&StatsApiEvent::Connected(Transport::Ws)), "{seen:?}");
        let Some(StatsApiEvent::Message(env)) = seen.last() else { unreachable!() };
        assert_eq!(env.data, json!({ "src": "ws" }));
        wait_for(&mut rx, "live ws", |e| is_status(e, ApiState::Live, Some(Transport::Ws), &[Transport::Ws])).await;
        assert!(tcp_closed(&mut tcp).await, "le transport TCP doit être fermé");
        let _ = tcp.write_all(br#"{"Event":"IGNORE","Data":{}}"#).await;

        // un objet JSON coupé entre deux trames binaires
        ws.send(Message::binary(br#"{"Event":"B","Da"#.to_vec())).await.unwrap();
        ws.send(Message::binary(br#"ta":{"n":2}}"#.to_vec())).await.unwrap();
        let seen = wait_for(&mut rx, "message B", |e| msg_event(e) == Some("B")).await;
        assert!(!seen.iter().any(|e| msg_event(e) == Some("IGNORE")));
        assert_eq!(c.status().messages, 2);
        assert!(c.status().last_message_at > 0);

        // plus de message : retour à « waiting » (le transport reste actif)
        wait_for(&mut rx, "waiting ws", |e| is_status(e, ApiState::Waiting, Some(Transport::Ws), &[Transport::Ws])).await;

        // le jeu ferme : déconnexion annoncée, les deux transports sont rouverts
        ws.close(None).await.unwrap();
        drop(ws);
        wait_for(&mut rx, "déconnexion ws", |e| *e == StatsApiEvent::Disconnected(Transport::Ws)).await;
        let mut tcp2 = accept_tcp(&tcp_l).await;
        let mut ws2 = accept_ws(&ws_l).await;
        wait_for(&mut rx, "waiting tcp+ws (2)", |e| is_status(e, ApiState::Waiting, None, &[Transport::Tcp, Transport::Ws])).await;

        // cette fois le TCP parle en premier, en deux morceaux avec du bruit
        tcp2.write_all(b"\0\r\n{\"Event\":\"C\",\"Data\":{\"s").await.unwrap();
        tcp2.write_all(b"rc\":\"tcp\"}}").await.unwrap();
        let seen = wait_for(&mut rx, "message C", |e| msg_event(e) == Some("C")).await;
        assert!(seen.contains(&StatsApiEvent::Connected(Transport::Tcp)), "{seen:?}");
        let ws_end = tokio::time::timeout(WAIT, ws2.next()).await.expect("le WebSocket doit être fermé");
        assert!(!matches!(ws_end, Some(Ok(Message::Text(_) | Message::Binary(_)))));

        // le TCP actif se ferme : déconnexion TCP
        drop(tcp2);
        wait_for(&mut rx, "déconnexion tcp", |e| *e == StatsApiEvent::Disconnected(Transport::Tcp)).await;

        c.stop();
        wait_for(&mut rx, "off", |e| matches!(e, StatsApiEvent::Status(s) if s.state == ApiState::Off)).await;
        assert!(!c.is_running());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn auto_les_deux_parlent_un_seul_est_garde() {
        let tcp_l = bind_local().await;
        let ws_l = bind_local().await;
        let (c, mut rx) = client(opts(port(&tcp_l), port(&ws_l), "auto"));
        c.start();
        let mut tcp = accept_tcp(&tcp_l).await;
        let mut ws = accept_ws(&ws_l).await;
        wait_for(&mut rx, "waiting tcp+ws", |e| is_status(e, ApiState::Waiting, None, &[Transport::Tcp, Transport::Ws])).await;
        const N: usize = 20;
        let tcp_burst = async {
            for i in 0..N {
                let _ = tcp.write_all(format!(r#"{{"Event":"tcp","Data":{{"i":{i}}}}}"#).as_bytes()).await;
            }
        };
        let ws_burst = async {
            for i in 0..N {
                let _ = ws.send(Message::text(format!(r#"{{"Event":"ws","Data":{{"i":{i}}}}}"#))).await;
            }
        };
        tokio::join!(tcp_burst, ws_burst);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        let connected: Vec<&StatsApiEvent> = events.iter().filter(|e| matches!(e, StatsApiEvent::Connected(_))).collect();
        assert_eq!(connected.len(), 1, "{events:?}");
        let StatsApiEvent::Connected(kind) = connected[0] else { unreachable!() };
        let msgs: Vec<&str> = events.iter().filter_map(msg_event).collect();
        assert!(!msgs.is_empty() && msgs.iter().all(|m| *m == kind.as_str()), "{msgs:?}");
        // le transport gagnant délivre tous ses messages, dans l'ordre
        let order: Vec<i64> = events
            .iter()
            .filter_map(|e| if let StatsApiEvent::Message(m) = e { m.data["i"].as_i64() } else { None })
            .collect();
        assert_eq!(order, (0..N as i64).collect::<Vec<_>>());
        drop(c);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tcp_seul_nouvelle_tentative_reglages_et_arret() {
        // port réservé mais pas encore à l'écoute : refus puis nouvelle tentative toutes les 200 ms
        let (sock, p) = loop {
            let s = tokio::net::TcpSocket::new_v4().unwrap();
            s.bind("127.0.0.1:0".parse().unwrap()).unwrap();
            let p = s.local_addr().unwrap().port();
            if !RESERVED.contains(&p) {
                break (s, p);
            }
        };
        let (c, mut rx) = client(opts(p, 0, "tcp"));
        c.start();
        wait_for(&mut rx, "offline", |e| is_status(e, ApiState::Offline, None, &[])).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(c.status().connected.is_empty());
        let l = sock.listen(16).unwrap();
        let mut s = accept_tcp(&l).await;
        wait_for(&mut rx, "waiting tcp", |e| is_status(e, ApiState::Waiting, None, &[Transport::Tcp])).await;
        // Data doublement encodé, enveloppes invalides ignorées
        s.write_all(br#"{"nope":1}{"Event":"UpdateState","Data":"{\"Game\":{\"Arena\":\"Stadium_P\"}}"}"#).await.unwrap();
        let seen = wait_for(&mut rx, "UpdateState", |e| msg_event(e) == Some("UpdateState")).await;
        let Some(StatsApiEvent::Message(env)) = seen.last() else { unreachable!() };
        assert_eq!(env.data, json!({ "Game": { "Arena": "Stadium_P" } }));
        assert!(seen.contains(&StatsApiEvent::Connected(Transport::Tcp)));

        // mêmes réglages : pas de relance (la connexion reste ouverte)
        c.configure(opts(p, 0, "tcp"));
        let mut b = [0u8; 8];
        assert!(tokio::time::timeout(Duration::from_millis(200), s.read(&mut b)).await.is_err(), "connexion gardée");

        // un port WebSocket en plus mais toujours en mode tcp : relance quand même (réglage changé)
        c.configure(opts(p, 1, "tcp"));
        let seen = wait_for(&mut rx, "offline après relance", |e| is_status(e, ApiState::Offline, None, &[])).await;
        assert!(seen.iter().any(|e| matches!(e, StatsApiEvent::Status(st) if st.state == ApiState::Off)), "{seen:?}");
        assert!(tcp_closed(&mut s).await);
        let _s2 = accept_tcp(&l).await;
        wait_for(&mut rx, "waiting tcp (2)", |e| is_status(e, ApiState::Waiting, None, &[Transport::Tcp])).await;
        assert_eq!(c.status().web_port, 1);

        // transport inconnu : rien n'est ouvert
        c.configure(opts(p, 0, "nope"));
        wait_for(&mut rx, "offline (nope)", |e| is_status(e, ApiState::Offline, None, &[])).await;
        assert!(tokio::time::timeout(Duration::from_millis(400), l.accept()).await.is_err());
        assert_eq!(c.status().transport_mode, "nope");

        c.stop();
        wait_for(&mut rx, "off", |e| matches!(e, StatsApiEvent::Status(s) if s.state == ApiState::Off)).await;
        // arrêté : aucune tentative
        c.configure(opts(p, 0, "tcp"));
        assert!(tokio::time::timeout(Duration::from_millis(400), l.accept()).await.is_err());
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn websocket_sans_reponse_delai_puis_nouvelle_tentative() {
        // le serveur accepte la connexion TCP mais ne répond jamais à la poignée de main
        let l = bind_local().await;
        let (c, mut rx) = client(opts(0, port(&l), "ws"));
        c.start();
        let _first = accept_tcp(&l).await;
        let t0 = Instant::now();
        let _second = accept_tcp(&l).await;
        // délai de poignée de main (800 ms) + nouvelle tentative (200 ms)
        assert!(t0.elapsed() >= Duration::from_millis(700), "{:?}", t0.elapsed());
        assert!(c.status().connected.is_empty());
        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        assert!(events.iter().all(|e| is_status(e, ApiState::Offline, None, &[])), "{events:?}");
        drop(c);
        // client détruit : plus de tentative
        assert!(tokio::time::timeout(Duration::from_millis(1500), l.accept()).await.is_err());
    }
}
