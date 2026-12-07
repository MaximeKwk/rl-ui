//! Format des thèmes « composés » (format 2) : tout est décrit par des données validées, sans CSS ni script.
//! C'est le format de l'éditeur visuel et le seul accepté pour un thème partagé (voir `docs/THEME-FORMAT.md`).
//!
//! `theme.json` :
//! `{ "format": 2, "name", "author", "version", "description", "tags": […], "minApp": "2.0.0",
//!    "colors": { "win", "loss", "ot" }, "base": "signature", "counter": { … }, "alerts": { … }, … }`
//! Le dossier ne contient à côté que des images (png, jpg, webp, gif), des sons et un aperçu.

use crate::compose;
use crate::jsval::{self, str_or_empty, to_js_string, to_number};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

pub const FORMAT: i64 = compose::FORMAT;
pub const BASES: &[&str] = &["signature", "epure", "contraste"];
pub const TAGS: &[&str] = &["minimal", "competitive", "neon", "dark", "light", "colorful", "retro", "esport", "compact", "vertical"];

/// Limites d'un thème de la galerie : par fichier, au total, nombre de fichiers.
pub struct GalleryLimits {
    pub file: usize,
    pub total: usize,
    pub files: usize,
}
pub const GALLERY: GalleryLimits = GalleryLimits { file: 2 * 1024 * 1024, total: 8 * 1024 * 1024, files: 24 };

/// Un fichier d'un thème : chemin relatif (`images/logo.png`) et contenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeFile {
    pub path: String,
    pub data: Vec<u8>,
}

impl ThemeFile {
    pub fn new(path: impl Into<String>, data: impl Into<Vec<u8>>) -> ThemeFile {
        ThemeFile { path: path.into(), data: data.into() }
    }
}

/// `/^\d{1,3}\.\d{1,3}\.\d{1,3}$/`
pub fn is_semver(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| (1..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
}

/// `/^#[0-9a-f]{6}$/i`
pub fn is_hex_color(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Nom de fichier d'un dossier `images/` ou `sounds/` : `[\w\-. ]+` suivi d'une des extensions.
fn media_name(rest: &str, exts: &[&str]) -> bool {
    let l = rest.to_ascii_lowercase();
    rest.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b' ')) && exts.iter().any(|e| l.len() > e.len() && l.ends_with(e))
}

/// Fichiers permis dans un thème composé : des données et des médias, rien d'autre.
pub fn is_composed_file(p: &str) -> bool {
    let l = p.to_ascii_lowercase();
    if matches!(l.as_str(), "theme.json" | "preview.png" | "readme.md" | "lisezmoi.md") {
        return true;
    }
    if l.starts_with("images/") {
        return media_name(&p[7..], &[".png", ".jpg", ".jpeg", ".webp", ".gif"]);
    }
    if l.starts_with("sounds/") {
        return media_name(&p[7..], &[".mp3", ".wav", ".ogg"]);
    }
    false
}

/// `/\.(png|jpe?g|webp|gif)$/i`
pub fn is_image_file(p: &str) -> bool {
    compose::has_image_ext(p)
}

/// Type réel d'une image, lu dans ses premiers octets (`None` si ce n'en est pas une).
pub fn image_kind(b: &[u8]) -> Option<&'static str> {
    if b.len() > 8 && b[..4] == [0x89, 0x50, 0x4e, 0x47] {
        Some("png")
    } else if b.len() > 3 && b[..3] == [0xff, 0xd8, 0xff] {
        Some("jpg")
    } else if b.len() > 6 && &b[..3] == b"GIF" {
        Some("gif")
    } else if b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// Identifiant de dossier : `Néon Été !` → `neon-ete` (40 caractères au plus, `theme` si rien ne reste).
pub fn slug(s: &str) -> String {
    let plain: String = s.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in plain.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            dash = false;
            out.push(c);
        } else {
            dash = true;
        }
    }
    // (les tirets des bords sont retirés avant la coupe, comme en v2 : la coupe peut en laisser un à la fin)
    out.truncate(40);
    if out.is_empty() { "theme".into() } else { out }
}

/// `slug(String(v || ''))`
pub fn slug_v(v: Option<&Value>) -> String {
    slug(&if jsval::truthy(v) { to_js_string(v) } else { String::new() })
}

/// `String(v == null ? '' : v)`, contrôles remplacés par des espaces, `trim`, coupé à `max`.
pub fn text(v: Option<&Value>, max: usize) -> String {
    jsval::slice16(jsval::js_trim(&jsval::no_ctrl(&str_or_empty(v))), max)
}

/// Compare deux versions « 1.2.3 » : négatif si a < b.
pub fn cmp_version(a: &str, b: &str) -> f64 {
    let part = |s: &str, i: usize| {
        let n = s.split('.').nth(i).map(jsval::str_to_number).unwrap_or(f64::NAN);
        if n.is_nan() || n == 0.0 { 0.0 } else { n }
    };
    for i in 0..3 {
        let (x, y) = (part(a, i), part(b, i));
        if x != y {
            return x - y;
        }
    }
    0.0
}

fn str_field<'a>(m: &'a Map<String, Value>, k: &str) -> Option<&'a str> {
    m.get(k).and_then(Value::as_str)
}

/// Ramène le contenu d'un `theme.json` de format 2 à ce que le format permet.
/// Erreur (message = code : `not-an-object`, `format`, `name`, `composition`, `too-many`) si ce n'est pas un thème composé utilisable.
pub fn clean_theme(meta: &Value) -> Result<Value, String> {
    let m = meta.as_object().ok_or("not-an-object")?;
    if to_number(m.get("format")) != FORMAT as f64 {
        return Err("format".into());
    }
    let name = text(m.get("name"), 60);
    if name.is_empty() {
        return Err("name".into());
    }
    let mut colors = Map::new();
    if let Some(c) = m.get("colors").and_then(Value::as_object) {
        for k in ["win", "loss", "ot"] {
            if let Some(v) = str_field(c, k).filter(|v| is_hex_color(v)) {
                colors.insert(k.into(), Value::from(v.to_lowercase()));
            }
        }
    }
    let mut tags: Vec<Value> = Vec::new();
    if let Some(list) = m.get("tags").and_then(Value::as_array) {
        for t in list.iter().filter_map(Value::as_str).filter(|t| TAGS.contains(t)) {
            if !tags.iter().any(|x| x == t) {
                tags.push(Value::from(t));
            }
        }
        tags.truncate(5);
    }
    let semver_or = |k: &str, def: &str| Value::from(str_field(m, k).filter(|v| is_semver(v)).unwrap_or(def));
    let mut out = Map::new();
    out.insert("format".into(), Value::from(FORMAT));
    out.insert("name".into(), Value::from(name));
    out.insert("author".into(), Value::from(text(m.get("author"), 60)));
    out.insert("version".into(), semver_or("version", "1.0.0"));
    out.insert("description".into(), Value::from(text(m.get("description"), 300)));
    out.insert("tags".into(), Value::Array(tags));
    out.insert("minApp".into(), semver_or("minApp", "2.0.0"));
    out.insert("colors".into(), Value::Object(colors));
    let base = str_field(m, "base").filter(|b| BASES.contains(b)).unwrap_or("signature");
    out.insert("base".into(), Value::from(base));
    out.insert("counter".into(), Value::Null);
    // nom et description dans d'autres langues : "translations": { "fr": { "name", "description" } }
    let mut trs = Map::new();
    for lang in ["en", "fr"] {
        let Some(l) = m.get("translations").and_then(|t| t.get(lang)).filter(|l| l.is_object() || l.is_array()) else { continue };
        let mut e = Map::new();
        let n = text(l.get("name"), 60);
        if !n.is_empty() {
            e.insert("name".into(), Value::from(n));
        }
        let d = text(l.get("description"), 300);
        if !d.is_empty() {
            e.insert("description".into(), Value::from(d));
        }
        if !e.is_empty() {
            trs.insert(lang.into(), Value::Object(e));
        }
    }
    if !trs.is_empty() {
        out.insert("translations".into(), Value::Object(trs));
    }
    for k in compose::KINDS {
        if let Some(v) = m.get(*k).filter(|v| !v.is_null()) {
            out.insert((*k).into(), compose::clean(v)?);
        }
    }
    Ok(Value::Object(out))
}

/// Images utilisées par un thème, toutes compositions confondues.
pub fn used_images(t: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for k in compose::KINDS {
        if let Some(c) = t.get(*k).filter(|c| jsval::truthy(Some(c))) {
            for s in compose::images(c) {
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
    }
    out
}

/// Résultat d'un contrôle : `ok` si la liste des problèmes est vide ; `theme` nettoyé s'il a pu l'être.
#[derive(Clone, Debug, PartialEq)]
pub struct CheckResult {
    pub ok: bool,
    pub problems: Vec<String>,
    pub theme: Option<Value>,
}

impl CheckResult {
    fn of(problems: Vec<String>, theme: Option<Value>) -> CheckResult {
        CheckResult { ok: problems.is_empty(), problems, theme }
    }

    /// `{ ok, problems, theme }` comme la v2.
    pub fn to_json(&self) -> Value {
        serde_json::json!({ "ok": self.ok, "problems": self.problems, "theme": self.theme.clone().unwrap_or(Value::Null) })
    }
}

/// Vérifie un thème avant de le partager : liste des problèmes (vide = bon à partager).
/// `files` : chemins relatifs du dossier ; `sizes` : taille de chaque fichier en octets.
pub fn check(meta: &Value, files: &[String], sizes: &[(String, u64)], app_version: Option<&str>) -> CheckResult {
    let t = match clean_theme(meta) {
        Ok(t) => t,
        Err(e) => return CheckResult::of(vec![format!("theme:{e}")], None),
    };
    let mut problems = Vec::new();
    let counter_empty = t.get("counter").and_then(|c| c.get("elements")).and_then(Value::as_array).is_none_or(Vec::is_empty);
    if counter_empty {
        problems.push("empty".into());
    }
    if t["author"].as_str().unwrap_or("").is_empty() {
        problems.push("author".into());
    }
    if t["description"].as_str().unwrap_or("").is_empty() {
        problems.push("description".into());
    }
    // ce que le fichier contenait et que le format ne garde pas tel quel (propriété inconnue, valeur hors limites,
    // élément d'un type inconnu) : le thème ne s'affichera pas comme son auteur le pense
    for kind in compose::KINDS {
        let Some(comp) = t.get(*kind).filter(|c| !c.is_null()) else { continue };
        let comp_els = comp["elements"].as_array().map(Vec::as_slice).unwrap_or(&[]);
        let src: &[Value] = meta.get(*kind).and_then(|m| m.get("elements")).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
        if src.len() != comp_els.len() {
            problems.push(format!("adjusted:{kind}.elements"));
            continue;
        }
        for (e, c) in src.iter().zip(comp_els) {
            let Some(e) = e.as_object() else { continue };
            for (k, v) in e {
                if c.get(k).map(jsval::stringify) != Some(jsval::stringify(v)) {
                    problems.push(format!("adjusted:{kind}.{}.{k}", c["id"].as_str().unwrap_or("")));
                }
            }
        }
    }
    let size_of = |f: &str| sizes.iter().find(|(p, _)| p == f).map_or(0, |(_, s)| *s);
    let mut total = 0;
    for f in files {
        if !is_composed_file(f) {
            problems.push(format!("file:{f}"));
        }
        total += size_of(f);
        if size_of(f) > GALLERY.file as u64 {
            problems.push(format!("big:{f}"));
        }
    }
    if total > GALLERY.total as u64 {
        problems.push("too-big".into());
    }
    for src in used_images(&t) {
        if !files.contains(&src) {
            problems.push(format!("missing:{src}"));
        }
    }
    if let Some(v) = app_version.filter(|v| !v.is_empty())
        && cmp_version(v, t["minApp"].as_str().unwrap_or("")) < 0.0
    {
        problems.push("needs-newer-app".into());
    }
    CheckResult::of(problems, Some(t))
}

/// Un thème est-il acceptable dans la galerie ? Les règles du format (`check`), plus celles de la galerie :
/// un aperçu, de vraies images, pas de son. Même contrôle dans l'app avant de proposer un thème, sur le site
/// à sa réception, et dans l'app encore avant de l'installer.
pub fn review(files: &[ThemeFile], app_version: Option<&str>) -> CheckResult {
    let Some(manifest) = files.iter().find(|f| f.path == "theme.json") else {
        return CheckResult::of(vec!["theme:no-manifest".into()], None);
    };
    let Some(meta) = jsval::parse(&manifest.data) else {
        return CheckResult::of(vec!["theme:unreadable".into()], None);
    };
    let sizes: Vec<(String, u64)> = files.iter().map(|f| (f.path.clone(), f.data.len() as u64)).collect();
    let paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    let r = check(&meta, &paths, &sizes, app_version);
    let mut problems = r.problems;
    if r.theme.is_none() {
        return CheckResult::of(problems, None);
    }
    if !files.iter().any(|f| f.path == "preview.png") {
        problems.push("no-preview".into());
    }
    if files.len() > GALLERY.files {
        problems.push("too-many-files".into());
    }
    for f in files {
        if is_image_file(&f.path) && image_kind(&f.data).is_none() {
            problems.push(format!("not-image:{}", f.path));
        }
        if f.path.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("sounds/")) {
            problems.push(format!("sound:{}", f.path));
        }
    }
    CheckResult::of(problems, r.theme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn files(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn base() -> Value {
        json!({ "format": 2, "name": "Complet", "author": "Moi", "description": "Tout est dessiné.", "counter": { "width": 400, "height": 100, "elements": [{ "type": "value", "bind": "wins", "x": 0, "y": 0, "w": 100, "h": 40 }] } })
    }

    #[test]
    fn comparaison_de_versions() {
        assert!(cmp_version("2.0.0", "2.0.1") < 0.0);
        assert!(cmp_version("2.10.0", "2.9.9") > 0.0);
        assert_eq!(cmp_version("1.2.5", "1.2.5"), 0.0);
        assert_eq!(cmp_version("2.0.0-beta.1", "2.0.0"), 0.0, "« 0-beta » n'est pas un nombre : compte pour 0, comme en v2");
    }

    #[test]
    fn identifiants_et_fichiers_permis() {
        assert_eq!(slug("Néon Été !"), "neon-ete");
        assert_eq!(slug("Mon Thème Néon"), "mon-theme-neon");
        assert_eq!(slug("!!!"), "theme");
        assert_eq!(slug(&"ab ".repeat(30)).len(), 40);
        assert!(is_composed_file("images/Mon logo-2.PNG") && is_composed_file("THEME.json") && is_composed_file("sounds/win.mp3"));
        assert!(!is_composed_file("images/.png") && !is_composed_file("images/a/b.png") && !is_composed_file("theme.css") && !is_composed_file("images/é.png"));
        assert_eq!(image_kind(&[0x89, 0x50, 0x4e, 0x47, 0, 0, 0, 0, 0]), Some("png"));
        assert_eq!(image_kind(b"RIFF0000WEBPx"), Some("webp"));
        assert_eq!(image_kind(b"<svg/>"), None);
    }

    #[test]
    fn les_autres_overlays_nettoyes_et_controles_comme_le_compteur() {
        let t = clean_theme(&jsval::spread(
            &base(),
            &json!({
                "alerts": { "width": 1920, "height": 1080, "enter": "pop", "elements": [{ "type": "value", "bind": "alertTitle", "color": "event", "fit": "oui", "x": 0, "y": 0, "w": 900, "h": 100, "onload": "x()" }, { "type": "box", "fill": "event", "x": 0, "y": 0, "w": 10, "h": 10 }, { "type": "script" }] },
                "history": { "width": 700, "height": 90, "enter": "explosion", "elements": [{ "type": "results", "x": 0, "y": 0, "w": 300, "h": 30 }] },
                "scoreboard": { "width": 100, "height": 100, "elements": [] },
            }),
        ))
        .unwrap();
        let a = &t["alerts"];
        assert_eq!(a["enter"], "pop");
        assert_eq!(a["elements"].as_array().unwrap().len(), 2);
        assert_eq!([&a["elements"][0]["color"], &a["elements"][0]["fit"], &a["elements"][1]["fill"]], [&json!("event"), &json!(true), &json!("event")]);
        assert!(a["elements"][0].get("onload").is_none());
        assert!(t["history"].get("enter").is_none(), "une entrée inconnue est retirée");
        assert!(t.get("scoreboard").is_none(), "un overlay qui n'est pas dans le format est ignoré");
        assert!(clean_theme(&jsval::spread(&base(), &json!({ "alerts": { "elements": "x" } }))).is_err());
        assert!(clean_theme(&jsval::spread(&base(), &json!({ "summary": "pas une composition" }))).is_err());
        assert!(clean_theme(&jsval::spread(&base(), &json!({ "summary": null }))).unwrap().get("summary").is_none());
        // contrôle avant partage : chaque composition compte
        let mut clean = clean_theme(&jsval::spread(
            &base(),
            &json!({ "alerts": { "width": 1920, "height": 1080, "elements": [{ "type": "image", "src": "images/bandeau.png", "x": 0, "y": 0, "w": 100, "h": 50 }] } }),
        ))
        .unwrap();
        assert_eq!(check(&clean, &files(&["theme.json"]), &[], None).problems, ["missing:images/bandeau.png"]);
        assert!(check(&clean, &files(&["theme.json", "images/bandeau.png"]), &[], None).problems.is_empty());
        assert_eq!(used_images(&clean), ["images/bandeau.png"]);
        clean["alerts"]["elements"][0]["style"] = json!("position:fixed");
        assert_eq!(check(&clean, &files(&["theme.json", "images/bandeau.png"]), &[], None).problems, ["adjusted:alerts.e1.style"]);
        clean["alerts"]["elements"].as_array_mut().unwrap().push(json!({ "type": "iframe" }));
        assert!(check(&clean, &files(&["theme.json", "images/bandeau.png"]), &[], None).problems.contains(&"adjusted:alerts.elements".to_string()));
        // le compteur reste obligatoire : c'est lui que montre la vignette du thème
        let mut no_counter = clean.clone();
        no_counter["counter"] = Value::Null;
        assert!(check(&no_counter, &[], &[], None).problems.contains(&"empty".to_string()));
        assert_eq!(check(&json!({ "format": 2 }), &[], &[], None).problems, ["theme:name"]);
        assert_eq!(check(&json!({ "format": 1, "name": "x" }), &[], &[], None).problems, ["theme:format"]);
    }

    #[test]
    fn boost_et_caster_se_composent_comme_les_autres() {
        let t = clean_theme(&jsval::spread(
            &base(),
            &json!({ "boost": crate::theme_starters::overlay_starter("boost", &compose::tr_keys), "caster": crate::theme_starters::overlay_starter("caster", &compose::tr_keys) }),
        ))
        .unwrap();
        let players = t["caster"]["elements"].as_array().unwrap().iter().filter(|e| e["type"] == "players").count();
        assert_eq!([&t["boost"]["gaugeGap"], &t["boost"]["width"], &t["caster"]["width"]], [&json!(12), &json!(480), &json!(1920)]);
        assert_eq!(players, 2);
        let mut clean = t.clone();
        assert!(check(&clean, &files(&["theme.json"]), &[], None).problems.is_empty());
        clean["caster"]["elements"][0]["team"] = json!(3);
        assert_eq!(check(&clean, &files(&["theme.json"]), &[], None).problems, ["adjusted:caster.e1.team"]);
    }

    #[test]
    fn controle_d_entree_dans_la_galerie() {
        let png = [&[0x89u8, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a][..], &[0u8; 40]].concat();
        let tj = jsval::stringify(&clean_theme(&jsval::spread(&base(), &json!({ "name": "Essai", "version": "1.0.0" }))).unwrap()).into_bytes();
        let f = |p: &str, d: &[u8]| ThemeFile::new(p, d.to_vec());
        assert!(review(&[f("theme.json", &tj), f("preview.png", &png)], Some("2.0.0")).problems.is_empty());
        assert_eq!(review(&[f("theme.json", &tj)], Some("2.0.0")).problems, ["no-preview"]);
        assert_eq!(review(&[f("preview.png", &png)], None).problems, ["theme:no-manifest"]);
        assert_eq!(review(&[f("theme.json", b"{pas du json")], None).problems, ["theme:unreadable"]);
        assert!(review(&[f("theme.json", &tj), f("preview.png", b"<svg onload=alert(1)>")], None).problems.contains(&"not-image:preview.png".to_string()));
        assert_eq!(review(&[f("theme.json", &tj), f("preview.png", &png), f("sounds/win.mp3", &[0; 10])], None).problems, ["sound:sounds/win.mp3"]);
        assert_eq!(review(&[f("theme.json", &tj), f("preview.png", &png), f("theme.css", b"*{}")], None).problems, ["file:theme.css"]);
        assert_eq!(review(&[f("theme.json", br#"{"name":"Vieux"}"#), f("preview.png", &png)], None).problems, ["theme:format"]);
        let mut raw: Value = serde_json::from_slice(&tj).unwrap();
        raw["counter"]["elements"][0]["onclick"] = json!("alert(1)");
        let adj = review(&[f("theme.json", jsval::stringify(&raw).as_bytes()), f("preview.png", &png)], None).problems;
        assert!(adj.iter().any(|p| p.starts_with("adjusted:")), "{adj:?}");
        let newer = jsval::stringify(&clean_theme(&jsval::spread(&base(), &json!({ "minApp": "9.0.0" }))).unwrap()).into_bytes();
        assert_eq!(review(&[f("theme.json", &newer), f("preview.png", &png)], Some("2.0.0")).problems, ["needs-newer-app"]);
    }
}
