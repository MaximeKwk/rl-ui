//! WebSocket `/ws` : flux en direct des overlays et du tableau de bord (`_upgrade` de la v2).
//! À l'ouverture : `state`, puis `config`, puis `dashboard` (clé valide seulement). Les overlays peuvent
//! annoncer qui ils sont (`hello`) et s'abonner au mode caster (`sub`) ; rien d'autre n'est accepté.

use super::Shared;
use super::reply::{Req, Resp, parse_query, respond};
use crate::util::JsonExt;
use futures_util::{SinkExt, StreamExt};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Message, Role, WebSocketConfig};

/// Taille maximale d'un message reçu (64 Ko, comme la v2).
const MAX_PAYLOAD: usize = 64 * 1024;
/// Un client qui ne répond pas entre deux pings est coupé.
const PING_EVERY: Duration = Duration::from_secs(20);
/// Une page figée (source OBS bloquée) qui ne lit plus rien est coupée : sa file grossirait sans fin.
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// Hôte (avec le port) d'une origine `scheme://hôte[:port]/…` ; `None` si elle ne se lit pas.
pub(crate) fn origin_host(origin: &str) -> Option<String> {
    let (scheme, rest) = origin.split_once("://")?;
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    (!host.is_empty()).then(|| host.to_lowercase())
}

fn refuse() -> Resp {
    // (la v2 coupait la connexion ; ici une réponse sans passage en WebSocket, que le client refuse pareil)
    respond(403, "text/plain; charset=utf-8", Vec::new(), &[("Connection", "close")])
}

pub(super) fn upgrade(shared: &Arc<Shared>, req: Req) -> Resp {
    if req.pathname() != "/ws" || !shared.host_allowed(req.header("host")) {
        return refuse();
    }
    // Un site web ouvert dans le navigateur peut ouvrir un WebSocket vers 127.0.0.1 (pas de CORS) :
    // seules nos propres pages (overlays, tableau de bord) sont acceptées quand une origine est annoncée.
    if let Some(origin) = req.header("origin").filter(|o| !o.is_empty())
        && !origin_host(origin).is_some_and(|h| shared.host_allowed(Some(&h)))
    {
        return refuse();
    }
    let Some(key) = req.header("sec-websocket-key").map(str::to_owned) else {
        return respond(400, "text/plain; charset=utf-8", b"Bad Request".to_vec(), &[("Connection", "close")]);
    };
    if req.header("sec-websocket-version") != Some("13") {
        return respond(400, "text/plain; charset=utf-8", b"Bad Request".to_vec(), &[("Connection", "close"), ("Sec-WebSocket-Version", "13")]);
    }
    let query = parse_query(req.query());
    let dashboard = query.get("role").and_then(Value::as_str) == Some("dashboard") && {
        let api_key = shared.engine.with(|c| c.store.settings().str_at("apiKey").to_owned());
        super::authorized(&req, &query, &api_key)
    };
    let Some(mut request) = req.into_request() else { return refuse() };
    let on_upgrade = hyper::upgrade::on(&mut request);
    let shared = shared.clone();
    tokio::spawn(async move {
        let Ok(upgraded) = on_upgrade.await else { return };
        let cfg = WebSocketConfig::default().max_message_size(Some(MAX_PAYLOAD)).max_frame_size(Some(MAX_PAYLOAD));
        let ws = WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, Some(cfg)).await;
        client(shared, ws, dashboard).await;
    });
    let mut res = respond(101, "text/plain; charset=utf-8", Vec::new(), &[]);
    let h = res.headers_mut();
    h.clear();
    h.insert("upgrade", hyper::header::HeaderValue::from_static("websocket"));
    h.insert("connection", hyper::header::HeaderValue::from_static("Upgrade"));
    if let Ok(v) = hyper::header::HeaderValue::try_from(derive_accept_key(key.as_bytes())) {
        h.insert("sec-websocket-accept", v);
    }
    res
}

/// Envoie un message ; `false` si la page est partie ou ne lit plus.
async fn send<S>(sink: &mut S, m: Message) -> bool
where
    S: futures_util::Sink<Message> + Unpin,
{
    matches!(tokio::time::timeout(SEND_TIMEOUT, sink.send(m)).await, Ok(Ok(())))
}

async fn client<S>(shared: Arc<Shared>, ws: WebSocketStream<S>, dashboard: bool)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let engine = &shared.engine;
    let (tx, mut rx) = mpsc::unbounded_channel::<Arc<str>>();
    // Inscription sous le verrou du cœur : aucune diffusion ne peut passer avant les messages d'ouverture.
    let id = engine.with(|c| {
        let mut initial: Vec<Arc<str>> = vec![json!({ "type": "state", "state": c.public_state() }).to_string().into(), json!({ "type": "config", "config": c.overlay_config() }).to_string().into()];
        if dashboard {
            initial.push(json!({ "type": "dashboard", "data": c.dashboard_state() }).to_string().into());
        }
        c.hub.add(tx, dashboard, initial)
    });
    let (mut sink, mut stream) = ws.split();
    let mut stop = shared.stop.clone();
    let mut ping = tokio::time::interval_at(tokio::time::Instant::now() + PING_EVERY, PING_EVERY);
    let mut alive = true;
    loop {
        tokio::select! {
            out = rx.recv() => match out {
                Some(text) => {
                    if !send(&mut sink, Message::text(text.as_ref())).await {
                        break;
                    }
                }
                None => break,
            },
            frame = stream.next() => match frame {
                Some(Ok(Message::Text(t))) => on_message(&shared, id, t.as_str()),
                Some(Ok(Message::Binary(b))) => on_message(&shared, id, &String::from_utf8_lossy(&b)),
                Some(Ok(Message::Pong(_))) => alive = true,
                Some(Ok(Message::Ping(_) | Message::Frame(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            },
            _ = ping.tick() => {
                if !alive {
                    break;
                }
                alive = false;
                if !send(&mut sink, Message::Ping(Default::default())).await {
                    break;
                }
            }
            _ = stop.changed() => break,
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(1), sink.close()).await;
    // une source OBS s'est fermée : le tableau de bord le montre tout de suite
    if engine.hub().remove(id) {
        engine.with(|c| c.changed());
    }
}

fn on_message(shared: &Shared, id: u64, raw: &str) {
    let Ok(m) = serde_json::from_str::<Value>(raw) else { return };
    let ty = m.at("type").as_str();
    if ty == Some("hello")
        && let Some(overlay) = m.at("overlay").as_str()
    {
        // une source OBS vient de s'ouvrir
        shared.engine.with(|c| {
            c.hub.set_overlay(id, overlay);
            c.changed();
        });
    }
    // abonnement aux données du mode caster (nombreuses : envoyées seulement à qui les demande)
    if ty == Some("sub") && m.at("topic").as_str() == Some("caster") {
        shared.engine.with(|c| {
            let msg: Arc<str> = json!({ "type": "caster", "state": c.caster_state() }).to_string().into();
            c.hub.subscribe_caster(id, msg);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn page_figee_coupee() {
        let (server, _page) = tokio::io::duplex(1024);
        let ws = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let (mut sink, _stream) = ws.split();
        assert!(send(&mut sink, Message::text("ok")).await);
        // la page ne lit rien : son tampon se remplit, l'envoi abandonne au lieu d'attendre pour toujours
        assert!(!send(&mut sink, Message::text("x".repeat(500_000))).await);
    }
}
