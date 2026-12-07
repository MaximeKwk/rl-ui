//! Serveur local : overlays OBS (source Navigateur), tableau de bord et éditeur web, API HTTP
//! (Stream Deck…) et WebSocket temps réel. Contrat identique à `core/server.js` de la v2 : mêmes routes,
//! mêmes en-têtes (CSP par type de page, `no-store`, `nosniff`), même contrôle Host / Origin.

mod reply;
mod ws;

use crate::engine::Engine;
use crate::tr;
use crate::util::{JsonExt, js_number, js_string, truthy};
use hyper::Method;
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use reply::{BODY_LIMIT, Req, Resp, file, json, page, parse_query, read_body, read_json, respond, text};
use serde_json::{Map, Value, json};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

/// Pages d'overlay : un thème ne peut charger que des fichiers locaux (pas de pistage, pas de script externe).
pub const OVERLAY_CSP: &str =
    "default-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; font-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self' 'unsafe-inline'; connect-src 'self' ws: wss:";
/// Fichiers des thèmes : jamais exécutables, aucune ressource externe.
const THEME_FILE_CSP: &str = "default-src 'none'; img-src 'self' data:; font-src 'self' data:; style-src 'self' 'unsafe-inline'; media-src 'self'; sandbox";
/// Images du mode caster (logos, photos) : jamais exécutables.
const CASTER_ASSET_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; sandbox";
const OVERLAYS: [&str; 5] = ["counter", "alerts", "history", "summary", "caster"];

/// Serveur en marche.
pub struct ServerHandle {
    pub port: u16,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl ServerHandle {
    /// Ferme l'écoute et toutes les connexions ouvertes (WebSocket compris).
    pub async fn stop(self) {
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

/// Ce que chaque connexion sait du serveur.
pub(crate) struct Shared {
    pub engine: Engine,
    pub lan: bool,
    pub hostname: String,
    pub stop: watch::Receiver<bool>,
}

impl Shared {
    pub fn host_allowed(&self, host: Option<&str>) -> bool {
        host_allowed(host, self.lan, &self.hostname)
    }
}

/// Ouvre le serveur sur `wanted`, ou l'un des 19 ports suivants s'il est pris.
pub async fn start(engine: Engine, wanted: u16, lan: bool) -> std::io::Result<ServerHandle> {
    let host: IpAddr = if lan { [0, 0, 0, 0].into() } else { [127, 0, 0, 1].into() };
    let mut last_err = None;
    let mut found = None;
    for p in (u32::from(wanted)..u32::from(wanted) + 20).filter_map(|p| u16::try_from(p).ok()) {
        match TcpListener::bind(SocketAddr::new(host, p)).await {
            Ok(l) => {
                found = Some((l, p));
                break;
            }
            Err(e) => {
                let busy = matches!(e.kind(), std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied);
                last_err = Some(e);
                if !busy {
                    break;
                }
            }
        }
    }
    let Some((listener, wanted_port)) = found else {
        return Err(last_err.unwrap_or_else(|| std::io::Error::other("no free port")));
    };
    // (port 0 dans les tests : celui que le système a choisi)
    let port = listener.local_addr().map_or(wanted_port, |a| a.port());
    let (stop, stop_rx) = watch::channel(false);
    let shared = Arc::new(Shared { engine, lan, hostname: hostname(), stop: stop_rx });
    let task = tokio::spawn(accept_loop(listener, shared));
    Ok(ServerHandle { port, stop, task })
}

async fn accept_loop(listener: TcpListener, shared: Arc<Shared>) {
    let mut stop = shared.stop.clone();
    loop {
        tokio::select! {
            r = listener.accept() => {
                let Ok((stream, peer)) = r else { continue };
                let _ = stream.set_nodelay(true);
                let shared = shared.clone();
                tokio::spawn(async move {
                    let mut stop = shared.stop.clone();
                    let svc = {
                        let shared = shared.clone();
                        service_fn(move |req| {
                            let shared = shared.clone();
                            async move { Ok::<_, std::convert::Infallible>(handle(shared, req, peer).await) }
                        })
                    };
                    let conn = http1::Builder::new().serve_connection(TokioIo::new(stream), svc).with_upgrades();
                    tokio::select! {
                        _ = conn => {}
                        _ = stop.changed() => {}
                    }
                });
            }
            _ = stop.changed() => break,
        }
    }
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_default().to_lowercase()
}

/// Adresse IPv4 du PC sur le réseau local (pour l'adresse des overlays vue d'un autre PC).
pub fn lan_addresses() -> Vec<String> {
    // Route vers une adresse privée : aucun paquet n'est envoyé, le système choisit l'interface du réseau local.
    let probe = || -> std::io::Result<IpAddr> {
        let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
        s.connect("192.168.0.1:9")?;
        Ok(s.local_addr()?.ip())
    };
    match probe() {
        Ok(IpAddr::V4(ip)) if !ip.is_unspecified() && !ip.is_loopback() => vec![ip.to_string()],
        _ => Vec::new(),
    }
}

fn is_loopback(peer: &SocketAddr) -> bool {
    match peer.ip() {
        IpAddr::V4(v4) => v4.octets() == [127, 0, 0, 1],
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.octets() == [127, 0, 0, 1]),
    }
}

/// En-tête Host accepté : la machine elle-même, ou (accès réseau activé) une adresse IPv4 / le nom du PC.
pub(crate) fn host_allowed(host: Option<&str>, lan: bool, hostname: &str) -> bool {
    let Some(h) = host.filter(|h| !h.is_empty()) else { return false };
    // hostHeader.replace(/:\d+$/, '').replace(/^\[|\]$/g, '')
    let mut h = h;
    if let Some(i) = h.rfind(':')
        && h.len() > i + 1
        && h[i + 1..].bytes().all(|b| b.is_ascii_digit())
    {
        h = &h[..i];
    }
    let h = h.strip_prefix('[').unwrap_or(h);
    let h = h.strip_suffix(']').unwrap_or(h).to_lowercase();
    if h == "localhost" || h == "127.0.0.1" || h == "::1" {
        return true;
    }
    if !lan {
        return false;
    }
    let parts: Vec<&str> = h.split('.').collect();
    let ipv4 = parts.len() == 4 && parts.iter().all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()));
    ipv4 || h == hostname
}

/// Clé d'accès de l'API (`?key=` ou en-tête `X-RL-UI-Key`).
pub(crate) fn authorized(req: &Req, query: &Map<String, Value>, api_key: &str) -> bool {
    let key = query.get("key").and_then(Value::as_str).filter(|k| !k.is_empty()).or_else(|| req.header("x-rl-ui-key"));
    key.is_some_and(|k| !k.is_empty() && k == api_key)
}

async fn handle(shared: Arc<Shared>, req: hyper::Request<Incoming>, peer: SocketAddr) -> Resp {
    let req = Req::new(req);
    if req.wants_websocket() {
        return ws::upgrade(&shared, req);
    }
    if !shared.host_allowed(req.header("host")) {
        return text(403, &tr!("s.hostDenied"));
    }
    // Un « % » mal formé dans l'adresse : 400 (la v2 s'arrêtait sur une exception).
    let Some(p) = req.decoded_path() else { return text(400, "Bad Request") };
    match route(&shared.engine, req, &p, peer).await {
        Ok(r) => r,
        Err(e) => json(500, &json!({ "ok": false, "error": e })),
    }
}

/// `{{KEY|LANG|THEME}}` du tableau de bord et de l'éditeur (le thème posé dès le HTML : pas de flash).
fn app_page_vars(engine: &Engine) -> Vec<(&'static str, String)> {
    engine.with(|c| {
        let s = c.store.settings();
        let t = s.str_at("app.theme");
        let theme = if t == "light" || t == "dark" { t } else { "system" };
        vec![("KEY", s.str_at("apiKey").to_owned()), ("LANG", crate::i18n::lang().code().to_owned()), ("THEME", theme.to_owned())]
    })
}

/// `rel` sous `root` sans jamais en sortir (`path.resolve` + contrôle du préfixe de la v2).
pub(crate) fn resolve_under(root: &Path, rel: &str) -> Option<PathBuf> {
    if rel.starts_with(['/', '\\']) {
        return None;
    }
    let mut parts: Vec<&str> = Vec::new();
    for c in rel.split(['/', '\\']) {
        match c {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            // lecteur (« C: ») ou flux NTFS : jamais sous la racine
            c if c.contains(':') => return None,
            c => parts.push(c),
        }
    }
    if parts.is_empty() {
        return None;
    }
    let mut out = root.to_path_buf();
    out.extend(parts);
    Some(out)
}

/// `^prefix([classe]+)suffix$`
fn capture<'a>(p: &'a str, prefix: &str, ok: impl Fn(char) -> bool, suffix: &str) -> Option<&'a str> {
    let rest = p.strip_prefix(prefix)?.strip_suffix(suffix)?;
    (!rest.is_empty() && rest.chars().all(ok)).then_some(rest)
}

fn lower(c: char) -> bool {
    c.is_ascii_lowercase()
}

fn lower_dash(c: char) -> bool {
    c.is_ascii_lowercase() || c == '-'
}

fn lower_under(c: char) -> bool {
    c.is_ascii_lowercase() || c == '_'
}

fn id_char(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn caster_asset_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else { return false };
    !stem.is_empty() && stem.chars().all(id_char) && matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg")
}

async fn route(engine: &Engine, mut req: Req, p: &str, peer: SocketAddr) -> Result<Resp, String> {
    let web = engine.with(|c| c.web_dir.clone());
    let method = req.method().clone();

    // ---- pages et fichiers
    if p == "/" || p == "/index.html" || p == "/editor" || p == "/editor/" {
        // tableau de bord et éditeur : seulement depuis ce PC
        if !is_loopback(&peer) {
            return Ok(text(403, &tr!("s.dashLocal")));
        }
        let dir = if p.starts_with("/editor") { "editor" } else { "dashboard" };
        return Ok(page(&web.join(dir).join("index.html"), &app_page_vars(engine), None).await);
    }
    if p == "/favicon.ico" {
        return Ok(file(&web.join("assets").join("icon.png"), &[]).await);
    }
    if let Some(name) = capture(p, "/overlay/", lower, "").or_else(|| capture(p, "/overlay/", lower, "/"))
        && OVERLAYS.contains(&name)
    {
        let vars = [("LANG", crate::i18n::lang().code().to_owned())];
        return Ok(page(&web.join("overlay").join(format!("{name}.html")), &vars, Some(OVERLAY_CSP)).await);
    }
    if let Some(rest) = p.strip_prefix("/themes/")
        && let Some((id, rel)) = rest.split_once('/')
        && !id.is_empty()
        && id.chars().all(id_char)
        && !rel.is_empty()
    {
        return Ok(match engine.with(|c| c.theme_file(id, rel)) {
            Some(f) => file(&f, &[("Content-Security-Policy", THEME_FILE_CSP)]).await,
            None => text(404, "Introuvable"),
        });
    }
    if let Some(name) = p.strip_prefix("/caster-assets/")
        && caster_asset_name(name)
    {
        return Ok(match engine.with(|c| c.caster_asset_file(name)) {
            Some(f) => file(&f, &[("Content-Security-Policy", CASTER_ASSET_CSP)]).await,
            None => text(404, "Not found"),
        });
    }
    if let Some(rel) = p.strip_prefix("/static/") {
        return Ok(match resolve_under(&web, rel) {
            Some(f) => file(&f, &[]).await,
            None => text(403, "Interdit"),
        });
    }
    if let Some(ty) = capture(p, "/sounds/", lower_under, "") {
        return Ok(match engine.with(|c| c.sound_file(ty)) {
            Some(f) => file(&f, &[]).await,
            None => text(404, "Aucun son"),
        });
    }

    // ---- API publique (lecture seule)
    if p == "/api/state" {
        return Ok(json(200, &engine.with(|c| c.public_state())));
    }
    if let Some(id) = capture(p, "/api/theme/", id_char, "") {
        return Ok(match engine.with(|c| c.theme_info(id)) {
            Some(t) => json(200, &t),
            None => json(404, &json!({ "ok": false })),
        });
    }
    if let Some(field) = capture(p, "/api/text/", lower, "") {
        return Ok(match engine.with(|c| c.text_value(field)) {
            Some(t) => text(200, &t),
            None => text(404, &tr!("s.unknownField")),
        });
    }
    if !p.starts_with("/api/") {
        return Ok(text(404, "Introuvable"));
    }

    // ---- API protégée par la clé
    let query = parse_query(req.query());
    let api_key = engine.with(|c| c.store.settings().str_at("apiKey").to_owned());
    if !authorized(&req, &query, &api_key) {
        return Ok(json(401, &json!({ "ok": false, "error": tr!("s.keyInvalid") })));
    }
    let get_or_post = method == Method::GET || method == Method::POST;
    let post = method == Method::POST;
    let q = |k: &str| query.get(k).and_then(Value::as_str).unwrap_or("").to_owned();

    if let Some(name) = capture(p, "/api/action/", lower_dash, "")
        && get_or_post
    {
        let mut params = query.clone();
        if post && let Ok(Value::Object(b)) = read_json(&mut req, BODY_LIMIT).await {
            params.extend(b);
        }
        let (r, session) = engine.with(|c| {
            let r = c.action(name, &params);
            (r, c.public_state()["session"].take())
        });
        let failed = r.get("ok") == Some(&Value::Bool(false));
        let mut out = Map::new();
        out.insert("ok".into(), Value::Bool(true));
        if let Value::Object(r) = r {
            out.extend(r);
        }
        out.insert("stats".into(), session);
        return Ok(json(if failed { 400 } else { 200 }, &Value::Object(out)));
    }
    // mode caster : série (aussi utilisable depuis un Stream Deck)
    if let Some(name) = p.strip_prefix("/api/caster/")
        && matches!(name, "swap" | "reset" | "win-0" | "win-1" | "unwin-0" | "unwin-1")
        && get_or_post
    {
        let r = engine.with(|c| c.caster_action(name));
        return Ok(json(ok_code(&r), &r));
    }
    if p == "/api/chat/preview" {
        let responses = engine.with(|c| {
            let list = c.store.settings().at("chat.commands").as_array().cloned().unwrap_or_default();
            list.iter().map(|cmd| json!({ "name": cmd.get("name"), "text": c.chat_response(cmd) })).collect::<Vec<_>>()
        });
        return Ok(json(200, &json!({ "ok": true, "responses": responses })));
    }
    if p == "/api/caster" {
        return Ok(json(200, &engine.with(|c| c.caster_state())));
    }
    if p == "/api/dashboard" {
        return Ok(json(200, &engine.with(|c| c.dashboard_state())));
    }
    if p == "/api/settings" && post {
        let patch = read_json(&mut req, BODY_LIMIT).await?;
        let s = engine.with(|c| c.patch_settings(&patch));
        return Ok(json(200, &json!({ "ok": true, "settings": s })));
    }
    if p == "/api/identity" && post {
        let b = read_json(&mut req, BODY_LIMIT).await?;
        let key = text_or_empty(b.at("key"));
        return Ok(json(200, &json!({ "ok": engine.with(|c| c.set_identity(&key)) })));
    }
    if p == "/api/identity/forget" && post {
        let b = read_json(&mut req, BODY_LIMIT).await?;
        let ok = b.at("id").as_str().is_some_and(|id| engine.with(|c| c.forget_id(id)));
        return Ok(json(200, &json!({ "ok": ok })));
    }
    if let Some(id) = p.strip_prefix("/api/matches/")
        && !id.is_empty()
        && !id.contains('/')
        && (method == Method::DELETE || post)
    {
        return Ok(json(200, &json!({ "ok": engine.with(|c| c.delete_match(id)) })));
    }
    if p == "/api/diagnostic" {
        return Ok(json(200, &engine.with(|c| c.diagnostic())));
    }
    if p == "/api/diagnostic/report" {
        return Ok(text(200, &engine.with(|c| c.diagnostic_report())));
    }
    if p == "/api/diagnostic/count" && post {
        let b = read_json(&mut req, BODY_LIMIT).await?;
        let player = match b.at("player") {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
            _ => None,
        };
        let id = text_or_empty(b.at("id"));
        let result = b.at("result").as_str().map(str::to_owned);
        let r = engine.with(|c| c.count_skipped(&id, player, result.as_deref()));
        return Ok(json(ok_code(&r), &r));
    }
    if p == "/api/diagnostic/dismiss" && post {
        let b = read_json(&mut req, BODY_LIMIT).await?;
        let id = text_or_empty(b.at("id"));
        return Ok(json(200, &json!({ "ok": engine.with(|c| c.dismiss_notice(&id)) })));
    }
    if p == "/api/stats" {
        let (range, mode) = (or_default(q("range"), "session"), or_default(q("mode"), "all"));
        return Ok(json(200, &engine.with(|c| c.stats_overview(&range, &mode))));
    }
    if p == "/api/stats/mmr" {
        let range = or_default(q("range"), "all");
        return Ok(json(200, &engine.with(|c| c.mmr_series(&range))));
    }
    if p == "/api/sessions" {
        let limit = number_or(query.get("limit"), 100.0).min(500.0);
        return Ok(json(200, &engine.with(|c| c.session_list(to_limit(limit)))));
    }
    if let Some(id) = capture(p, "/api/sessions/", word_char, "") {
        return Ok(match engine.with(|c| c.session_detail(id)) {
            Some(d) => json(200, &d),
            None => json(404, &json!({ "ok": false })),
        });
    }
    if p == "/api/history.csv" {
        let scope = or_default(q("scope"), "all");
        let csv = engine.with(|c| c.history_csv(&scope));
        let disposition = [("Content-Disposition", "attachment; filename=\"rl-ui-matches.csv\"")];
        return Ok(respond(200, "text/csv; charset=utf-8", csv.into_bytes(), &disposition));
    }
    if p == "/api/history" {
        let scope = or_default(q("scope"), "session");
        let limit = number_or(query.get("limit"), 500.0);
        return Ok(json(200, &engine.with(|c| c.history(&scope, to_limit(limit)))));
    }
    if p == "/api/statsapi/enable" && post {
        let b = read_json(&mut req, BODY_LIMIT).await.unwrap_or_else(|_| json!({}));
        let rate = js_number(b.at("rate"));
        let rate = (rate.is_finite() && rate != 0.0).then_some(rate);
        return Ok(json(200, &engine.enable_stats_api(truthy(b.at("elevated")), rate).await));
    }
    if p == "/api/statsapi/refresh" && post {
        let cfg = engine.with(|c| serde_json::to_value(c.refresh_rl_config()).unwrap_or(Value::Null));
        return Ok(json(200, &cfg));
    }
    if let Some(ty) = capture(p, "/api/sounds/", lower_under, "") {
        if post {
            let buf = read_body(&mut req, 8 * 1024 * 1024).await?;
            let ext = or_default(q("ext"), "mp3");
            let r = engine.with(|c| c.save_sound(ty, &buf, &ext));
            return Ok(json(ok_code(&r), &r));
        }
        if method == Method::DELETE {
            return Ok(json(200, &engine.with(|c| c.delete_sound(ty))));
        }
    }
    if let Some(r) = integrations(engine, &mut req, p, &method, &query).await? {
        return Ok(r);
    }
    if p == "/api/open" && post {
        let b = read_json(&mut req, BODY_LIMIT).await?;
        return Ok(json(200, &json!({ "ok": engine.open(b.at("target"), b.at("url")) })));
    }
    Ok(json(404, &json!({ "ok": false, "error": tr!("s.unknownRoute") })))
}

/// Routes des intégrations : chat Twitch, mises à jour, images du mode caster, logiciel de stream,
/// galerie de thèmes, thèmes installés et éditeur. (Aucune ne recouvre une route précédente.)
async fn integrations(engine: &Engine, req: &mut Req, p: &str, method: &Method, query: &Map<String, Value>) -> Result<Option<Resp>, String> {
    let post = method == Method::POST;
    let q = |k: &str| query.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let some = |r: Resp| Ok(Some(r));

    if let Some(name) = p.strip_prefix("/api/chat/")
        && matches!(name, "login" | "logout" | "reconnect")
        && post
    {
        let r = engine.chat_action(name).await;
        return some(json(ok_code(&r), &r));
    }
    if let Some(name) = p.strip_prefix("/api/update/")
        && matches!(name, "check" | "install")
        && post
    {
        let r = engine.update_action(name).await;
        return some(json(ok_code(&r), &r));
    }
    if let Some(kind) = p.strip_prefix("/api/caster/")
        && matches!(kind, "logo" | "photo")
        && (post || method == Method::DELETE)
    {
        let key = q(if kind == "logo" { "team" } else { "name" });
        if method == Method::DELETE {
            return some(json(200, &engine.with(|c| c.caster_image_remove(kind, &key))));
        }
        let buf = read_body(req, 5 * 1024 * 1024).await?;
        let ext = q("ext");
        let r = engine.with(|c| c.caster_image(kind, &key, &buf, &ext));
        return some(json(ok_code(&r), &r));
    }

    // ---- logiciel de stream
    if p == "/api/obs/scenes" {
        return some(json(200, &engine.obs_scenes().await));
    }
    if p == "/api/obs/add-overlay" && post {
        let b = read_json(req, BODY_LIMIT).await?;
        let r = engine.obs_add_overlay(&text_or_empty(b.at("id"))).await;
        return some(json(ok_code(&r), &r));
    }

    // ---- galerie de thèmes de la communauté
    if p == "/api/market" {
        return some(json(200, &engine.market_view(q("refresh") == "1").await));
    }
    if p == "/api/market/install" && post {
        let b = read_json(req, BODY_LIMIT).await?;
        let r = engine.market_install(&text_or_empty(b.at("id")), truthy(b.at("use"))).await;
        return some(json(ok_code(&r), &r));
    }
    if p == "/api/market/open" && post {
        let b = read_json(req, BODY_LIMIT).await?;
        let id = text_or_empty(b.at("id"));
        return some(json(200, &json!({ "ok": engine.with(|c| c.open_market_theme(&id)) })));
    }
    if p == "/api/market/favorite" && post {
        let b = read_json(req, BODY_LIMIT).await?;
        return some(json(200, &engine.market_favorite(&text_or_empty(b.at("id")), truthy(b.at("on")))));
    }
    if p == "/api/market/theme" {
        return some(match engine.market_theme(&q("id")).await {
            Some(t) => json(200, &json!({ "ok": true, "id": t.get("id"), "colors": t.get("colors"), "counter": t.get("counter"), "compose": t.get("compose"), "images": t.get("images") })),
            None => json(404, &json!({ "ok": false })),
        });
    }
    if p == "/api/market/file" {
        return some(match engine.market_file(&q("id"), &q("path")).await {
            Some(f) => respond(200, f.mime, f.data, &[("Cache-Control", "private, max-age=86400"), ("Content-Security-Policy", "default-src 'none'; sandbox")]),
            None => text(404, "Introuvable"),
        });
    }

    // ---- thèmes installés et éditeur
    if p == "/api/themes/install" && post {
        let buf = read_body(req, 60 * 1024 * 1024).await?;
        let r = engine.with(|c| c.install_theme(&buf));
        return some(json(ok_code(&r), &r));
    }
    if p == "/api/themes/create" && post {
        let b = read_json(req, BODY_LIMIT).await.unwrap_or_else(|_| json!({}));
        let r = engine.with(|c| c.create_theme(&text_or_empty(b.at("name")), &text_or_empty(b.at("starter"))));
        return some(json(ok_code(&r), &r));
    }
    if p == "/api/themes/starter" {
        let r = engine.with(|c| c.overlay_starter(&q("overlay")));
        return some(json(if ok_code(&r) == 200 { 200 } else { 404 }, &r));
    }
    let Some(rest) = p.strip_prefix("/api/themes/") else { return Ok(None) };
    let (id, what) = rest.split_once('/').unwrap_or((rest, ""));
    if id.is_empty() || !id.chars().all(id_char) {
        return Ok(None);
    }
    match what {
        "source" if method == Method::GET => {
            let r = engine.with(|c| c.theme_source(id));
            some(json(if ok_code(&r) == 200 { 200 } else { 404 }, &r))
        }
        "source" if post || method == Method::PUT => {
            let data = read_json(req, 512 * 1024).await?;
            let r = engine.with(|c| c.save_theme_source(id, &data));
            some(json(ok_code(&r), &r))
        }
        "image" if post => {
            let buf = read_body(req, 2 * 1024 * 1024 + 1024).await?;
            let name = or_default(q("name"), "image");
            let r = engine.with(|c| c.save_theme_image(id, &buf, &name));
            some(json(ok_code(&r), &r))
        }
        "preview" if post => {
            let buf = read_body(req, 1024 * 1024 + 1024).await?;
            let r = engine.with(|c| c.save_theme_preview(id, &buf));
            some(json(ok_code(&r), &r))
        }
        "check" => some(json(200, &engine.with(|c| c.check_theme(id)))),
        "duplicate" if post => {
            let b = read_json(req, BODY_LIMIT).await.unwrap_or_else(|_| json!({}));
            let name = b.at("name").as_str().map(str::to_owned);
            let open = b.at("open") != &Value::Bool(false);
            let r = engine.with(|c| c.duplicate_theme(id, name.as_deref(), open));
            some(json(ok_code(&r), &r))
        }
        "export" => some(match engine.with(|c| c.themes.export_zip(id)) {
            Ok((name, data)) => {
                let disposition = format!("attachment; filename=\"{name}\"");
                respond(200, "application/zip", data, &[("Content-Disposition", &disposition)])
            }
            Err(e) => json(404, &json!({ "ok": false, "error": e })),
        }),
        "" if method == Method::DELETE => some(json(200, &json!({ "ok": engine.remove_theme(id) }))),
        _ => Ok(None),
    }
}

fn ok_code(r: &Value) -> u16 {
    if r.get("ok") == Some(&Value::Bool(true)) { 200 } else { 400 }
}

/// `String(x || '')`
fn text_or_empty(v: &Value) -> String {
    if truthy(v) { js_string(v) } else { String::new() }
}

/// `x || def` pour un paramètre texte
fn or_default(v: String, def: &str) -> String {
    if v.is_empty() { def.to_owned() } else { v }
}

/// `Number(x) || def`
fn number_or(v: Option<&Value>, def: f64) -> f64 {
    let n = v.map_or(f64::NAN, js_number);
    if n.is_nan() || n == 0.0 { def } else { n }
}

/// Nombre d'éléments gardés par `slice(-limit)` (négatif : la v2 en retirait au début ; ici aucun).
fn to_limit(n: f64) -> usize {
    if n.is_finite() && n > 0.0 {
        n as usize
    } else if n == f64::INFINITY {
        usize::MAX
    } else {
        0
    }
}

#[cfg(test)]
mod tests;
