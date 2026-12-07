//! Serveur : contrat HTTP / WebSocket de la v2 (en-têtes, clé, Host / Origin, chemins), sur un vrai port.

use super::reply::{fill_vars, normalize_path, parse_query, percent_decode};
use super::ws::origin_host;
use super::*;
use crate::engine::EngineConfig;
use crate::store::tests::TmpDir;
use crate::vault::Vault;
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[test]
fn hote_accepte_comme_la_v2() {
    assert!(host_allowed(Some("127.0.0.1:5757"), false, "pc"));
    assert!(host_allowed(Some("localhost"), false, "pc"));
    assert!(host_allowed(Some("[::1]:5757"), false, "pc"));
    assert!(!host_allowed(Some("192.168.1.20:5757"), false, "pc"));
    assert!(!host_allowed(Some("evil.example"), true, "pc"));
    assert!(!host_allowed(None, false, "pc"));
    assert!(!host_allowed(Some(""), false, "pc"));
    // accès réseau : adresse IPv4 ou nom du PC
    assert!(host_allowed(Some("192.168.1.20:5757"), true, "pc"));
    assert!(host_allowed(Some("PC:5757"), true, "pc"));
    assert!(!host_allowed(Some("1.2.3"), true, "pc"));
    // DNS rebinding : un nom quelconque n'est jamais accepté
    assert!(!host_allowed(Some("attacker.localhost.example"), false, "pc"));
}

#[test]
fn origine_lue_comme_url_host() {
    assert_eq!(origin_host("http://127.0.0.1:5757").as_deref(), Some("127.0.0.1:5757"));
    assert_eq!(origin_host("https://Evil.Example/page").as_deref(), Some("evil.example"));
    assert_eq!(origin_host("null"), None);
    assert_eq!(origin_host("file://"), None);
}

#[test]
fn chemins_normalises_et_decodes() {
    assert_eq!(normalize_path("/static/../index.html"), "/index.html");
    assert_eq!(normalize_path("/a/./b/%2e%2e/c"), "/a/c");
    assert_eq!(normalize_path("/a\\b"), "/a/b");
    assert_eq!(normalize_path("/a/.."), "/");
    assert_eq!(percent_decode("/caf%C3%A9", false).as_deref(), Some("/café"));
    assert_eq!(percent_decode("/%zz", false), None);
    assert_eq!(percent_decode("/%FF", false), None);
    let q = parse_query("key=a+b%20c&x=1&x=2&flag");
    assert_eq!(q["key"], "a b c");
    assert_eq!(q["x"], "2");
    assert_eq!(q["flag"], "");
}

#[test]
fn fichiers_statiques_jamais_hors_du_dossier() {
    let root = Path::new("web");
    assert_eq!(resolve_under(root, "shared/i18n.js"), Some(root.join("shared").join("i18n.js")));
    assert_eq!(resolve_under(root, "../data.json"), None);
    assert_eq!(resolve_under(root, "a/../../x"), None);
    assert_eq!(resolve_under(root, "C:/Windows/win.ini"), None);
    assert_eq!(resolve_under(root, "/etc/passwd"), None);
    assert_eq!(resolve_under(root, "x.txt:flux"), None);
    assert_eq!(resolve_under(root, ""), None);
}

#[test]
fn variables_des_pages() {
    let vars = [("LANG", "fr".to_owned()), ("KEY", "k".to_owned())];
    assert_eq!(fill_vars("<html lang=\"{{LANG}}\" data-k=\"{{KEY}}\">{{AUTRE}} {{ x }} {{", &vars), "<html lang=\"fr\" data-k=\"k\">{{AUTRE}} {{ x }} {{");
}

// ---------------------------------------------------------------- serveur réel

struct Http {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Http {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

async fn request(port: u16, method: &str, path: &str, host: &str, body: &str) -> Http {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    s.read_to_end(&mut buf).await.unwrap();
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines.next().unwrap_or("").split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0);
    let headers = lines.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned())).collect();
    Http { status, headers, body: body.to_owned() }
}

async fn get(port: u16, path: &str) -> Http {
    request(port, "GET", path, &format!("127.0.0.1:{port}"), "").await
}

async fn serve() -> (Engine, ServerHandle, TmpDir) {
    let dir = TmpDir::new();
    let engine = Engine::new(EngineConfig {
        data_dir: dir.0.clone(),
        documents_dir: dir.0.clone(),
        web_dir: PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web")),
        log_path: Some(dir.0.join("Launch.log")),
        version: "test".into(),
        vault: Vault::none(),
        hooks: Default::default(),
    });
    let handle = start(engine.clone(), 0, false).await.expect("serveur démarré");
    (engine, handle, dir)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn routes_cles_et_en_tetes() {
    let (engine, server, _dir) = serve().await;
    let port = server.port;
    let key = engine.with(|c| c.store.settings().str_at("apiKey").to_owned());

    let st = get(port, "/api/state").await;
    assert_eq!(st.status, 200);
    assert_eq!(st.header("content-type"), Some("application/json; charset=utf-8"));
    assert_eq!(st.header("cache-control"), Some("no-store"));
    assert_eq!(st.header("x-content-type-options"), Some("nosniff"));
    let v: Value = serde_json::from_str(&st.body).unwrap();
    assert!(v.at("session").is_object());
    assert!(!st.body.contains(&key));

    // Host d'un autre site (DNS rebinding) : refusé
    let denied = request(port, "GET", "/api/state", "evil.example", "").await;
    assert_eq!(denied.status, 403);

    // API protégée
    assert_eq!(get(port, "/api/dashboard").await.status, 401);
    assert_eq!(get(port, "/api/dashboard?key=wrong").await.status, 401);
    let dash = get(port, &format!("/api/dashboard?key={key}")).await;
    assert_eq!(dash.status, 200);
    let d: Value = serde_json::from_str(&dash.body).unwrap();
    assert!(d.at("settings").is_object());
    assert_eq!(get(port, &format!("/api/nope?key={key}")).await.status, 404);
    assert_eq!(get(port, "/nulle-part").await.status, 404);

    // action : victoire puis annulation, stats renvoyées
    let w = get(port, &format!("/api/action/win?key={key}")).await;
    assert_eq!(w.status, 200);
    let wv: Value = serde_json::from_str(&w.body).unwrap();
    assert_eq!(wv.at("ok"), true);
    assert_eq!(wv.at("stats.wins"), 1);
    let bad = get(port, &format!("/api/action/inconnue?key={key}")).await;
    assert_eq!(bad.status, 400);
    assert_eq!(get(port, &format!("/api/action/undo?key={key}")).await.status, 200);

    // corps JSON invalide : erreur claire, pas de plantage
    let bj = request(port, "POST", &format!("/api/settings?key={key}"), &format!("127.0.0.1:{port}"), "{oops").await;
    assert_eq!(bj.status, 500);
    assert!(serde_json::from_str::<Value>(&bj.body).unwrap().at("error").is_string());

    // texte pour OBS
    let txt = get(port, "/api/text/record").await;
    assert_eq!(txt.status, 200);
    assert_eq!(txt.header("content-type"), Some("text/plain; charset=utf-8"));
    assert_eq!(get(port, "/api/text/inconnu").await.status, 404);

    // overlay : CSP et langue
    let ov = get(port, "/overlay/counter").await;
    assert_eq!(ov.status, 200);
    assert_eq!(ov.header("content-security-policy"), Some(OVERLAY_CSP));
    assert!(ov.body.contains("lang=\"en\""));
    assert!(!ov.body.contains("{{LANG}}"));
    assert_eq!(get(port, "/overlay/inconnu").await.status, 404);

    // tableau de bord (depuis ce PC) : clé posée dans la page
    let dash_page = get(port, "/").await;
    assert_eq!(dash_page.status, 200);
    assert!(dash_page.body.contains(&key));
    assert!(!dash_page.body.contains("{{KEY}}"));

    // fichiers statiques et chemins piégés
    let js = get(port, "/static/shared/i18n.js").await;
    assert_eq!(js.status, 200);
    assert_eq!(js.header("content-type"), Some("text/javascript; charset=utf-8"));
    assert_eq!(get(port, "/static/..%2F..%2FCargo.toml").await.status, 403);
    assert_eq!(get(port, "/static/%E0%A4%A").await.status, 400);

    // CSV
    let csv = get(port, &format!("/api/history.csv?key={key}")).await;
    assert_eq!(csv.status, 200);
    assert_eq!(csv.header("content-disposition"), Some("attachment; filename=\"rl-ui-matches.csv\""));

    // thèmes (sans réseau) : thème intégré, création depuis l'éditeur, lecture, vérification, suppression
    let parse = |h: &Http| serde_json::from_str::<Value>(&h.body).unwrap();
    let th = get(port, "/api/theme/signature").await;
    assert_eq!(th.status, 200);
    let th = parse(&th);
    assert_eq!(th.at("id"), "signature");
    assert!(th.at("css").as_str().is_some_and(|c| c.starts_with("/themes/signature/theme.css?v=")), "{th}");
    let css = get(port, "/themes/signature/theme.css").await;
    assert_eq!(css.status, 200);
    assert!(css.header("content-security-policy").is_some_and(|c| c.contains("sandbox")));
    assert_eq!(get(port, "/themes/signature/../../Cargo.toml").await.status, 404);
    let starter = get(port, &format!("/api/themes/starter?overlay=alerts&key={key}")).await;
    assert_eq!(starter.status, 200);
    assert!(parse(&starter).at("composition").is_object());
    assert_eq!(get(port, &format!("/api/themes/starter?overlay=nope&key={key}")).await.status, 404);
    let created = request(port, "POST", &format!("/api/themes/create?key={key}"), &format!("127.0.0.1:{port}"), r#"{"name":"Mon thème","starter":"signature"}"#).await;
    assert_eq!(created.status, 200, "{}", created.body);
    let id = parse(&created).at("id").as_str().unwrap().to_owned();
    let src = parse(&get(port, &format!("/api/themes/{id}/source?key={key}")).await);
    assert_eq!(src.at("ok"), true);
    assert_eq!(src.at("active"), false);
    let dash = parse(&get(port, &format!("/api/dashboard?key={key}")).await);
    assert!(dash.at("themes.list").as_array().unwrap().iter().any(|t| t.at("id") == id.as_str() && t.get("dir").is_none() && t.at("market").is_null()));
    assert!(parse(&get(port, &format!("/api/themes/{id}/check?key={key}")).await).at("problems").is_array());
    let zip = get(port, &format!("/api/themes/{id}/export?key={key}")).await;
    assert_eq!(zip.header("content-type"), Some("application/zip"));
    let del = request(port, "DELETE", &format!("/api/themes/{id}?key={key}"), &format!("127.0.0.1:{port}"), "").await;
    assert_eq!(parse(&del).at("ok"), true);
    assert!(engine.with(|c| c.themes.get(&id).is_none()));

    // logiciel de stream désactivé, pas de programme de mise à jour : des réponses claires, sans réseau
    let scenes = parse(&get(port, &format!("/api/obs/scenes?key={key}")).await);
    assert_eq!(scenes.at("ok"), false);
    assert!(scenes.at("error").is_string());
    let upd = request(port, "POST", &format!("/api/update/check?key={key}"), &format!("127.0.0.1:{port}"), "").await;
    assert_eq!(upd.status, 400);
    let photo = request(port, "POST", &format!("/api/caster/photo?name=Zoxam&ext=exe&key={key}"), &format!("127.0.0.1:{port}"), "MZ").await;
    assert_eq!(photo.status, 400);

    server.stop().await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(), "port libéré");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn websocket_origine_ordre_et_diffusion() {
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let (engine, server, _dir) = serve().await;
    let port = server.port;
    let key = engine.with(|c| c.store.settings().str_at("apiKey").to_owned());

    let connect = |origin: Option<String>, query: String| {
        let mut req = format!("ws://127.0.0.1:{port}/ws{query}").into_client_request().unwrap();
        if let Some(o) = origin {
            req.headers_mut().insert("origin", o.parse().unwrap());
        }
        tokio_tungstenite::connect_async(req)
    };
    let read = |m: Message| -> Value { serde_json::from_str(m.to_text().unwrap_or("{}")).unwrap_or_default() };

    // un site extérieur est refusé
    assert!(connect(Some("https://evil.example".into()), String::new()).await.is_err());

    // nos pages : state puis config (pas de dashboard sans clé)
    let (mut ws, _) = connect(Some(format!("http://127.0.0.1:{port}")), String::new()).await.expect("accepté");
    assert_eq!(read(ws.next().await.unwrap().unwrap()).at("type"), "state");
    assert_eq!(read(ws.next().await.unwrap().unwrap()).at("type"), "config");

    // tableau de bord avec la clé : state, config, dashboard
    let (mut dash, _) = connect(None, format!("?role=dashboard&key={key}")).await.expect("accepté");
    let mut types = Vec::new();
    for _ in 0..3 {
        types.push(read(dash.next().await.unwrap().unwrap()).str_at("type").to_owned());
    }
    assert_eq!(types, ["state", "config", "dashboard"]);

    // un overlay qui s'annonce apparaît dans la liste des overlays ouverts
    ws.send(Message::text(r#"{"type":"hello","overlay":"counter"}"#)).await.unwrap();
    for _ in 0..50 {
        if engine.hub().overlay_clients().get("counter") == Some(&json!(1)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(engine.hub().overlay_clients().get("counter"), Some(&json!(1)));

    // une alerte de test arrive aux overlays
    let r = engine.with(|c| c.action("test", &Map::from_iter([("type".to_owned(), json!("win"))])));
    assert_eq!(r.at("ok"), true);
    let mut got_alert = false;
    for _ in 0..5 {
        let Ok(Some(Ok(m))) = tokio::time::timeout(std::time::Duration::from_secs(2), ws.next()).await else { break };
        if read(m).at("type") == "alert" {
            got_alert = true;
            break;
        }
    }
    assert!(got_alert, "alerte reçue par l'overlay");

    drop(ws);
    server.stop().await;
}
