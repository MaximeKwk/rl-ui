//! Galerie de thèmes de la communauté : le client de l'app (copie de `core/market.js`).
//!
//! Le site de la galerie publie un catalogue : la liste des thèmes composés (format 2 : des données et des images,
//! jamais de code) et, pour chacun, ses fichiers avec leur taille et leur empreinte. L'app télécharge, vérifie chaque
//! fichier, puis passe le thème par le même contrôle que tout thème composé avant de l'installer.
//! Ce que l'app envoie : rien pour parcourir ; à l'installation d'un thème, son identifiant (compteur du site).

use crate::compose;
use crate::fetch::{Fetch, FetchError, Request, encode_uri_component};
use crate::jsval::{self, to_js_string, to_number, truthy};
use crate::store::Store;
use crate::theme_format::{self, GALLERY, ThemeFile, cmp_version, image_kind, is_composed_file, is_image_file, review, slug_v};
use crate::themes::ThemeManager;
use crate::tr;
use crate::util::{js_round, now_ms, num_value};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use url::Url;

pub const CATALOG_FORMAT: i64 = 1;
pub const OFFICIAL: &str = "https://kydora.net/marketplace/api/catalog.json";

pub struct MarketLimits {
    pub catalog: usize,
    pub file: usize,
    pub total: usize,
    pub files: usize,
    pub themes: usize,
}
pub const LIMITS: MarketLimits = MarketLimits { catalog: 4 * 1024 * 1024, file: GALLERY.file, total: GALLERY.total, files: GALLERY.files, themes: 2000 };
const CACHE_MS: i64 = 10 * 60_000;
const PREVIEW_CACHE: usize = 24 * 1024 * 1024;

fn mime(kind: &str) -> &'static str {
    match kind {
        "png" => "image/png",
        "jpg" => "image/jpeg",
        "gif" => "image/gif",
        _ => "image/webp",
    }
}

/// `Math.max(0, Math.round(Number(v) || 0))`
fn count(v: Option<&Value>) -> Value {
    let n = to_number(v);
    num_value(js_round(if n.is_nan() { 0.0 } else { n }).max(0.0))
}

fn sha_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

fn is_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_day(v: Option<&Value>) -> Option<String> {
    let s = v.and_then(Value::as_str)?;
    let b = s.as_bytes();
    (b.len() == 10 && b[4] == b'-' && b[7] == b'-' && b.iter().enumerate().all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit())).then(|| s.to_owned())
}

pub fn default_url() -> &'static str {
    OFFICIAL
}

/// Seules des adresses https sont lues (et http sur ce PC, pour les essais).
pub fn allowed_url(u: &str) -> bool {
    match Url::parse(u) {
        Ok(url) => url.scheme() == "https" || (url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1") | Some("localhost"))),
        Err(_) => false,
    }
}

/// Une page que le catalogue donne à ouvrir : seulement sur le site du catalogue (`''` sinon).
pub fn site_page(u: Option<&Value>, base: &str) -> String {
    let Some(u) = u.and_then(Value::as_str).filter(|u| !u.is_empty()) else { return String::new() };
    let Ok(b) = Url::parse(base) else { return String::new() };
    match b.join(u) {
        Ok(url) if allowed_url(url.as_str()) && url.origin() == b.origin() && url.username().is_empty() && url.password().is_none() => url.to_string(),
        _ => String::new(),
    }
}

/// Ramène une entrée du catalogue à ce que l'app attend. `None` si elle est inutilisable.
pub fn clean_entry(e: &Value, base: &str) -> Option<Value> {
    let o = e.as_object()?;
    let id = slug_v(o.get("id"));
    if o.get("id").and_then(Value::as_str) != Some(id.as_str()) {
        return None;
    }
    let mut meta = Map::new();
    meta.insert("format".into(), Value::from(theme_format::FORMAT));
    for k in ["name", "author", "version", "description", "tags", "minApp", "translations", "colors"] {
        if let Some(v) = o.get(k) {
            meta.insert(k.into(), v.clone());
        }
    }
    let theme = theme_format::clean_theme(&Value::Object(meta)).ok()?;
    let dir = if truthy(o.get("path")) { to_js_string(o.get("path")) } else { format!("themes/{id}/") };
    let dir_ok = dir.len() > 1 && dir.ends_with('/') && dir.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/'));
    if !dir_ok || dir.contains("..") || dir.starts_with('/') {
        return None;
    }
    let mut files = Vec::new();
    let mut total = 0.0;
    for f in o.get("files").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]).iter().take(LIMITS.files) {
        let size = to_number(f.get("size"));
        if !truthy(Some(f)) || !is_composed_file(&to_js_string(f.get("path"))) || !is_sha(&to_js_string(f.get("sha256"))) || size.is_nan() || size <= 0.0 || size > LIMITS.file as f64 {
            return None;
        }
        total += size;
        files.push(json!({ "path": to_js_string(f.get("path")), "size": num_value(size), "sha256": to_js_string(f.get("sha256")) }));
    }
    if !files.iter().any(|f| f["path"] == "theme.json") || total > LIMITS.total as f64 {
        return None;
    }
    let empty = json!({});
    let loc = theme.get("translations").and_then(|t| t.get(crate::i18n::lang().code())).unwrap_or(&empty);
    let b = Url::parse(base).ok()?;
    let root = b.join(&dir).ok()?;
    if root.origin() != b.origin() {
        return None;
    }
    let root = root.to_string();
    let preview = if files.iter().any(|f| f["path"] == "preview.png") { format!("{root}preview.png") } else { String::new() };
    let draws: Vec<&str> = std::iter::once("counter")
        .chain(compose::KINDS.iter().copied().filter(|k| *k != "counter" && o.get("draws").and_then(Value::as_array).is_some_and(|d| d.iter().any(|x| x.as_str() == Some(*k)))))
        .collect();
    let pick = |k: &str| if truthy(loc.get(k)) { loc[k].clone() } else { theme[k].clone() };
    Some(json!({
        "id": id,
        "name": pick("name"),
        "author": theme["author"],
        "version": theme["version"],
        "description": pick("description"),
        "tags": theme["tags"],
        "minApp": theme["minApp"],
        "size": num_value(total),
        "files": files,
        "root": root,
        "preview": preview,
        "colors": theme["colors"],
        "likes": count(o.get("likes")),
        "installs": count(o.get("installs")),
        "featured": truthy(o.get("featured")),
        "draws": draws,
        "page": site_page(o.get("page"), base),
        "added": is_day(o.get("added")).unwrap_or_default(),
        "updated": is_day(o.get("updated")).unwrap_or_default(),
    }))
}

/// Entrée de catalogue d'un thème à partir de ses fichiers (le site fabrique les siennes de la même façon).
/// `extra` : `{ added, updated, likes, installs, page, path }` facultatifs.
pub fn entry_from_files(id: &str, files: &[ThemeFile], extra: &Value) -> Result<Value, String> {
    let manifest = files.iter().find(|f| f.path == "theme.json").ok_or("no-manifest")?;
    let theme = theme_format::clean_theme(&jsval::parse(&manifest.data).ok_or("unreadable")?)?;
    let today = crate::util::iso_string(now_ms())[..10].to_owned();
    let ex = |k: &str, def: Value| jsval::or_val(extra.get(k), def);
    let mut list: Vec<Value> = files.iter().map(|f| json!({ "path": f.path, "size": f.data.len(), "sha256": sha_hex(&f.data) })).collect();
    list.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    let mut out = Map::new();
    for (k, v) in [
        ("id", json!(id)),
        ("name", theme["name"].clone()),
        ("author", theme["author"].clone()),
        ("version", theme["version"].clone()),
        ("description", theme["description"].clone()),
        ("tags", theme["tags"].clone()),
        ("minApp", theme["minApp"].clone()),
        ("colors", theme["colors"].clone()),
    ] {
        out.insert(k.into(), v);
    }
    if let Some(t) = theme.get("translations") {
        out.insert("translations".into(), t.clone());
    }
    out.insert("added".into(), ex("added", json!(today)));
    out.insert("updated".into(), ex("updated", json!(today)));
    out.insert("likes".into(), ex("likes", json!(0)));
    out.insert("installs".into(), ex("installs", json!(0)));
    out.insert("page".into(), ex("page", json!("")));
    out.insert("draws".into(), json!(compose::KINDS.iter().filter(|k| truthy(theme.get(**k))).collect::<Vec<_>>()));
    out.insert("path".into(), ex("path", json!(format!("themes/{id}/"))));
    out.insert("files".into(), Value::Array(list));
    Ok(Value::Object(out))
}

/// Ce que la galerie lit et écrit du magasin de données : l'adresse d'essai (`settings.market.url`)
/// et `data.market` (`{ installed: { id: { theme, version, at } }, favorites: [id] }`).
pub trait MarketStore: Send + Sync {
    fn custom_url(&self) -> String;
    fn market(&self) -> Value;
    /// Remplace `data.market` ; `save` : programmer l'écriture de data.json.
    fn set_market(&self, market: Value, save: bool);
}

impl MarketStore for Mutex<Store> {
    fn custom_url(&self) -> String {
        let s = self.lock().unwrap_or_else(|e| e.into_inner());
        s.settings().get("market").and_then(|m| m.get("url")).and_then(Value::as_str).unwrap_or("").to_owned()
    }
    fn market(&self) -> Value {
        self.lock().unwrap_or_else(|e| e.into_inner()).data.market.clone()
    }
    fn set_market(&self, market: Value, save: bool) {
        let mut s = self.lock().unwrap_or_else(|e| e.into_inner());
        s.data.market = market;
        if save {
            s.save();
        }
    }
}

/// Catalogue lu (ou l'erreur rencontrée).
#[derive(Clone, Debug, PartialEq)]
pub struct Catalog {
    pub ok: bool,
    pub themes: Vec<Value>,
    pub site: String,
    pub submit: String,
    /// Adresse qui compte une installation (`__ID__` à remplacer), ou `''`.
    pub stats: String,
    pub error: String,
    pub fetched_at: i64,
}

struct Cache {
    url: String,
    lang: &'static str,
    at: i64,
    data: Catalog,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketFile {
    pub data: Vec<u8>,
    pub mime: &'static str,
}

type Pending = Arc<tokio::sync::OnceCell<Option<MarketFile>>>;

pub struct Market {
    store: Arc<dyn MarketStore>,
    themes: Arc<ThemeManager>,
    version: String,
    fetch: Arc<dyn Fetch>,
    cache: Mutex<Option<Cache>>,
    /// Images déjà téléchargées pour les aperçus (empreinte → fichier), dans l'ordre d'arrivée.
    files: Mutex<Vec<(String, MarketFile)>>,
    pending: Mutex<HashMap<String, Pending>>,
    live: Mutex<HashMap<String, Value>>,
}

/// Lecture d'une adresse de la galerie, avec les mêmes messages d'erreur que la v2.
async fn get_url(fetch: &dyn Fetch, version: &str, url: &str, limit: usize, method: &str) -> Result<Vec<u8>, String> {
    if !allowed_url(url) {
        return Err(tr!("s.mk.badUrl"));
    }
    let req = Request { method: method.into(), url: url.into(), limit: Some(limit), timeout: Some(Duration::from_secs(15)), ..Request::default() }.header("User-Agent", format!("RL-UI/{version}"));
    let r = match fetch.fetch(req).await {
        Ok(r) => r,
        Err(FetchError::Timeout) => return Err(tr!("s.mk.timeout")),
        Err(FetchError::Network(_)) => return Err(tr!("s.mk.offline")),
    };
    if !r.ok() {
        return Err(if r.status == 404 { tr!("s.mk.notFound") } else { tr!("s.mk.http", n = r.status) });
    }
    let len = r.header("content-length").map(jsval::str_to_number).filter(|n| !n.is_nan()).unwrap_or(0.0);
    if len > limit as f64 || r.body.len() > limit {
        return Err(tr!("s.mk.tooBig"));
    }
    Ok(r.body)
}

fn file_url(root: &str, path: &str) -> String {
    format!("{root}{}", path.split('/').map(encode_uri_component).collect::<Vec<_>>().join("/"))
}

impl Market {
    pub fn new(store: Arc<dyn MarketStore>, themes: Arc<ThemeManager>, version: &str, fetch: Arc<dyn Fetch>) -> Market {
        // data.market toujours dans sa forme (comme la v2, sans écrire tout de suite)
        let mut m = store.market();
        if !m.is_object() {
            m = json!({});
        }
        if !m.get("installed").is_some_and(Value::is_object) {
            m["installed"] = json!({});
        }
        if !m.get("favorites").is_some_and(Value::is_array) {
            m["favorites"] = json!([]);
        }
        store.set_market(m, false);
        Market { store, themes, version: version.into(), fetch, cache: Mutex::new(None), files: Mutex::new(Vec::new()), pending: Mutex::new(HashMap::new()), live: Mutex::new(HashMap::new()) }
    }

    /// Adresse d'essai : réglage `market.url`, ou variable `RLUI_MARKET` au lancement (`''` = site officiel).
    pub fn custom(&self) -> String {
        let c = self.store.custom_url();
        if !c.is_empty() { c } else { std::env::var("RLUI_MARKET").unwrap_or_default() }
    }

    pub fn url(&self) -> String {
        let c = self.custom();
        if c.is_empty() { default_url().into() } else { c }
    }

    async fn get(&self, url: &str, limit: usize) -> Result<Vec<u8>, String> {
        get_url(&*self.fetch, &self.version, url, limit, "GET").await
    }

    /// Lit le catalogue (gardé dix minutes ; un échec, trente secondes).
    pub async fn catalog(&self, force: bool) -> Catalog {
        let url = self.url();
        let lang = crate::i18n::lang().code();
        if !force
            && let Some(c) = self.cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
            && c.url == url
            && c.lang == lang
            && now_ms() - c.at < CACHE_MS
        {
            return c.data.clone();
        }
        let data = match self.read_catalog(&url).await {
            Ok(c) => c,
            Err(error) => Catalog { ok: false, themes: vec![], site: String::new(), submit: String::new(), stats: String::new(), error, fetched_at: now_ms() },
        };
        let at = if data.ok { now_ms() } else { now_ms() - CACHE_MS + 30_000 };
        *self.cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(Cache { url, lang, at, data: data.clone() });
        data
    }

    async fn read_catalog(&self, url: &str) -> Result<Catalog, String> {
        let raw = jsval::parse(&self.get(url, LIMITS.catalog).await?).ok_or_else(|| tr!("s.mk.badCatalog"))?;
        let list = raw.get("themes").and_then(Value::as_array);
        if !truthy(Some(&raw)) || to_number(raw.get("format")) != CATALOG_FORMAT as f64 || list.is_none() {
            return Err(tr!("s.mk.badCatalog"));
        }
        let mut themes: Vec<Value> = Vec::new();
        for e in list.into_iter().flatten().take(LIMITS.themes) {
            if let Some(c) = clean_entry(e, url)
                && !themes.iter().any(|t| t["id"] == c["id"])
            {
                themes.push(c);
            }
        }
        // adresses que le site donne : son accueil, la page pour publier, et celle qui compte une installation
        let stats = match raw.get("installed").and_then(Value::as_str) {
            Some(s) if s.contains("{id}") => site_page(Some(&Value::from(s.replacen("{id}", "__ID__", 1))), url),
            _ => String::new(),
        };
        Ok(Catalog { ok: true, themes, site: site_page(raw.get("site"), url), submit: site_page(raw.get("submit"), url), stats, error: String::new(), fetched_at: now_ms() })
    }

    /// Catalogue + ce qu'on en sait ici : installé, à jour, compatible, favori (sans aucune adresse à contacter).
    pub async fn view(&self, force: bool) -> Value {
        let cat = self.catalog(force).await;
        let market = self.store.market();
        let inst = market.get("installed").cloned().unwrap_or_default();
        let fav: Vec<Value> = market.get("favorites").and_then(Value::as_array).cloned().unwrap_or_default();
        let themes: Vec<Value> = cat
            .themes
            .iter()
            .map(|e| {
                let mut m = e.as_object().cloned().unwrap_or_default();
                let preview = m.shift_remove("preview");
                m.shift_remove("files");
                m.shift_remove("root");
                let id = e["id"].as_str().unwrap_or("");
                let mine = inst.get(id).filter(|v| truthy(Some(v)));
                let local = mine.and_then(|m| m.get("theme")).and_then(Value::as_str).and_then(|t| self.themes.get(t));
                let mine_version = mine.map(|m| to_js_string(m.get("version"))).unwrap_or_default();
                let ev = e["version"].as_str().unwrap_or("");
                m.insert("hasPreview".into(), Value::from(truthy(preview.as_ref())));
                m.insert("installed".into(), if local.is_some() { mine.and_then(|m| m.get("version")).cloned().unwrap_or(Value::Null) } else { Value::Null });
                m.insert("themeId".into(), local.as_ref().map_or(Value::Null, |l| Value::from(l.id.clone())));
                m.insert("update".into(), Value::from(local.is_some() && cmp_version(ev, &mine_version) > 0.0));
                m.insert("compatible".into(), Value::from(cmp_version(&self.version, e["minApp"].as_str().unwrap_or("")) >= 0.0));
                m.insert("favorite".into(), Value::from(fav.iter().any(|f| f.as_str() == Some(id))));
                Value::Object(m)
            })
            .collect();
        let host = Url::parse(&self.url()).ok().map(|u| format!("{}{}", u.host_str().unwrap_or(""), u.port().map(|p| format!(":{p}")).unwrap_or_default())).unwrap_or_default();
        json!({
            "ok": cat.ok, "error": cat.error, "themes": themes, "site": cat.site, "submit": cat.submit, "host": host,
            "official": self.custom().is_empty(), "appVersion": self.version, "fetchedAt": cat.fetched_at,
        })
    }

    fn entry(cat: &Catalog, id: &str) -> Option<Value> {
        cat.themes.iter().find(|x| x["id"] == id).cloned()
    }

    /// Télécharge un thème du catalogue, vérifie chaque fichier (taille, empreinte), contrôle le thème, puis l'installe.
    /// Renvoie `{ id, name, version, updated }`.
    pub async fn install(&self, id: &str) -> Result<Value, String> {
        let cat = self.catalog(false).await;
        let e = Self::entry(&cat, id).ok_or_else(|| tr!("s.mk.unknown"))?;
        let min_app = e["minApp"].as_str().unwrap_or("");
        if cmp_version(&self.version, min_app) < 0.0 {
            return Err(tr!("s.mk.needsApp", v = min_app));
        }
        let root = e["root"].as_str().unwrap_or("");
        let mut files = Vec::new();
        for f in e["files"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let path = f["path"].as_str().unwrap_or("");
            let data = self.get(&file_url(root, path), LIMITS.file).await?;
            let bad = data.len() as f64 != to_number(f.get("size")) || sha_hex(&data) != f["sha256"].as_str().unwrap_or("") || (is_image_file(path) && image_kind(&data).is_none());
            if bad {
                return Err(tr!("s.mk.corrupt", f = path));
            }
            files.push(ThemeFile::new(path, data));
        }
        // le même contrôle que celui passé pour entrer dans la galerie : rien hors format, images présentes, pas trop lourd
        let chk = review(&files, Some(&self.version));
        let blocking: Vec<&String> = chk.problems.iter().filter(|p| !matches!(p.as_str(), "author" | "description" | "no-preview")).collect();
        if !blocking.is_empty() {
            let p = blocking.iter().take(3).map(|s| s.as_str()).collect::<Vec<_>>().join(", ");
            return Err(tr!("s.mk.rejected", p = p));
        }
        let market = self.store.market();
        let prev_theme = market.get("installed").and_then(|i| i.get(id)).and_then(|p| p.get("theme")).and_then(Value::as_str).map(str::to_owned);
        let kept = prev_theme.as_deref().and_then(|t| self.themes.get(t)).is_some();
        let r = self.themes.install_files(&files, if kept { prev_theme.as_deref() } else { None }, id)?;
        let mut market = self.store.market();
        market["installed"][id] = json!({ "theme": r.id, "version": e["version"], "at": now_ms() });
        self.store.set_market(market, true);
        // première installation : le site la compte (seul l'identifiant du thème part, sans attendre la réponse)
        if !kept && !cat.stats.is_empty() {
            let (fetch, version, url) = (self.fetch.clone(), self.version.clone(), cat.stats.replacen("__ID__", &encode_uri_component(id), 1));
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                h.spawn(async move {
                    let _ = get_url(&*fetch, &version, &url, 4096, "POST").await;
                });
            }
        }
        Ok(json!({ "id": r.id, "name": e["name"], "version": e["version"], "updated": kept }))
    }

    /// Une image d'un thème du catalogue (aperçu, images de la composition), vérifiée comme à l'installation.
    /// Le tableau de bord passe par ici : il ne parle jamais lui-même à un autre site.
    pub async fn file(&self, id: &str, rel: &str) -> Option<MarketFile> {
        let cat = self.catalog(false).await;
        let e = Self::entry(&cat, id)?;
        let f = e["files"].as_array()?.iter().find(|x| x["path"] == rel && is_image_file(rel))?.clone();
        let sha = f["sha256"].as_str()?.to_owned();
        if let Some((_, hit)) = self.files.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(k, _)| *k == sha) {
            return Some(hit.clone());
        }
        let cell = self.pending.lock().unwrap_or_else(|e| e.into_inner()).entry(sha.clone()).or_default().clone();
        let out = cell
            .get_or_init(|| async {
                let data = self.get(&file_url(e["root"].as_str().unwrap_or(""), rel), LIMITS.file).await.ok()?;
                let kind = image_kind(&data)?;
                if data.len() as f64 != to_number(f.get("size")) || sha_hex(&data) != sha {
                    return None;
                }
                let out = MarketFile { data, mime: mime(kind) };
                let mut files = self.files.lock().unwrap_or_else(|e| e.into_inner());
                files.push((sha.clone(), out.clone()));
                // (les plus anciennes sortent quand la réserve est pleine)
                let mut total: usize = files.iter().map(|(_, v)| v.data.len()).sum();
                while total > PREVIEW_CACHE && !files.is_empty() {
                    total -= files.remove(0).1.data.len();
                }
                Some(out)
            })
            .await
            .clone();
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(&sha);
        out
    }

    /// La composition d'un thème du catalogue (pour l'afficher avant de l'installer), vérifiée et nettoyée :
    /// `{ id, colors, counter, compose, images }`.
    pub async fn theme(&self, id: &str) -> Option<Value> {
        let cat = self.catalog(false).await;
        let e = Self::entry(&cat, id)?;
        let f = e["files"].as_array()?.iter().find(|x| x["path"] == "theme.json")?.clone();
        let key = format!("t:{}", f["sha256"].as_str()?);
        if let Some(v) = self.live.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
            return Some(v.clone());
        }
        let data = self.get(&format!("{}theme.json", e["root"].as_str()?), LIMITS.file).await.ok()?;
        if data.len() as f64 != to_number(f.get("size")) || sha_hex(&data) != f["sha256"].as_str()? {
            return None;
        }
        let t = theme_format::clean_theme(&jsval::parse(&data)?).ok()?;
        let compose: Map<String, Value> = compose::KINDS.iter().filter(|k| truthy(t.get(**k))).map(|k| ((*k).to_owned(), t[*k].clone())).collect();
        let images: Vec<Value> = e["files"].as_array()?.iter().filter(|x| x["path"].as_str().is_some_and(|p| p.starts_with("images/"))).map(|x| x["path"].clone()).collect();
        let out = json!({ "id": id, "colors": t["colors"], "counter": t["counter"], "compose": compose, "images": images });
        self.live.lock().unwrap_or_else(|e| e.into_inner()).insert(key, out.clone());
        Some(out)
    }

    /// Pages que le catalogue donne à ouvrir dans le navigateur (le site, la page d'un thème, celle pour publier).
    pub fn can_open(&self, url: &str) -> bool {
        let c = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let Some(d) = c.as_ref().map(|c| &c.data) else { return false };
        d.ok && !url.is_empty() && (d.site == url || d.submit == url || d.themes.iter().any(|x| x["page"] == url))
    }

    /// Ajoute ou retire un favori (gardés sur ce PC, 200 au plus).
    pub fn favorite(&self, id: &str, on: bool) -> bool {
        let mut market = self.store.market();
        let mut set: Vec<String> = market["favorites"].as_array().map(|a| a.iter().map(|v| to_js_string(Some(v))).collect()).unwrap_or_default();
        let mut uniq: Vec<String> = Vec::new();
        for s in set.drain(..) {
            if !uniq.contains(&s) {
                uniq.push(s);
            }
        }
        if on {
            if !uniq.iter().any(|s| s == id) {
                uniq.push(id.into());
            }
        } else {
            uniq.retain(|s| s != id);
        }
        let skip = uniq.len().saturating_sub(200);
        market["favorites"] = json!(uniq[skip..]);
        self.store.set_market(market, true);
        on
    }

    /// Un thème supprimé n'est plus « installé ».
    pub fn forget(&self, theme_id: &str) {
        let mut market = self.store.market();
        if let Some(inst) = market.get_mut("installed").and_then(Value::as_object_mut) {
            inst.retain(|_, v| v.get("theme").and_then(Value::as_str) != Some(theme_id));
        }
        self.store.set_market(market, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::{FetchFuture, Response};
    use crate::i18n::{Lang, set_thread_lang};
    use crate::theme_starters::starter;
    use crate::themes::tests::{PNG, Tmp, builtin};
    use crate::vault::Vault;
    use std::path::{Path, PathBuf};

    type Tamper = fn(&str, Vec<u8>) -> Vec<u8>;

    /// Faux site de galerie : sert un dossier pour `http://127.0.0.1:1/…`, note chaque requête.
    struct FakeSite {
        dir: PathBuf,
        hits: Mutex<Vec<String>>,
        tamper: Option<Tamper>,
        offline: bool,
    }

    const BASE: &str = "http://127.0.0.1:1/";

    impl Fetch for FakeSite {
        fn fetch(&self, req: Request) -> FetchFuture<'_> {
            Box::pin(async move {
                if self.offline {
                    return Err(FetchError::Network("connexion refusée".into()));
                }
                let rel: String = req.url.strip_prefix(BASE).unwrap_or("").split('?').next().unwrap_or("").to_owned();
                let rel = url::form_urlencoded::parse(format!("x={}", rel.replace('+', "%2B")).as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default();
                self.hits.lock().unwrap().push(if req.method == "GET" { rel.clone() } else { format!("{} {rel}", req.method) });
                if req.method == "POST" {
                    return Ok(Response { status: 200, headers: vec![], body: br#"{"ok":true}"#.to_vec() });
                }
                let f = self.dir.join(&rel);
                if rel.contains("..") || !f.is_file() {
                    return Ok(Response { status: 404, headers: vec![], body: b"nope".to_vec() });
                }
                let mut data = std::fs::read(&f).unwrap();
                if let Some(t) = self.tamper {
                    data = t(&rel, data);
                }
                Ok(Response { status: 200, headers: vec![("Content-Length".into(), data.len().to_string())], body: data })
            })
        }
    }

    fn site(dir: &Path) -> Arc<FakeSite> {
        Arc::new(FakeSite { dir: dir.to_path_buf(), hits: Mutex::new(vec![]), tamper: None, offline: false })
    }

    struct Setup {
        store: Arc<Mutex<Store>>,
        themes: Arc<ThemeManager>,
        market: Market,
        _tmp: (Tmp, Tmp),
    }

    fn setup(url: &str, version: &str, fetch: Arc<dyn Fetch>) -> Setup {
        let (d, t) = (Tmp::new("rlui-mk-data-"), Tmp::new("rlui-mk-themes-"));
        let mut st = Store::open(&d.0, Vault::none());
        st.settings_mut()["market"]["url"] = json!(url);
        let store = Arc::new(Mutex::new(st));
        let themes = Arc::new(ThemeManager::new(builtin(), &t.0).0);
        let market = Market::new(store.clone(), themes.clone(), version, fetch);
        Setup { store, themes, market, _tmp: (d, t) }
    }

    fn theme_json(over: Value) -> Vec<u8> {
        let base = json!({ "format": 2, "name": "Essai", "author": "Moi", "description": "Un thème pour les tests.", "version": "1.0.0", "counter": { "width": 400, "height": 100, "elements": [{ "type": "value", "bind": "wins", "x": 0, "y": 0, "w": 100, "h": 40 }] } });
        jsval::stringify(&theme_format::clean_theme(&jsval::spread(&base, &over)).unwrap()).into_bytes()
    }

    /// Une galerie d'essai : un dossier avec catalog.json et themes/<id>/…
    fn gallery(dir: &Path, themes: &[(&str, Vec<ThemeFile>)], patch: impl Fn(Value) -> Value) {
        let mut entries = Vec::new();
        for (id, files) in themes {
            for f in files {
                let p = dir.join("themes").join(id).join(&f.path);
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, &f.data).unwrap();
            }
            entries.push(entry_from_files(id, files, &json!({})).unwrap());
        }
        std::fs::write(dir.join("catalog.json"), jsval::stringify(&patch(json!({ "format": CATALOG_FORMAT, "themes": entries })))).unwrap();
    }

    fn site_gallery(dir: &Path) {
        let logo = [&PNG[..], b"logo"].concat();
        gallery(
            dir,
            &[
                (
                    "neon-night",
                    vec![
                        ThemeFile::new(
                            "theme.json",
                            theme_json(
                                json!({ "name": "Neon Night", "tags": ["neon", "dark"], "colors": { "win": "#3dffd0", "loss": "#ff4fa8", "ot": "#ffe04d" }, "translations": { "fr": { "name": "Nuit néon", "description": "Une plaque sombre." } }, "counter": starter("signature", &compose::tr_keys) }),
                            ),
                        ),
                        ThemeFile::new("preview.png", PNG.to_vec()),
                        ThemeFile::new("images/logo.png", logo),
                    ],
                ),
                (
                    "arcade",
                    vec![
                        ThemeFile::new("theme.json", theme_json(json!({ "name": "Arcade", "tags": ["retro"], "counter": starter("bar", &compose::tr_keys) }))),
                        ThemeFile::new("preview.png", PNG.to_vec()),
                    ],
                ),
            ],
            |c| {
                let themes: Vec<Value> = c["themes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| jsval::spread(t, &json!({ "page": format!("../theme/{}", t["id"].as_str().unwrap()), "likes": if t["id"] == "arcade" { 12 } else { 3 }, "installs": 40 })))
                    .collect();
                jsval::spread(&c, &json!({ "site": "./..", "submit": "../publish", "installed": "themes/{id}/installed", "themes": themes }))
            },
        );
    }

    #[test]
    fn adresses_https_seulement_et_pages_du_site() {
        assert!(allowed_url("https://raw.githubusercontent.com/x/y/main/catalog.json"));
        assert!(allowed_url("http://127.0.0.1:8080/catalog.json"));
        assert!(!allowed_url("http://example.com/catalog.json"));
        assert!(!allowed_url("file:///etc/passwd"));
        assert!(!allowed_url("javascript:alert(1)"));
        assert_eq!(default_url(), "https://kydora.net/marketplace/api/catalog.json");
        let base = "https://kydora.net/marketplace/api/catalog.json";
        let sp = |u: &str| site_page(Some(&json!(u)), base);
        assert_eq!(sp("../theme/neon"), "https://kydora.net/marketplace/theme/neon");
        assert_eq!(sp("https://kydora.net/marketplace/publish"), "https://kydora.net/marketplace/publish");
        assert_eq!(sp("https://evil.example/login"), "");
        assert_eq!(sp("//evil.example/x"), "");
        assert_eq!(sp("javascript:alert(1)"), "");
        assert_eq!(sp("https://user:pass@kydora.net/x"), "");
        assert_eq!(sp(""), "");
    }

    #[test]
    fn entree_du_catalogue_hors_cadre_ignoree() {
        set_thread_lang(Some(Lang::En));
        let files = vec![ThemeFile::new("theme.json", theme_json(json!({}))), ThemeFile::new("preview.png", PNG.to_vec())];
        let good = entry_from_files("essai", &files, &json!({})).unwrap();
        let base = "https://example.org/gal/catalog.json";
        let ok = clean_entry(&good, base).unwrap();
        assert_eq!(ok["root"], "https://example.org/gal/themes/essai/");
        assert_eq!(ok["size"], json!(files[0].data.len() + PNG.len()));
        let bad = |patch: Value| clean_entry(&jsval::spread(&good, &patch), base);
        let fl = |extra: Value| {
            let mut v = good["files"].as_array().unwrap().clone();
            v.push(extra);
            json!({ "files": v })
        };
        assert!(bad(json!({ "id": "../essai" })).is_none());
        assert!(bad(json!({ "id": "Essai" })).is_none());
        assert!(bad(json!({ "path": "../../ailleurs/" })).is_none());
        assert!(bad(json!({ "path": "https://evil.example/t/" })).is_none());
        assert!(bad(json!({ "path": "/ailleurs/" })).is_none());
        let a64 = "a".repeat(64);
        assert!(bad(fl(json!({ "path": "theme.css", "size": 10, "sha256": a64 }))).is_none(), "pas de feuille de style");
        assert!(bad(fl(json!({ "path": "run.js", "size": 10, "sha256": a64 }))).is_none(), "pas de script");
        assert!(bad(fl(json!({ "path": "../x.png", "size": 10, "sha256": a64 }))).is_none());
        let map_files = |f: &dyn Fn(Value) -> Value| json!({ "files": good["files"].as_array().unwrap().iter().cloned().map(f).collect::<Vec<_>>() });
        assert!(bad(map_files(&|f| jsval::spread(&f, &json!({ "sha256": "xyz" })))).is_none());
        assert!(bad(json!({ "files": good["files"].as_array().unwrap().iter().filter(|f| f["path"] != "theme.json").cloned().collect::<Vec<_>>() })).is_none(), "pas de thème sans theme.json");
        assert!(bad(map_files(&|f| jsval::spread(&f, &json!({ "size": 50 * 1024 * 1024 })))).is_none(), "fichier trop lourd");
        assert_eq!(bad(json!({ "page": "https://evil.example/login" })).unwrap()["page"], "");
        assert_eq!(bad(json!({ "page": "https://example.org/gal/theme/essai" })).unwrap()["page"], "https://example.org/gal/theme/essai");
        assert_eq!(bad(json!({ "likes": -4 })).unwrap()["likes"], 0);
        assert_eq!(bad(json!({ "installs": "1250" })).unwrap()["installs"], 1250);
        assert_eq!(bad(json!({ "name": "x".repeat(500) })).unwrap()["name"].as_str().unwrap().len(), 60);
        assert_eq!(bad(json!({ "tags": ["neon", "pas-une-categorie", "<script>"] })).unwrap()["tags"], json!(["neon"]));
    }

    #[tokio::test]
    async fn parcourir_installer_mettre_a_jour_favoris() {
        set_thread_lang(Some(Lang::En));
        let g = Tmp::new("rlui-mk-gal-");
        let api = g.0.join("api");
        std::fs::create_dir_all(&api).unwrap();
        site_gallery(&api);
        let fake = site(&g.0);
        let url = format!("{BASE}api/catalog.json");
        let root = BASE.trim_end_matches('/');
        let s = setup(&url, "2.0.0-beta.1", fake.clone());
        set_thread_lang(Some(Lang::Fr));
        let v = s.market.view(false).await;
        set_thread_lang(Some(Lang::En));
        assert!(v["ok"].as_bool().unwrap(), "{}", v["error"]);
        assert_eq!(v["official"], false);
        let neon = v["themes"].as_array().unwrap().iter().find(|t| t["id"] == "neon-night").unwrap().clone();
        assert_eq!(neon["name"], "Nuit néon", "nom dans la langue de l'app");
        assert!(neon["compatible"] == true && neon["hasPreview"] == true && neon["installed"].is_null() && neon["favorite"] == false);
        assert_eq!([&neon["likes"], &neon["installs"], &neon["page"]], [&json!(3), &json!(40), &json!(format!("{root}/theme/neon-night"))]);
        assert_eq!([&v["site"], &v["submit"]], [&json!(format!("{root}/")), &json!(format!("{root}/publish"))]);
        assert!(s.market.can_open(&format!("{root}/publish")) && s.market.can_open(neon["page"].as_str().unwrap()) && !s.market.can_open(&format!("{root}/admin")));
        assert!(neon.get("files").is_none() && neon.get("root").is_none(), "le tableau de bord ne reçoit aucune adresse à contacter");
        s.market.view(false).await;
        assert_eq!(fake.hits.lock().unwrap().iter().filter(|h| *h == "api/catalog.json").count(), 2, "une lecture par langue, pas plus");

        // aperçu : l'image passe par l'app, vérifiée ; rien d'autre qu'une image ne sort par là
        let img = s.market.file("neon-night", "preview.png").await.unwrap();
        assert_eq!(img.mime, "image/png");
        assert_eq!(img.data, PNG.to_vec());
        assert!(s.market.file("neon-night", "theme.json").await.is_none());
        assert!(s.market.file("neon-night", "../catalog.json").await.is_none());
        let live = s.market.theme("neon-night").await.unwrap();
        assert!(live["counter"]["elements"].as_array().unwrap().len() > 5 && truthy(live["colors"].get("win")));

        let r = s.market.install("neon-night").await.unwrap();
        assert_eq!([&r["id"], &r["version"], &r["updated"]], [&json!("neon-night"), &json!("1.0.0"), &json!(false)]);
        let local = s.themes.get("neon-night").unwrap();
        assert!(local.format == 2 && local.problem.is_empty() && local.has_preview && local.compose.as_ref().unwrap().get("counter").is_some());
        let mut walked = crate::themes::walk(&local.dir);
        walked.sort();
        assert_eq!(walked, ["images/logo.png", "preview.png", "theme.json"]);
        // le site est prévenu de l'installation : l'identifiant du thème, et rien d'autre
        tokio::time::sleep(Duration::from_millis(80)).await;
        let posts = |f: &FakeSite| f.hits.lock().unwrap().iter().filter(|h| h.starts_with("POST")).cloned().collect::<Vec<_>>();
        assert_eq!(posts(&fake), ["POST api/themes/neon-night/installed"]);
        let v = s.market.view(false).await;
        let neon = |v: &Value| v["themes"].as_array().unwrap().iter().find(|t| t["id"] == "neon-night").unwrap().clone();
        assert_eq!(neon(&v)["installed"], "1.0.0");
        assert_eq!(neon(&v)["update"], false);

        // une version plus récente dans le catalogue : proposée en mise à jour, installée au même endroit
        {
            let mut st = s.store.lock().unwrap();
            st.data.market["installed"]["neon-night"]["version"] = json!("0.9.0");
        }
        assert_eq!(neon(&s.market.view(false).await)["update"], true);
        let again = s.market.install("neon-night").await.unwrap();
        assert_eq!([&again["id"], &again["updated"]], [&json!("neon-night"), &json!(true)]);
        assert_eq!(s.themes.list().iter().filter(|t| t.id.starts_with("neon-night")).count(), 1);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(posts(&fake).len(), 1, "une mise à jour ne compte pas comme une installation");

        // favoris : gardés sur ce PC
        s.market.favorite("arcade", true);
        s.market.favorite("arcade", true);
        assert_eq!(s.store.lock().unwrap().data.market["favorites"], json!(["arcade"]));
        let arcade = |v: &Value| v["themes"].as_array().unwrap().iter().find(|t| t["id"] == "arcade").unwrap().clone();
        assert_eq!(arcade(&s.market.view(false).await)["favorite"], true);
        s.market.favorite("arcade", false);
        assert_eq!(s.store.lock().unwrap().data.market["favorites"], json!([]));

        // thème supprimé : il redevient « à installer »
        s.themes.remove("neon-night");
        s.market.forget("neon-night");
        assert!(neon(&s.market.view(false).await)["installed"].is_null());
    }

    #[tokio::test]
    async fn nom_deja_pris_installe_a_cote() {
        set_thread_lang(Some(Lang::En));
        let g = Tmp::new("rlui-mk-gal-");
        site_gallery(&g.0);
        let s = setup(&format!("{BASE}catalog.json"), "2.0.0", site(&g.0));
        assert_eq!(s.themes.create("Arcade", "signature", "").unwrap().0, "arcade");
        assert_eq!(s.market.install("arcade").await.unwrap()["id"], "arcade-2");
        assert!(s.themes.get("arcade").is_some() && s.themes.get("arcade-2").is_some());
    }

    #[tokio::test]
    async fn fichier_modifie_en_route_refuse() {
        set_thread_lang(Some(Lang::En));
        let g = Tmp::new("rlui-mk-gal-");
        gallery(&g.0, &[("essai", vec![ThemeFile::new("theme.json", theme_json(json!({}))), ThemeFile::new("preview.png", PNG.to_vec())])], |c| c);
        let fake = Arc::new(FakeSite {
            dir: g.0.clone(),
            hits: Mutex::new(vec![]),
            tamper: Some(|rel, data| if rel.ends_with("theme.json") { String::from_utf8(data).unwrap().replace("Essai", "Pirat").into_bytes() } else { data }),
            offline: false,
        });
        let s = setup(&format!("{BASE}catalog.json"), "2.0.0", fake);
        assert!(s.market.install("essai").await.unwrap_err().contains("theme.json"));
        assert_eq!(s.themes.list().iter().filter(|t| !t.builtin).count(), 0);
        assert!(s.market.theme("essai").await.is_none(), "pas d'aperçu en direct non plus");
    }

    #[tokio::test]
    async fn theme_hors_format_refuse_meme_avec_de_bonnes_empreintes() {
        set_thread_lang(Some(Lang::En));
        let mut raw: Value = serde_json::from_slice(&theme_json(json!({}))).unwrap();
        raw["counter"]["elements"].as_array_mut().unwrap().push(json!({ "type": "value", "bind": "wins", "x": 0, "y": 0, "w": 10, "h": 10, "style": "position:fixed", "id": "zz" }));
        let g = Tmp::new("rlui-mk-gal-");
        gallery(
            &g.0,
            &[
                ("piege", vec![ThemeFile::new("theme.json", jsval::stringify(&raw).into_bytes()), ThemeFile::new("preview.png", PNG.to_vec())]),
                (
                    "fausse",
                    vec![
                        ThemeFile::new("theme.json", theme_json(json!({ "name": "Fausse image" }))),
                        ThemeFile::new("preview.png", PNG.to_vec()),
                        ThemeFile::new("images/logo.png", b"<script>alert(1)</script>".to_vec()),
                    ],
                ),
                ("futur", vec![ThemeFile::new("theme.json", theme_json(json!({ "name": "Futur", "minApp": "9.0.0" }))), ThemeFile::new("preview.png", PNG.to_vec())]),
            ],
            |c| c,
        );
        let s = setup(&format!("{BASE}catalog.json"), "2.0.0", site(&g.0));
        assert!(s.market.install("piege").await.unwrap_err().contains("adjusted"));
        assert!(s.market.install("fausse").await.unwrap_err().contains("logo.png"));
        let v = s.market.view(false).await;
        assert_eq!(v["themes"].as_array().unwrap().iter().find(|t| t["id"] == "futur").unwrap()["compatible"], false);
        assert!(s.market.install("futur").await.unwrap_err().contains("9.0.0"));
        assert!(s.market.install("inconnu").await.is_err());
        assert_eq!(s.themes.list().iter().filter(|t| !t.builtin).count(), 0);
    }

    #[tokio::test]
    async fn galerie_injoignable_ou_illisible() {
        set_thread_lang(Some(Lang::En));
        let g = Tmp::new("rlui-mk-gal-");
        gallery(&g.0, &[("essai", vec![ThemeFile::new("theme.json", theme_json(json!({}))), ThemeFile::new("preview.png", PNG.to_vec())])], |_| json!({ "format": 99, "themes": [] }));
        let s = setup(&format!("{BASE}catalog.json"), "2.0.0", site(&g.0));
        let v = s.market.view(false).await;
        assert_eq!(v["ok"], false);
        let e = v["error"].as_str().unwrap();
        assert!(!e.is_empty() && !e.starts_with("s.mk."), "{e}");
        let s = setup(&format!("{BASE}absent.json"), "2.0.0", site(&g.0));
        let v = s.market.view(false).await;
        assert!(v["error"].as_str().unwrap().to_lowercase().contains("not found"), "{}", v["error"]);
        let off = Arc::new(FakeSite { dir: g.0.clone(), hits: Mutex::new(vec![]), tamper: None, offline: true });
        let s = setup(&format!("{BASE}catalog.json"), "2.0.0", off);
        let v = s.market.view(false).await;
        assert_eq!(v["ok"], false);
        assert!(v["error"].as_str().unwrap().to_lowercase().contains("unreachable"), "{}", v["error"]);
        assert_eq!(v["themes"], json!([]));
        let s = setup("http://example.com/catalog.json", "2.0.0", site(&g.0));
        assert!(s.market.view(false).await["error"].as_str().unwrap().contains("https"));
    }

    #[tokio::test]
    async fn doublons_et_entrees_inutilisables_ecartes() {
        set_thread_lang(Some(Lang::En));
        let g = Tmp::new("rlui-mk-gal-");
        gallery(
            &g.0,
            &[
                ("un", vec![ThemeFile::new("theme.json", theme_json(json!({ "name": "Un" }))), ThemeFile::new("preview.png", PNG.to_vec())]),
                ("deux", vec![ThemeFile::new("theme.json", theme_json(json!({ "name": "Deux" })))]),
            ],
            |c| {
                let t = c["themes"].as_array().unwrap().clone();
                let mut list = t.clone();
                list.extend([t[0].clone(), json!({ "id": "vide" }), Value::Null, json!("x"), jsval::spread(&t[0], &json!({ "id": "UN MAJUSCULE" }))]);
                jsval::spread(&c, &json!({ "submit": "https://evil.example/phish", "themes": list }))
            },
        );
        let s = setup(&format!("{BASE}catalog.json"), "2.0.0", site(&g.0));
        let v = s.market.view(false).await;
        let ids: Vec<&str> = v["themes"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["un", "deux"]);
        assert_eq!(v["submit"], "", "adresse pour publier : une page du site de la galerie, ou rien");
        assert_eq!(v["themes"][1]["hasPreview"], false);
        assert!(!s.market.can_open("https://evil.example/phish"));
    }
}
