//! Images du mode caster : logos des deux équipes et photos des joueurs (par pseudo), copie de `core/casterAssets.js`.
//! Rangées dans `<données>/caster` ; l'index (`caster.json`) garde le nom de fichier de chaque image.

use crate::jsval;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

const EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "svg"];
const MAX: usize = 5 * 1024 * 1024;

/// Clé d'un joueur : pseudo sans espaces autour, en minuscules, 40 caractères au plus.
pub fn key_of(name: &str) -> String {
    jsval::slice16(&jsval::js_trim(name).to_lowercase(), 40)
}

fn slug(s: &str) -> String {
    let plain: String = key_of(s).nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    let mut out = String::new();
    let mut run = false;
    for c in plain.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            // (les suites des bords donnent un tiret que la v2 retire : seules celles du milieu en laissent un)
            if run && !out.is_empty() {
                out.push('-');
            }
            run = false;
            out.push(c);
        } else {
            run = true;
        }
    }
    if out.is_empty() { "p".into() } else { out }
}

/// `Date.now().toString(36)`
fn base36(mut n: u64) -> String {
    const D: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::new();
    loop {
        s.push(D[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

pub struct CasterAssets {
    pub dir: PathBuf,
    index_file: PathBuf,
    logos: Map<String, Value>,
    photos: Map<String, Value>,
}

impl CasterAssets {
    pub fn new(dir: impl Into<PathBuf>) -> CasterAssets {
        let dir = dir.into();
        let index_file = dir.join("caster.json");
        let j = std::fs::read(&index_file).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        let pick = |k: &str| j.as_ref().and_then(|j| j.get(k)).filter(|v| jsval::truthy(Some(v))).and_then(Value::as_object).cloned().unwrap_or_default();
        CasterAssets { logos: pick("logos"), photos: pick("photos"), dir, index_file }
    }

    fn save_index(&self) {
        if let Err(e) = crate::store::write_atomic(&self.index_file, jsval::stringify_pretty(&json!({ "logos": self.logos, "photos": self.photos })).as_bytes()) {
            eprintln!("[caster] index des images non enregistré : {e}");
        }
    }

    fn unlink(&self, name: Option<&Value>) {
        if let Some(n) = name.and_then(Value::as_str).filter(|n| !n.is_empty()) {
            let _ = std::fs::remove_file(self.dir.join(n));
        }
    }

    fn key(kind: &str, key: &str) -> String {
        if kind == "logo" { if jsval::str_to_number(key) == 1.0 { "1".into() } else { "0".into() } } else { key_of(key) }
    }

    /// `kind` : `logo` (clé 0 ou 1) ou `photo` (clé = pseudo du joueur). Erreurs : `format`, `empty`, `size`, `name`.
    /// Renvoie le nom du fichier enregistré.
    pub fn save(&mut self, kind: &str, key: &str, buf: &[u8], ext: &str) -> Result<String, String> {
        let ext = ext.to_lowercase().replacen('.', "", 1);
        if !EXT.contains(&ext.as_str()) {
            return Err("format".into());
        }
        if buf.is_empty() {
            return Err("empty".into());
        }
        if buf.len() > MAX {
            return Err("size".into());
        }
        let k = Self::key(kind, key);
        if k.is_empty() {
            return Err("name".into());
        }
        let part = if kind == "logo" { k.clone() } else { slug(&k) };
        let name = format!("{kind}-{part}-{}.{ext}", base36(crate::util::now_ms().max(0) as u64));
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        std::fs::write(self.dir.join(&name), buf).map_err(|e| e.to_string())?;
        let map = if kind == "logo" { &self.logos } else { &self.photos };
        self.unlink(map.get(&k));
        let map = if kind == "logo" { &mut self.logos } else { &mut self.photos };
        map.insert(k, Value::from(name.clone()));
        self.save_index();
        Ok(name)
    }

    pub fn remove(&mut self, kind: &str, key: &str) -> bool {
        let k = Self::key(kind, key);
        let map = if kind == "logo" { &self.logos } else { &self.photos };
        if !map.get(&k).is_some_and(|v| jsval::truthy(Some(v))) {
            return false;
        }
        self.unlink(map.get(&k));
        let map = if kind == "logo" { &mut self.logos } else { &mut self.photos };
        map.shift_remove(&k);
        self.save_index();
        true
    }

    /// Échange les logos des deux équipes.
    pub fn swap_logos(&mut self) {
        let (l0, l1) = (self.logos.get("0").cloned(), self.logos.get("1").cloned());
        let mut m = Map::new();
        for (k, v) in [("0", l1), ("1", l0)] {
            if let Some(v) = v.filter(|v| jsval::truthy(Some(v))) {
                m.insert(k.into(), v);
            }
        }
        self.logos = m;
        self.save_index();
    }

    /// Chemin d'un fichier servi (seulement ceux de l'index).
    pub fn file(&self, name: &str) -> Option<PathBuf> {
        let known = self.logos.values().chain(self.photos.values()).any(|v| v.as_str() == Some(name));
        known.then(|| self.dir.join(name))
    }

    fn url(name: Option<&Value>) -> Option<String> {
        name.and_then(Value::as_str).filter(|n| !n.is_empty()).map(|n| format!("/caster-assets/{n}"))
    }

    pub fn logo_url(&self, i: u8) -> Option<String> {
        Self::url(self.logos.get(&i.to_string()))
    }

    pub fn photo_url(&self, player_name: &str) -> Option<String> {
        Self::url(self.photos.get(&key_of(player_name)))
    }

    /// `[{ name, url }]` des photos de joueurs.
    pub fn photos(&self) -> Vec<Value> {
        self.photos.iter().map(|(name, file)| json!({ "name": name, "url": format!("/caster-assets/{}", jsval::to_js_string(Some(file))) })).collect()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::themes::tests::Tmp;

    #[test]
    fn logos_photos_index_et_echange() {
        let t = Tmp::new("rlui-caster-");
        let mut a = CasterAssets::new(&t.0);
        assert_eq!(a.save("logo", "1", b"x", ".EXE").unwrap_err(), "format");
        assert_eq!(a.save("logo", "1", b"", "png").unwrap_err(), "empty");
        assert_eq!(a.save("photo", "   ", b"x", "png").unwrap_err(), "name");
        let l1 = a.save("logo", "1", b"png1", ".PNG").unwrap();
        assert!(l1.starts_with("logo-1-") && l1.ends_with(".png"));
        let p = a.save("photo", "  Zoxam Été ", b"jpg", "jpg").unwrap();
        assert!(p.starts_with("photo-zoxam-ete-"), "{p}");
        assert_eq!(a.photo_url("ZOXAM ÉTÉ").unwrap(), format!("/caster-assets/{p}"));
        assert_eq!(a.logo_url(1).unwrap(), format!("/caster-assets/{l1}"));
        assert!(a.logo_url(0).is_none());
        assert!(a.file(&l1).is_some() && a.file("../caster.json").is_none());
        // une nouvelle image remplace l'ancienne (fichier supprimé)
        std::thread::sleep(std::time::Duration::from_millis(2));
        let l1b = a.save("logo", "1", b"png2", "png").unwrap();
        assert!(!t.0.join(&l1).exists() && t.0.join(&l1b).exists());
        a.swap_logos();
        assert!(a.logo_url(1).is_none() && a.logo_url(0).is_some());
        // relu depuis le disque
        let b = CasterAssets::new(&t.0);
        assert_eq!(b.logo_url(0), a.logo_url(0));
        assert_eq!(b.photos(), vec![json!({ "name": "zoxam été", "url": format!("/caster-assets/{p}") })]);
        assert!(a.remove("photo", "Zoxam Été"));
        assert!(!a.remove("photo", "Zoxam Été"));
        assert!(!t.0.join(&p).exists());
        assert_eq!(slug("--a b--"), "a-b");
        assert_eq!(base36(35), "z");
    }
}
