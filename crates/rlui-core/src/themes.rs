//! Thèmes : un dossier avec `theme.json` + `theme.css` + images / polices / sons (copie de `core/themes.js`).
//! - intégrés : `web/themes/<id>` - perso : `<données>/themes/<id>` (modifiables, rechargés en direct)
//!
//! Sécurité : seuls des fichiers « passifs » sont acceptés (aucun script), servis avec une CSP stricte.
//! L'événement `changed` de la v2 arrive sur le canal rendu par [`ThemeManager::new`] (regroupé sur 250 ms).

use crate::compose;
use crate::jsval::{self, to_js_string, truthy};
use crate::theme_format::{self, CheckResult, ThemeFile, image_kind, is_composed_file, slug, slug_v};
use crate::theme_starters::{STARTER_IDS, starter};
use crate::tr;
use crate::zip::{ZipEntry, read_zip, write_zip};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const ALLOWED: &[&str] = &[".json", ".css", ".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".woff2", ".woff", ".ttf", ".otf", ".mp3", ".wav", ".ogg", ".md", ".txt"];
pub const SOUND_TYPES: &[&str] = &["win", "loss", "overtime", "ot_win", "ot_loss", "streak"];
/// Thème par défaut, et celui sur lequel on retombe quand le thème choisi n'existe plus.
pub const DEFAULT_THEME: &str = "signature";
/// Thèmes intégrés des versions 1.x, retirés avec la V2 : un réglage qui les désigne revient au thème par défaut.
pub const RETIRED_THEMES: &[&str] = &["classique", "neon", "or-noir"];

/// `path.extname` : extension du dernier segment (avec le point), `''` pour un fichier caché sans extension.
fn extname(p: &str) -> &str {
    let last = p.rsplit('/').next().unwrap_or(p);
    match last.rfind('.') {
        Some(i) if i > 0 => &last[i..],
        _ => "",
    }
}

/// Chemin relatif sûr (sans remontée, sans fichier caché, d'un type permis), `/` comme séparateur.
pub fn safe_rel(rel: &str) -> Option<String> {
    let r = rel.replace('\\', "/");
    let r = r.trim_start_matches('/');
    if r.is_empty() || r.split('/').any(|p| p == ".." || p.is_empty() || p.starts_with('.')) {
        return None;
    }
    if !ALLOWED.contains(&extname(r).to_lowercase().as_str()) {
        return None;
    }
    Some(r.to_owned())
}

fn safe_rel_v(v: Option<&Value>) -> Option<String> {
    safe_rel(&if truthy(v) { to_js_string(v) } else { String::new() })
}

/// Fichiers d'un dossier, en chemins relatifs avec `/` (dossiers parcourus, liens non suivis).
pub fn walk(dir: &Path) -> Vec<String> {
    fn go(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                go(&p, base, out);
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    go(dir, dir, &mut out);
    out
}

fn read_json(file: &Path) -> Option<Value> {
    jsval::parse(&std::fs::read(file).ok()?)
}

fn write_theme_json(file: &Path, v: &Value) -> std::io::Result<()> {
    crate::store::write_atomic(file, format!("{}\n", jsval::stringify_pretty(v)).as_bytes())
}

/// Remplace le contenu d'un dossier de thème. Tout est d'abord écrit à côté (`.tmp`) : si l'écriture échoue
/// (disque plein…), le thème déjà installé reste tel quel.
fn replace_files(dest: &Path, files: &[(String, Vec<u8>)]) -> std::io::Result<()> {
    let before = walk(dest);
    let tmp = |rel: &str| dest.join(format!("{rel}.tmp"));
    let staged = files.iter().try_for_each(|(rel, data)| {
        let p = tmp(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&p, data)
    });
    let done = staged.and_then(|_| files.iter().try_for_each(|(rel, _)| std::fs::rename(tmp(rel), dest.join(rel))));
    if let Err(e) = done {
        for (rel, _) in files {
            let _ = std::fs::remove_file(tmp(rel));
        }
        if before.is_empty() {
            let _ = std::fs::remove_dir_all(dest);
        }
        return Err(e);
    }
    // fichiers de l'ancienne version qui ne servent plus (Windows ne distingue pas la casse des noms)
    for old in before.iter().filter(|o| !files.iter().any(|(rel, _)| rel.eq_ignore_ascii_case(o))) {
        let _ = std::fs::remove_file(dest.join(old));
    }
    Ok(())
}

/// `{ id, ...theme }`
fn with_id(id: &str, theme: &Value) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::from(id));
    if let Some(t) = theme.as_object() {
        for (k, v) in t {
            m.insert(k.clone(), v.clone());
        }
    }
    Value::Object(m)
}

fn io_err(e: std::io::Error) -> String {
    e.to_string()
}

/// Ordre des noms proche de `localeCompare` : sans accents ni casse d'abord, puis le texte exact.
fn collate(a: &str, b: &str) -> std::cmp::Ordering {
    use unicode_normalization::UnicodeNormalization;
    let key = |s: &str| s.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase();
    key(a).cmp(&key(b)).then_with(|| a.cmp(b))
}

/// Ce que la liste des thèmes dit de chacun (les champs de la v2, en camelCase dans le JSON).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeInfo {
    /// 2 : thème composé (éditeur) ; 1 : thème à feuille de style.
    pub format: i64,
    /// Code d'erreur si un thème composé est illisible.
    pub problem: String,
    pub base: Option<String>,
    pub tags: Vec<Value>,
    pub min_app: Option<String>,
    /// Overlays que le thème dessine lui-même (`{ counter, alerts, … }`), seulement ceux qu'il compose.
    pub compose: Option<Value>,
    pub editable: bool,
    pub id: String,
    pub builtin: bool,
    pub name: String,
    pub author: String,
    pub version: String,
    pub description: String,
    pub colors: Map<String, Value>,
    pub sounds: Map<String, Value>,
    pub has_css: bool,
    pub has_preview: bool,
    pub dir: PathBuf,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InstallResult {
    pub id: String,
    pub name: String,
    pub files: usize,
    pub refused: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InstalledFiles {
    pub id: String,
    pub name: String,
    pub version: String,
}

/// Contenu d'un thème composé, tel que l'éditeur le lit.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Source {
    pub id: String,
    pub builtin: bool,
    pub theme: Value,
    pub images: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemeEvent {
    /// Un thème perso a changé : les overlays se rechargent.
    Changed,
}

/// Envoi regroupé de `Changed` : chaque appel repousse l'envoi de 250 ms (comme `clearTimeout` + `setTimeout`).
#[derive(Clone)]
struct Debounce {
    tx: UnboundedSender<ThemeEvent>,
    generation: Arc<AtomicU64>,
}

impl Debounce {
    fn fire(&self, handle: Option<tokio::runtime::Handle>) {
        let g = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        match handle {
            Some(h) => {
                let me = self.clone();
                h.spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    if me.generation.load(Ordering::SeqCst) == g {
                        let _ = me.tx.send(ThemeEvent::Changed);
                    }
                });
            }
            // (hors du runtime : envoyé tout de suite)
            None => {
                let _ = self.tx.send(ThemeEvent::Changed);
            }
        }
    }
}

pub struct ThemeManager {
    pub builtin_dir: PathBuf,
    pub user_dir: PathBuf,
    debounce: Debounce,
    watcher: Mutex<Option<notify::RecommendedWatcher>>,
}

impl ThemeManager {
    pub fn new(builtin_dir: impl Into<PathBuf>, user_dir: impl Into<PathBuf>) -> (ThemeManager, UnboundedReceiver<ThemeEvent>) {
        let (tx, rx) = unbounded_channel();
        let tm = ThemeManager { builtin_dir: builtin_dir.into(), user_dir: user_dir.into(), debounce: Debounce { tx, generation: Arc::new(AtomicU64::new(0)) }, watcher: Mutex::new(None) };
        (tm, rx)
    }

    fn changed(&self) {
        self.debounce.fire(tokio::runtime::Handle::try_current().ok());
    }

    fn meta(&self, dir: &Path, id: &str, builtin: bool) -> Option<ThemeInfo> {
        let meta = read_json(&dir.join("theme.json"))?;
        let empty = Value::Object(Map::new());
        let meta = if meta.is_object() { meta } else { empty.clone() };
        let files = walk(dir);
        let mut sounds = Map::new();
        for t in SOUND_TYPES {
            if let Some(rel) = safe_rel_v(meta.get("sounds").and_then(|s| s.get(*t)))
                && files.contains(&rel)
            {
                sounds.insert((*t).into(), Value::from(rel));
            }
        }
        // traductions facultatives : "translations": { "fr": { "name": …, "description": … } }
        let loc = meta.get("translations").and_then(|t| t.get(crate::i18n::lang().code())).filter(|l| truthy(Some(l))).unwrap_or(&empty);
        let mut colors = Map::new();
        if let Some(c) = meta.get("colors").and_then(Value::as_object) {
            for k in ["win", "loss", "ot"] {
                if let Some(v) = c.get(k).and_then(Value::as_str).filter(|v| theme_format::is_hex_color(v)) {
                    colors.insert(k.into(), Value::from(v));
                }
            }
        }
        // thème composé (format 2, celui de l'éditeur) : décrit par des données validées, sans feuille de style
        let is_composed = jsval::to_number(meta.get("format")) == theme_format::FORMAT as f64;
        let (mut composed, mut problem) = (None, String::new());
        if is_composed {
            match theme_format::clean_theme(&meta) {
                Ok(t) => composed = Some(t),
                Err(e) => problem = e,
            }
        }
        let first = |vals: &[Option<&Value>], def: &str| vals.iter().find(|v| truthy(**v)).map_or_else(|| def.to_owned(), |v| to_js_string(*v));
        let compose =
            composed.as_ref().filter(|c| truthy(c.get("counter"))).map(|c| Value::Object(compose::KINDS.iter().filter(|k| truthy(c.get(**k))).map(|k| ((*k).to_owned(), c[*k].clone())).collect()));
        Some(ThemeInfo {
            format: if is_composed { theme_format::FORMAT } else { 1 },
            problem,
            base: composed.as_ref().map(|c| c["base"].as_str().unwrap_or("").to_owned()),
            tags: composed.as_ref().and_then(|c| c["tags"].as_array().cloned()).unwrap_or_default(),
            min_app: composed.as_ref().map(|c| c["minApp"].as_str().unwrap_or("").to_owned()),
            compose,
            editable: !builtin && composed.is_some(),
            id: id.to_owned(),
            builtin,
            name: jsval::slice16(&first(&[loc.get("name"), meta.get("name")], id), 60),
            author: jsval::slice16(&first(&[meta.get("author")], ""), 60),
            version: jsval::slice16(&first(&[meta.get("version")], "1.0.0"), 20),
            description: jsval::slice16(&first(&[loc.get("description"), meta.get("description")], ""), 300),
            colors,
            sounds,
            has_css: !is_composed && files.iter().any(|f| f == "theme.css"),
            has_preview: files.iter().any(|f| f == "preview.png"),
            dir: dir.to_path_buf(),
        })
    }

    /// Thèmes intégrés d'abord (le thème par défaut en tête), puis les thèmes perso, par nom.
    pub fn list(&self) -> Vec<ThemeInfo> {
        let mut out: Vec<ThemeInfo> = Vec::new();
        for (root, builtin) in [(&self.builtin_dir, true), (&self.user_dir, false)] {
            let Ok(entries) = std::fs::read_dir(root) else { continue };
            for d in entries.flatten().filter(|d| d.file_type().is_ok_and(|t| t.is_dir())) {
                let id = d.file_name().to_string_lossy().into_owned();
                if let Some(m) = self.meta(&d.path(), &id, builtin)
                    && (builtin || !out.iter().any(|t| t.id == m.id))
                {
                    out.push(m);
                }
            }
        }
        out.sort_by(|a, b| {
            use std::cmp::Ordering::*;
            if a.id == DEFAULT_THEME {
                Less
            } else if b.id == DEFAULT_THEME {
                Greater
            } else if a.builtin == b.builtin {
                collate(&a.name, &b.name)
            } else if a.builtin {
                Less
            } else {
                Greater
            }
        });
        out
    }

    pub fn get(&self, id: &str) -> Option<ThemeInfo> {
        // un seul dossier à lire (appelé pour chaque fichier servi) ; l'identifiant doit être un simple nom de dossier
        if id.is_empty() || id.starts_with('.') || id.contains(['/', '\\', ':']) {
            return None;
        }
        [(&self.builtin_dir, true), (&self.user_dir, false)].into_iter().find_map(|(root, builtin)| {
            let dir = root.join(id);
            std::fs::symlink_metadata(&dir).ok().filter(|m| m.is_dir())?;
            self.meta(&dir, id, builtin)
        })
    }

    /// Chemin d'un fichier du thème (`None` si interdit ou absent).
    pub fn file(&self, id: &str, rel: &str) -> Option<PathBuf> {
        let t = self.get(id)?;
        let r = safe_rel(rel)?;
        let f = t.dir.join(&r);
        (f.starts_with(&t.dir) && f.exists()).then_some(f)
    }

    /// Numéro de version (date de modification la plus récente, en ms) pour forcer le rechargement.
    pub fn stamp(&self, id: &str) -> f64 {
        let Some(t) = self.get(id) else { return 0.0 };
        walk(&t.dir)
            .iter()
            .filter_map(|rel| std::fs::metadata(t.dir.join(rel)).and_then(|m| m.modified()).ok())
            .filter_map(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64() * 1000.0)
            .fold(0.0, f64::max)
    }

    fn free_id(&self, base: &str) -> String {
        let id = slug(base);
        let taken: Vec<String> = self.list().into_iter().map(|t| t.id).collect();
        if !taken.contains(&id) {
            return id;
        }
        (2..).map(|i| format!("{id}-{i}")).find(|c| !taken.contains(c)).unwrap_or(id)
    }

    fn free_id_v(&self, v: Option<&Value>) -> String {
        self.free_id(&if truthy(v) { to_js_string(v) } else { String::new() })
    }

    /// Installe un thème depuis un .zip (remplace un thème perso du même nom).
    pub fn install(&self, buffer: &[u8]) -> Result<InstallResult, String> {
        let entries = read_zip(buffer)?;
        let is_manifest = |n: &str| {
            let l = n.to_ascii_lowercase();
            l == "theme.json" || l.ends_with("/theme.json")
        };
        let manifest = entries.iter().find(|e| is_manifest(&e.name)).ok_or_else(|| tr!("s.zipNoManifest"))?;
        let prefix = &manifest.name[..manifest.name.len() - "theme.json".len()];
        let meta = jsval::parse(&manifest.data).ok_or_else(|| tr!("s.zipBadManifest"))?;
        let id_src = if truthy(meta.get("id")) { meta.get("id") } else { meta.get("name") };
        let wanted = slug_v(id_src);
        let id = match self.get(&wanted) {
            Some(e) if !e.builtin => wanted,
            _ => self.free_id_v(id_src),
        };
        let dest = self.user_dir.join(&id);
        // thème composé : son contenu est ramené au format (rien d'autre que des données et des médias)
        let composed = jsval::to_number(meta.get("format")) == theme_format::FORMAT as f64;
        let cleaned = if composed { Some(theme_format::clean_theme(&meta).map_err(|_| tr!("s.zipBadManifest"))?) } else { None };
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        let mut refused = Vec::new();
        for e in &entries {
            let Some(rest) = e.name.strip_prefix(prefix) else { continue };
            match safe_rel(rest) {
                Some(rel) if !composed || is_composed_file(&rel) => {
                    let data = match (&cleaned, rel == "theme.json") {
                        (Some(c), true) => format!("{}\n", jsval::stringify_pretty(&with_id(&id, c))).into_bytes(),
                        _ => e.data.clone(),
                    };
                    files.push((rel, data));
                }
                _ => refused.push(e.name.clone()),
            }
        }
        replace_files(&dest, &files).map_err(io_err)?;
        self.changed();
        let name = if truthy(meta.get("name")) { to_js_string(meta.get("name")) } else { id.clone() };
        Ok(InstallResult { id, name, files: files.len(), refused })
    }

    /// Copie un thème dans les thèmes perso pour le modifier. Renvoie `(id, dossier)`.
    pub fn duplicate(&self, id: &str, name: Option<&str>) -> Result<(String, PathBuf), String> {
        let src = self.get(id).ok_or_else(|| tr!("s.themeMissing"))?;
        let new_name = jsval::slice16(&name.filter(|n| !n.is_empty()).map_or_else(|| format!("{} (perso)", src.name), str::to_owned), 60);
        let new_id = self.free_id(&new_name);
        let dest = self.user_dir.join(&new_id);
        for rel in walk(&src.dir) {
            if safe_rel(&rel).is_none() {
                continue;
            }
            let p = dest.join(&rel);
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(io_err)?;
            }
            std::fs::copy(src.dir.join(&rel), &p).map_err(io_err)?;
        }
        let meta_file = dest.join("theme.json");
        let meta = read_json(&meta_file).and_then(|m| m.as_object().cloned()).unwrap_or_default();
        let composed = jsval::to_number(meta.get("format")) == theme_format::FORMAT as f64;
        // (une copie repart en 1.0.0 : c'est un nouveau thème)
        let mut out = meta;
        out.insert("id".into(), Value::from(new_id.clone()));
        out.insert("name".into(), Value::from(new_name));
        out.shift_remove("translations");
        if composed {
            out.insert("version".into(), Value::from("1.0.0"));
        }
        std::fs::create_dir_all(&dest).map_err(io_err)?;
        write_theme_json(&meta_file, &Value::Object(out)).map_err(io_err)?;
        self.changed();
        Ok((new_id, dest))
    }

    /// Installe un thème composé reçu fichier par fichier (galerie de la communauté).
    /// `files` déjà vérifiés ; `id` : thème à remplacer (mise à jour), sinon un identifiant libre est pris.
    pub fn install_files(&self, files: &[ThemeFile], id: Option<&str>, wanted: &str) -> Result<InstalledFiles, String> {
        let manifest = files.iter().find(|f| f.path == "theme.json").ok_or_else(|| tr!("s.zipNoManifest"))?;
        let cleaned = jsval::parse(&manifest.data).and_then(|m| theme_format::clean_theme(&m).ok()).ok_or_else(|| tr!("s.zipBadManifest"))?;
        let name = cleaned["name"].as_str().unwrap_or("").to_owned();
        let target = match id.and_then(|i| self.get(i)) {
            Some(e) if !e.builtin => e.id,
            _ => self.free_id(if wanted.is_empty() { &name } else { wanted }),
        };
        let dest = self.user_dir.join(&target);
        let mut out: Vec<(String, Vec<u8>)> = Vec::new();
        for f in files {
            if !is_composed_file(&f.path) || safe_rel(&f.path).is_none() {
                continue;
            }
            // une image doit en être une (le nom du fichier ne suffit pas)
            if theme_format::is_image_file(&f.path) && image_kind(&f.data).is_none() {
                continue;
            }
            let data = if f.path == "theme.json" { format!("{}\n", jsval::stringify_pretty(&with_id(&target, &cleaned))).into_bytes() } else { f.data.clone() };
            out.push((f.path.clone(), data));
        }
        replace_files(&dest, &out).map_err(io_err)?;
        self.changed();
        Ok(InstalledFiles { id: target, name, version: cleaned["version"].as_str().unwrap_or("").to_owned() })
    }

    // ---------------------------------------------------------------- thèmes composés (éditeur visuel)

    fn user_theme(&self, id: &str) -> Result<ThemeInfo, String> {
        let t = self.get(id).ok_or_else(|| tr!("s.themeMissing"))?;
        if t.builtin {
            return Err(tr!("s.themeBuiltin"));
        }
        Ok(t)
    }

    fn read_meta(t: &ThemeInfo) -> Value {
        read_json(&t.dir.join("theme.json")).unwrap_or_else(|| Value::Object(Map::new()))
    }

    /// Nouveau thème composé, à partir d'un point de départ (`signature`, `bar`, `vertical`, `blank`). Renvoie `(id, dossier)`.
    pub fn create(&self, name: &str, kind: &str, author: &str) -> Result<(String, PathBuf), String> {
        let label = jsval::slice16(jsval::js_trim(name), 60);
        let label = if label.is_empty() { tr!("cmp.newName") } else { label };
        let id = self.free_id(&label);
        let dir = self.user_dir.join(&id);
        let kind = if STARTER_IDS.contains(&kind) { kind } else { "signature" };
        let theme = theme_format::clean_theme(&serde_json::json!({
            "format": theme_format::FORMAT,
            "name": label,
            "author": author,
            "version": "1.0.0",
            "colors": { "win": "#8bd95a", "loss": "#f2685f", "ot": "#f0b03f" },
            "base": "signature",
            "counter": starter(kind, &compose::tr_app),
        }))?;
        std::fs::create_dir_all(&dir).map_err(io_err)?;
        write_theme_json(&dir.join("theme.json"), &with_id(&id, &theme)).map_err(io_err)?;
        self.changed();
        Ok((id, dir))
    }

    /// Contenu d'un thème composé, tel que l'éditeur le lit.
    pub fn source(&self, id: &str) -> Result<Source, String> {
        let t = self.get(id).ok_or_else(|| tr!("s.themeMissing"))?;
        if t.format != theme_format::FORMAT || !t.problem.is_empty() {
            return Err(tr!("s.themeNotComposed"));
        }
        let theme = theme_format::clean_theme(&Self::read_meta(&t))?;
        let images = walk(&t.dir).into_iter().filter(|f| f.starts_with("images/") && is_composed_file(f)).collect();
        Ok(Source { id: t.id, builtin: t.builtin, theme, images })
    }

    /// Enregistre un thème composé (thèmes perso seulement) ; les images qui ne servent plus sont retirées.
    /// Renvoie `(id, thème nettoyé)`.
    pub fn save_source(&self, id: &str, data: &Value) -> Result<(String, Value), String> {
        let t = self.user_theme(id)?;
        if t.format != theme_format::FORMAT {
            return Err(tr!("s.themeNotComposed"));
        }
        let theme = theme_format::clean_theme(&jsval::spread(data, &serde_json::json!({ "format": theme_format::FORMAT })))?;
        // le thème d'abord : ses anciennes images ne partent qu'une fois la nouvelle version enregistrée
        write_theme_json(&t.dir.join("theme.json"), &with_id(&t.id, &theme)).map_err(io_err)?;
        let used = theme_format::used_images(&theme);
        for f in walk(&t.dir) {
            if f.starts_with("images/") && !used.contains(&f) {
                let _ = std::fs::remove_file(t.dir.join(&f));
            }
        }
        self.changed();
        Ok((t.id, theme))
    }

    /// Ajoute une image au dossier d'un thème composé. Le type est lu dans le fichier lui-même, pas dans son nom.
    /// Renvoie son chemin (`images/logo.png`).
    pub fn save_image(&self, id: &str, buf: &[u8], name: &str) -> Result<String, String> {
        let t = self.user_theme(id)?;
        if buf.is_empty() {
            return Err(tr!("s.emptyFile"));
        }
        if buf.len() > 2 * 1024 * 1024 {
            return Err(tr!("s.imageTooBig"));
        }
        let kind = image_kind(buf).ok_or_else(|| tr!("s.imageFormats"))?;
        let name = if name.is_empty() { "image" } else { name };
        // retire la dernière extension (`\.[^.]+$`)
        let stem = match name.rfind('.') {
            Some(i) if i + 1 < name.len() => &name[..i],
            _ => name,
        };
        let base = slug(stem);
        let mut rel = format!("images/{base}.{kind}");
        let mut i = 2;
        while t.dir.join(&rel).exists() {
            rel = format!("images/{base}-{i}.{kind}");
            i += 1;
        }
        std::fs::create_dir_all(t.dir.join("images")).map_err(io_err)?;
        std::fs::write(t.dir.join(&rel), buf).map_err(io_err)?;
        Ok(rel)
    }

    /// Aperçu du thème (image fabriquée par l'éditeur à l'enregistrement).
    pub fn save_preview(&self, id: &str, buf: &[u8]) -> Result<(), String> {
        let t = self.user_theme(id)?;
        if buf.len() > 1024 * 1024 || image_kind(buf) != Some("png") {
            return Err(tr!("s.imageFormats"));
        }
        std::fs::write(t.dir.join("preview.png"), buf).map_err(io_err)?;
        self.changed();
        Ok(())
    }

    /// Le thème est-il prêt à être partagé ? Liste des problèmes (vide = oui).
    pub fn check(&self, id: &str, app_version: Option<&str>) -> Result<CheckResult, String> {
        let t = self.get(id).ok_or_else(|| tr!("s.themeMissing"))?;
        let files = walk(&t.dir);
        let sizes: Vec<(String, u64)> = files.iter().filter_map(|f| std::fs::metadata(t.dir.join(f)).ok().map(|m| (f.clone(), m.len()))).collect();
        Ok(theme_format::check(&Self::read_meta(&t), &files, &sizes, app_version))
    }

    /// Le thème en .zip : `(nom du fichier, contenu)`.
    pub fn export_zip(&self, id: &str) -> Result<(String, Vec<u8>), String> {
        let t = self.get(id).ok_or_else(|| tr!("s.themeMissing"))?;
        let mut files = Vec::new();
        for rel in walk(&t.dir).into_iter().filter(|r| safe_rel(r).is_some()) {
            let data = std::fs::read(t.dir.join(&rel)).map_err(io_err)?;
            files.push(ZipEntry::new(format!("{}/{rel}", t.id), data));
        }
        Ok((format!("{}.zip", t.id), write_zip(&files)))
    }

    /// Supprime un thème perso (`false` pour un thème intégré ou absent).
    pub fn remove(&self, id: &str) -> bool {
        let Some(t) = self.get(id).filter(|t| !t.builtin) else { return false };
        let _ = std::fs::remove_dir_all(&t.dir);
        self.changed();
        true
    }

    /// Surveille les thèmes perso : chaque modification recharge les overlays. À appeler dans le runtime tokio.
    pub fn watch(&self) {
        use notify::Watcher;
        let _ = std::fs::create_dir_all(&self.user_dir);
        let debounce = self.debounce.clone();
        let handle = tokio::runtime::Handle::try_current().ok();
        let w = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if res.is_ok() {
                debounce.fire(handle.clone());
            }
        });
        if let Ok(mut w) = w
            && w.watch(&self.user_dir, notify::RecursiveMode::Recursive).is_ok()
        {
            *self.watcher.lock().unwrap_or_else(|e| e.into_inner()) = Some(w);
        }
    }

    pub fn stop(&self) {
        *self.watcher.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::i18n::{Lang, set_thread_lang};
    use serde_json::json;

    pub struct Tmp(pub PathBuf);
    impl Tmp {
        pub fn new(p: &str) -> Tmp {
            let d = std::env::temp_dir().join(format!("{p}{}", crate::util::new_uuid()));
            std::fs::create_dir_all(&d).unwrap();
            Tmp(d)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn builtin() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/themes")
    }

    pub fn manager() -> (ThemeManager, Tmp) {
        set_thread_lang(Some(Lang::En));
        let t = Tmp::new("rlui-themes-");
        (ThemeManager::new(builtin(), &t.0).0, t)
    }

    pub const PNG: [u8; 48] = {
        let mut b = [0u8; 48];
        let h = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
        let mut i = 0;
        while i < 8 {
            b[i] = h[i];
            i += 1;
        }
        b
    };

    fn on_disk(t: &ThemeInfo) -> Value {
        serde_json::from_str(&std::fs::read_to_string(t.dir.join("theme.json")).unwrap()).unwrap()
    }

    #[test]
    fn chemins_scripts_parents_et_caches_refuses() {
        assert_eq!(safe_rel("images/logo.png").as_deref(), Some("images/logo.png"));
        assert_eq!(safe_rel("images\\logo.png").as_deref(), Some("images/logo.png"));
        assert_eq!(safe_rel("../evil.css"), None);
        assert_eq!(safe_rel("a/../../evil.css"), None);
        assert_eq!(safe_rel("script.js"), None);
        assert_eq!(safe_rel("page.html"), None);
        assert_eq!(safe_rel(".hidden.css"), None);
        assert_eq!(slug("Néon Été !"), "neon-ete");
    }

    #[test]
    fn integres_listes_le_theme_par_defaut_en_tete() {
        let (tm, _t) = manager();
        let list = tm.list();
        assert_eq!(list[0].id, DEFAULT_THEME);
        for id in ["epure", "contraste", "modele"] {
            assert!(list.iter().any(|t| t.id == id && t.builtin), "{id}");
        }
        for t in list.iter().filter(|x| x.builtin) {
            assert!(t.has_css && t.has_preview, "{}", t.id);
        }
        for id in RETIRED_THEMES {
            assert!(!list.iter().any(|t| t.id == *id), "{id}");
        }
    }

    #[test]
    fn integres_ne_touchent_ni_au_boost_ni_a_root() {
        let comments = regex_lite::Regex::new(r"/\*[\s\S]*?\*/").unwrap();
        let boost = regex_lite::Regex::new(r"\.boost|\.bfill|\.brow|\.bst|\.bguide|\.ov-caster").unwrap();
        let page = regex_lite::Regex::new(r"(?m)(^|[},\s]):root|(^|[},])\s*(html|body)\s*[{,]").unwrap();
        for id in ["signature", "epure", "contraste"] {
            let css = std::fs::read_to_string(builtin().join(id).join("theme.css")).unwrap();
            let css = comments.replace_all(&css, "");
            assert!(!boost.is_match(&css), "{id} : Boost et caster gardent leur habillage");
            assert!(!page.is_match(&css), "{id} : aucune variable posée sur la page entière");
        }
    }

    #[test]
    fn personnaliser_exporter_reinstaller() {
        let (tm, _t) = manager();
        let (id, _) = tm.duplicate("modele", Some("Ma DA")).unwrap();
        assert_eq!(id, "ma-da");
        let t = tm.get("ma-da").unwrap();
        assert!(!t.builtin && t.has_css);
        assert!(tm.file("ma-da", "images/logo.svg").is_some());
        assert_eq!(tm.file("ma-da", "../modele/theme.json"), None);
        let (name, data) = tm.export_zip("ma-da").unwrap();
        assert_eq!(name, "ma-da.zip");
        assert!(tm.remove("ma-da"));
        assert!(tm.get("ma-da").is_none());
        let r = tm.install(&data).unwrap();
        assert_eq!(r.id, "ma-da");
        assert!(r.refused.is_empty());
        assert!(tm.get("ma-da").is_some());
        assert!(tm.stamp("ma-da") > 0.0);
    }

    #[test]
    fn installation_scripts_ignores_integre_jamais_ecrase() {
        let (tm, _t) = manager();
        let zip = write_zip(&[
            ZipEntry::new("theme.json", r#"{"id":"epure","name":"Épuré"}"#.as_bytes().to_vec()),
            ZipEntry::new("theme.css", b"body{color:red}".to_vec()),
            ZipEntry::new("hack.js", b"alert(1)".to_vec()),
            ZipEntry::new("../../sortie.css", b"x".to_vec()),
        ]);
        let r = tm.install(&zip).unwrap();
        assert_ne!(r.id, "epure");
        assert_eq!(r.refused.len(), 2);
        assert!(!tm.user_dir.join(&r.id).join("hack.js").exists());
        assert!(tm.get("epure").unwrap().builtin);
        assert!(!tm.remove("epure"));
        let e = tm.install(&write_zip(&[ZipEntry::new("x.css", b"a".to_vec())])).unwrap_err();
        assert!(e.contains("theme.json"), "{e}");
    }

    #[test]
    fn compose_creation_lecture_enregistrement_refus_sur_integre() {
        let (tm, _t) = manager();
        let (id, _) = tm.create("Mon Thème Néon", "bar", "Zoxam").unwrap();
        assert_eq!(id, "mon-theme-neon");
        let t = tm.get(&id).unwrap();
        assert_eq!((t.format, t.editable, t.has_css, t.base.as_deref(), t.problem.as_str()), (2, true, false, Some("signature"), ""));
        assert!(t.compose.as_ref().unwrap()["counter"]["elements"].as_array().unwrap().iter().any(|e| e["type"] == "results"));
        let mut src = tm.source(&id).unwrap();
        assert_eq!(src.theme["author"], "Zoxam");
        src.theme["name"] = json!("Néon v2");
        src.theme["base"] = json!("contraste");
        src.theme["counter"]["elements"].as_array_mut().unwrap().push(json!({ "type": "text", "text": "GG", "x": 5, "y": 5, "w": 50, "h": 20, "junk": true }));
        let (_, saved) = tm.save_source(&id, &jsval::spread(&src.theme, &json!({ "format": 1, "css": "body{}" }))).unwrap();
        assert_eq!(saved["name"], "Néon v2");
        let again = tm.get(&id).unwrap();
        assert_eq!((again.name.as_str(), again.base.as_deref()), ("Néon v2", Some("contraste")));
        let last = again.compose.as_ref().unwrap()["counter"]["elements"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["text"], "GG");
        assert!(last.get("junk").is_none());
        let disk = on_disk(&again);
        assert_eq!((disk["format"].clone(), disk["id"].clone(), disk.get("css").is_some()), (json!(2), json!(id), false));
        assert!(tm.save_source("signature", &src.theme).unwrap_err().to_lowercase().contains("built-in"));
        assert!(tm.source("signature").unwrap_err().to_lowercase().contains("editor"));
        assert!(tm.save_source(&id, &json!({ "name": "" })).unwrap_err().contains("name"));
    }

    #[test]
    fn images_verifiees_et_retirees_quand_elles_ne_servent_plus() {
        let (tm, _t) = manager();
        let (id, _) = tm.create("Images", "blank", "").unwrap();
        let a = tm.save_image(&id, &PNG, "Mon Logo.exe").unwrap();
        assert_eq!(a, "images/mon-logo.png", "le type vient du contenu, pas du nom");
        assert_eq!(tm.save_image(&id, &PNG, "Mon Logo.png").unwrap(), "images/mon-logo-2.png");
        assert!(tm.save_image(&id, br#"<svg onload="x()"/>"#, "a.svg").unwrap_err().to_lowercase().contains("png"));
        assert!(tm.save_image(&id, &vec![1u8; 3 * 1024 * 1024], "gros.png").unwrap_err().contains('2'));
        assert!(tm.save_image("signature", &PNG, "x.png").is_err());
        let mut src = tm.source(&id).unwrap();
        let mut imgs = src.images.clone();
        imgs.sort();
        assert_eq!(imgs, ["images/mon-logo-2.png", "images/mon-logo.png"]);
        src.theme["counter"]["elements"].as_array_mut().unwrap().push(json!({ "type": "image", "src": a, "x": 0, "y": 0, "w": 40, "h": 40 }));
        tm.save_source(&id, &src.theme).unwrap();
        assert_eq!(tm.source(&id).unwrap().images, ["images/mon-logo.png"], "l'image inutilisée est retirée");
        assert!(tm.file(&id, "images/mon-logo.png").is_some());
    }

    #[test]
    fn remplacement_rate_le_theme_reste_entier() {
        let (tm, t) = manager();
        let zip = |files: &[(&str, &[u8])]| write_zip(&files.iter().map(|(n, d)| ZipEntry::new(*n, d.to_vec())).collect::<Vec<_>>());
        tm.install(&zip(&[("theme.json", br#"{"name":"Mien"}"#), ("theme.css", b"a{}"), ("vieux.css", b"b{}")])).unwrap();
        // un dossier occupe la place d'un fichier à écrire : l'installation échoue, rien n'est perdu
        let blocked = t.0.join("mien").join("images");
        std::fs::write(&blocked, b"x").unwrap();
        let next = zip(&[("theme.json", br#"{"name":"Mien","version":"2.0.0"}"#), ("images/logo.png", &PNG)]);
        assert!(tm.install(&next).is_err());
        let now = tm.get("mien").unwrap();
        assert_eq!((now.version.as_str(), now.has_css), ("1.0.0", true));
        assert!(!walk(&now.dir).iter().any(|f| f.ends_with(".tmp")));
        // place libérée : la nouvelle version remplace tout, sans laisser d'ancien fichier
        std::fs::remove_file(&blocked).unwrap();
        tm.install(&next).unwrap();
        let mut files = walk(&now.dir);
        files.sort();
        assert_eq!(files, ["images/logo.png", "theme.json"]);
        assert_eq!(tm.get("mien").unwrap().version, "2.0.0");
        for id in ["", "..", "mien/../mien", "mien\\images", "C:"] {
            assert!(tm.get(id).is_none(), "{id}");
        }
    }

    #[test]
    fn verification_avant_partage() {
        let (tm, _t) = manager();
        let (id, _) = tm.create("À partager", "signature", "Zoxam").unwrap();
        assert_eq!(tm.check(&id, Some("2.0.0")).unwrap().problems, ["description"]);
        let src = tm.source(&id).unwrap();
        tm.save_source(&id, &jsval::spread(&src.theme, &json!({ "description": "Une plaque sobre.", "minApp": "9.0.0" }))).unwrap();
        assert_eq!(tm.check(&id, Some("2.0.0")).unwrap().problems, ["needs-newer-app"]);
        tm.save_source(&id, &jsval::spread(&src.theme, &json!({ "description": "Une plaque sobre." }))).unwrap();
        assert!(tm.check(&id, Some("2.0.0")).unwrap().ok);
        // un fichier qui n'a rien à faire là, et un thème écrit à la main avec des valeurs hors format
        let dir = tm.get(&id).unwrap().dir;
        std::fs::write(dir.join("theme.css"), "body{}").unwrap();
        let mut meta: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("theme.json")).unwrap()).unwrap();
        meta["counter"]["elements"][0]["radius"] = json!(5000);
        meta["counter"]["elements"][1]["behavior"] = json!("url(#default#time2)");
        std::fs::write(dir.join("theme.json"), serde_json::to_string(&meta).unwrap()).unwrap();
        let r = tm.check(&id, Some("2.0.0")).unwrap();
        assert!(!r.ok);
        assert!(r.problems.contains(&"file:theme.css".to_string()));
        assert!(r.problems.iter().any(|p| p.starts_with("adjusted:") && p.ends_with(".radius")));
        assert!(r.problems.iter().any(|p| p.starts_with("adjusted:") && p.ends_with(".behavior")));
    }

    #[test]
    fn installation_d_un_theme_compose_nettoye() {
        let (tm, _t) = manager();
        let theme = json!({ "format": 2, "name": "Venu d'ailleurs", "author": "Quelqu'un", "description": "x", "counter": { "width": 400, "height": 100, "elements": [{ "type": "box", "x": 0, "y": 0, "w": 400, "h": 100, "evil": "<script>" }, { "type": "iframe", "src": "http://x" }] } });
        let zip = write_zip(&[
            ZipEntry::new("pack/theme.json", serde_json::to_vec(&theme).unwrap()),
            ZipEntry::new("pack/theme.css", b"body { background: url(http://evil) }".to_vec()),
            ZipEntry::new("pack/images/fond.png", PNG.to_vec()),
            ZipEntry::new("pack/fonts/x.woff2", b"x".to_vec()),
            ZipEntry::new("pack/run.js", b"alert(1)".to_vec()),
        ]);
        let r = tm.install(&zip).unwrap();
        assert_eq!(r.id, "venu-d-ailleurs");
        let mut refused = r.refused.clone();
        refused.sort();
        assert_eq!(refused, ["pack/fonts/x.woff2", "pack/run.js", "pack/theme.css"]);
        let t = tm.get(&r.id).unwrap();
        assert_eq!((t.format, t.has_css), (2, false));
        assert_eq!(t.compose.as_ref().unwrap()["counter"]["elements"].as_array().unwrap().len(), 1);
        let disk = std::fs::read_to_string(t.dir.join("theme.json")).unwrap();
        assert!(!disk.contains("<script>") && !disk.contains("evil"));
        assert!(!t.dir.join("theme.css").exists());
        assert!(t.dir.join("images").join("fond.png").exists());
        let bad = write_zip(&[ZipEntry::new("theme.json", br#"{"format":2,"name":"x","counter":"nope"}"#.to_vec())]);
        assert!(tm.install(&bad).is_err());
    }

    #[test]
    fn autres_overlays_enregistres_et_relus() {
        let (tm, _t) = manager();
        let (id, _) = tm.create("Avec alertes", "bar", "Zoxam").unwrap();
        let keys = |t: &ThemeInfo| t.compose.as_ref().unwrap().as_object().unwrap().keys().cloned().collect::<Vec<_>>();
        assert_eq!(keys(&tm.get(&id).unwrap()), ["counter"]);
        let img = tm.save_image(&id, &PNG, "bandeau.png").unwrap();
        let unused = tm.save_image(&id, &PNG, "oubli.png").unwrap();
        let src = tm.source(&id).unwrap();
        let tr = |k: &str, v: &[(&str, String)]| crate::i18n::tl(Lang::Fr, k, v);
        let mut alerts = crate::theme_starters::overlay_starter("alerts", &tr).unwrap();
        alerts["elements"].as_array_mut().unwrap().push(json!({ "type": "image", "src": img, "x": 0, "y": 0, "w": 100, "h": 100 }));
        let summary = crate::theme_starters::overlay_starter("summary", &tr).unwrap();
        tm.save_source(&id, &jsval::spread(&src.theme, &json!({ "alerts": alerts, "summary": summary }))).unwrap();
        let t = tm.get(&id).unwrap();
        assert_eq!(keys(&t), ["counter", "alerts", "summary"]);
        assert_eq!(t.compose.as_ref().unwrap()["alerts"]["enter"], "slide");
        assert!(t.dir.join(&img).exists(), "image utilisée par les alertes : gardée");
        assert!(!t.dir.join(&unused).exists(), "image qui ne sert à rien : retirée");
        tm.save_source(&id, &jsval::spread(&tm.source(&id).unwrap().theme, &json!({ "alerts": null }))).unwrap();
        assert_eq!(keys(&tm.get(&id).unwrap()), ["counter", "summary"]);
        assert!(!t.dir.join(&img).exists());
    }

    #[tokio::test]
    async fn changements_regroupes_et_surveilles() {
        set_thread_lang(Some(Lang::En));
        let t = Tmp::new("rlui-themes-w-");
        let (tm, mut rx) = ThemeManager::new(builtin(), &t.0);
        tm.watch();
        tm.create("Un", "blank", "").unwrap();
        tm.create("Deux", "blank", "").unwrap();
        let first = tokio::time::timeout(std::time::Duration::from_secs(3), rx.recv()).await.unwrap();
        assert_eq!(first, Some(ThemeEvent::Changed));
        tm.stop();
    }
}
