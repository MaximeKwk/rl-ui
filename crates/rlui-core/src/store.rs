//! Persistance : réglages + sessions + historique des parties, dans un seul fichier `data.json`
//! (même format que la v2, repris sur place). Écriture atomique : `.tmp` → copie `.bak` → renommage.
//!
//! Les écritures sont regroupées : `save()` marque les données à écrire et prévient l'ordonnanceur
//! (`on_save`), qui appelle `flush()` 250 ms plus tard ; `write()` écrit tout de suite.

use crate::mmr::MmrData;
use crate::record::{MatchRecord, Session};
use crate::settings::{SECRET_SETTINGS, deep_merge, default_settings, migrate_defaults};
use crate::util::{new_uuid, now_ms};
use crate::vault::Vault;
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Nombre maximal de parties et de sessions gardées.
pub const MAX_MATCHES: usize = 20_000;
pub const MAX_SESSIONS: usize = 200;
/// Délai de regroupement des écritures.
pub const SAVE_DELAY_MS: u64 = 250;
/// Attente avant de réessayer une écriture qui a échoué (disque plein, fichier tenu par un antivirus…).
pub const RETRY_DELAY_MS: u64 = 5000;

pub struct Data {
    pub version: Value,
    pub settings: Value,
    pub sessions: Vec<Session>,
    pub current_session_id: Option<String>,
    pub matches: Vec<MatchRecord>,
    pub journal: Vec<Value>,
    pub market: Value,
    /// Suivi du MMR (vraies valeurs, parties en attente) : géré par [`crate::mmr::MmrTracker`].
    pub mmr: MmrData,
    /// Autres blocs (clés d'autres versions…) : gardés et réécrits tels quels.
    pub extra: Map<String, Value>,
}

impl Data {
    fn base() -> Data {
        Data {
            version: json!(1),
            settings: default_settings(),
            sessions: Vec::new(),
            current_session_id: None,
            matches: Vec::new(),
            journal: Vec::new(),
            market: json!({ "installed": {}, "favorites": [] }),
            mmr: MmrData::default(),
            extra: Map::new(),
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct OnDisk<'a> {
    version: &'a Value,
    settings: &'a Value,
    sessions: &'a [Session],
    current_session_id: &'a Option<String>,
    matches: &'a [MatchRecord],
    journal: &'a [Value],
    market: &'a Value,
    mmr: &'a MmrData,
    #[serde(flatten)]
    extra: &'a Map<String, Value>,
}

pub type SaveHook = Arc<dyn Fn() + Send + Sync>;

pub struct Store {
    pub dir: PathBuf,
    pub file: PathBuf,
    vault: Vault,
    pub data: Data,
    /// Secrets lus en clair (ancienne version) ou dans l'ancien format : à resceller.
    plain_secrets: bool,
    /// Secrets chiffrés illisibles ici : réécrits tels quels tant qu'ils ne sont pas remplacés.
    unreadable: Vec<(&'static str, &'static str, String)>,
    dirty: bool,
    on_save: Option<SaveHook>,
    /// data.json existe mais n'a pas pu être lu : mis de côté avant la prochaine écriture, jamais écrasé.
    main_unreadable: bool,
    /// Au démarrage, data.json était illisible (la copie de secours ou des données neuves l'ont remplacé).
    recovered: bool,
    last_error: Option<String>,
}

impl Store {
    /// Charge `<dir>/data.json` (ou sa copie `.bak`), sinon des données neuves.
    pub fn open(dir: &Path, vault: Vault) -> Store {
        let _ = std::fs::create_dir_all(dir);
        let file = dir.join("data.json");
        let mut st = Store {
            dir: dir.to_path_buf(),
            file,
            vault,
            data: Data::base(),
            plain_secrets: false,
            unreadable: Vec::new(),
            dirty: false,
            on_save: None,
            main_unreadable: false,
            recovered: false,
            last_error: None,
        };
        st.data = st.load();
        st.recovered = st.main_unreadable;
        // secrets encore en clair (ou au format de la v2) : on les chiffre tout de suite
        if st.plain_secrets && st.vault.available() {
            let _ = st.write();
        }
        st
    }

    fn load(&mut self) -> Data {
        let bak = bak_path(&self.file);
        for f in [self.file.clone(), bak] {
            let is_main = f == self.file;
            let bytes = match read_patiently(&f) {
                Ok(b) => b,
                Err(e) => {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        eprintln!("[store] lecture impossible {} : {e}", f.display());
                        self.main_unreadable |= is_main;
                    }
                    continue;
                }
            };
            let text = String::from_utf8_lossy(&bytes);
            // (un fichier retouché à la main peut commencer par un BOM UTF-8)
            let raw: Value = match serde_json::from_str(text.trim_start_matches('\u{feff}')) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("[store] lecture impossible {} : {e}", f.display());
                    self.main_unreadable |= is_main;
                    continue;
                }
            };
            let Value::Object(mut raw) = raw else {
                eprintln!("[store] lecture impossible {} : objet attendu", f.display());
                self.main_unreadable |= is_main;
                continue;
            };
            let mut data = Data::base();
            if let Some(v) = raw.shift_remove("version") {
                data.version = v;
            }
            if let Some(s) = raw.shift_remove("settings") {
                deep_merge(&mut data.settings, &s, false);
            }
            migrate_defaults(&mut data.settings);
            self.open_secrets(&mut data.settings);
            if let Some(Value::Array(a)) = raw.shift_remove("sessions") {
                data.sessions = a.iter().filter_map(Session::from_value).collect();
            }
            data.current_session_id = raw.shift_remove("currentSessionId").and_then(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned));
            if let Some(Value::Array(a)) = raw.shift_remove("matches") {
                data.matches = a.iter().filter_map(MatchRecord::from_value).collect();
            }
            if let Some(Value::Array(a)) = raw.shift_remove("journal") {
                data.journal = a;
            }
            if let Some(m) = raw.shift_remove("market") {
                data.market = m;
            }
            if let Some(m) = raw.shift_remove("mmr") {
                data.mmr = MmrData::from_value(&m);
            }
            data.extra = raw;
            let has_current = data.current_session_id.as_ref().is_some_and(|id| data.sessions.iter().any(|s| &s.id == id));
            if !has_current {
                new_session_in(&mut data);
            }
            return data;
        }
        let mut data = Data::base();
        new_session_in(&mut data);
        data
    }

    /// En mémoire les secrets sont en clair ; sur le disque ils sont chiffrés.
    fn open_secrets(&mut self, settings: &mut Value) {
        for (sec, key) in SECRET_SETTINGS {
            let Some(v) = settings.get(sec).and_then(|s| s.get(key)).and_then(Value::as_str).map(str::to_owned) else { continue };
            if v.is_empty() {
                continue;
            }
            let opened = if Vault::is_sealed(&v) {
                match self.vault.try_open(&v) {
                    Some(plain) => {
                        if Vault::is_legacy(&v) {
                            self.plain_secrets = true;
                        }
                        plain
                    }
                    None => {
                        self.unreadable.push((sec, key, v.clone()));
                        String::new()
                    }
                }
            } else {
                self.plain_secrets = true;
                v
            };
            settings[sec][key] = Value::String(opened);
        }
    }

    fn sealed_settings(&self) -> Value {
        let mut s = self.data.settings.clone();
        for (sec, key) in SECRET_SETTINGS {
            let Some(v) = s.get(sec).and_then(|x| x.get(key)).and_then(Value::as_str).map(str::to_owned) else { continue };
            let out = if v.is_empty() {
                match self.unreadable.iter().find(|(a, b, _)| *a == sec && *b == key) {
                    Some((_, _, orig)) => orig.clone(),
                    None => continue,
                }
            } else {
                self.vault.seal(&v)
            };
            s[sec][key] = Value::String(out);
        }
        s
    }

    /// Ordonnanceur des écritures (appelé à chaque `save()`).
    pub fn set_save_hook(&mut self, hook: SaveHook) {
        self.on_save = Some(hook);
    }

    pub fn vault(&self) -> &Vault {
        &self.vault
    }

    /// Données modifiées : écriture regroupée un peu plus tard.
    pub fn save(&mut self) {
        self.dirty = true;
        if let Some(h) = &self.on_save {
            h();
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Pourquoi la dernière écriture a échoué (`None` : tout est enregistré ou en attente normale).
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// data.json était illisible au démarrage.
    pub fn recovered(&self) -> bool {
        self.recovered
    }

    /// Délai avant la prochaine écriture : court d'habitude, plus long après un échec.
    pub fn save_delay_ms(&self) -> u64 {
        if self.last_error.is_some() { RETRY_DELAY_MS } else { SAVE_DELAY_MS }
    }

    /// Écrit maintenant si des changements attendent.
    pub fn flush(&mut self) {
        if self.dirty {
            let _ = self.write();
        }
    }

    /// Contenu de data.json tel qu'il sera écrit (secrets chiffrés).
    pub fn to_json(&self) -> serde_json::Result<String> {
        let settings = self.sealed_settings();
        let d = &self.data;
        serde_json::to_string(&OnDisk {
            version: &d.version,
            settings: &settings,
            sessions: &d.sessions,
            current_session_id: &d.current_session_id,
            matches: &d.matches,
            journal: &d.journal,
            market: &d.market,
            mmr: &d.mmr,
            extra: &d.extra,
        })
    }

    /// Écriture atomique immédiate. En cas d'échec, les données restent à écrire.
    pub fn write(&mut self) -> Result<(), String> {
        let res = (|| -> Result<(), String> {
            let json = self.to_json().map_err(|e| e.to_string())?;
            let tmp = self.file.with_extension("json.tmp");
            write_synced(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
            if self.main_unreadable {
                // fichier illisible : gardé à côté (récupérable à la main), et la copie de secours reste intacte
                if self.file.exists() {
                    std::fs::rename(&self.file, self.dir.join(format!("data.illisible-{}.json", now_ms()))).map_err(|e| e.to_string())?;
                }
                self.main_unreadable = false;
            } else if self.file.exists() {
                let _ = std::fs::copy(&self.file, bak_path(&self.file));
            }
            std::fs::rename(&tmp, &self.file).map_err(|e| e.to_string())
        })();
        if let Err(e) = &res {
            eprintln!("[store] écriture impossible : {e}");
        }
        self.dirty = res.is_err();
        self.last_error = res.as_ref().err().cloned();
        res
    }

    // ---- réglages
    pub fn settings(&self) -> &Value {
        &self.data.settings
    }

    pub fn settings_mut(&mut self) -> &mut Value {
        &mut self.data.settings
    }

    /// Patch venant de l'interface : fusion stricte (clés connues, types respectés).
    pub fn patch_settings(&mut self, patch: &Value) -> &Value {
        deep_merge(&mut self.data.settings, patch, true);
        self.save();
        &self.data.settings
    }

    // ---- sessions
    pub fn session(&self) -> &Session {
        let cur = self.data.current_session_id.as_deref();
        self.data.sessions.iter().rev().find(|s| Some(s.id.as_str()) == cur).or_else(|| self.data.sessions.last()).expect("au moins une session (créée au chargement)")
    }

    pub fn session_mut(&mut self) -> &mut Session {
        let cur = self.data.current_session_id.clone();
        let i = self.data.sessions.iter().rposition(|s| Some(&s.id) == cur.as_ref()).unwrap_or(self.data.sessions.len() - 1);
        &mut self.data.sessions[i]
    }

    pub fn current_session_id(&self) -> &str {
        self.data.current_session_id.as_deref().unwrap_or("")
    }

    pub fn new_session(&mut self) -> &Session {
        new_session_in(&mut self.data);
        // on ne garde que les 200 dernières sessions (les parties restent dans l'historique)
        let n = self.data.sessions.len();
        if n > MAX_SESSIONS {
            self.data.sessions.drain(0..n - MAX_SESSIONS);
        }
        self.save();
        self.data.sessions.last().unwrap()
    }

    /// Parties d'une session (la session en cours par défaut).
    pub fn session_matches(&self, session_id: Option<&str>) -> Vec<&MatchRecord> {
        let sid = session_id.unwrap_or(self.current_session_id());
        self.data.matches.iter().filter(|m| m.session_id.as_deref() == Some(sid)).collect()
    }

    pub fn last_activity(&self) -> i64 {
        let sid = self.current_session_id();
        match self.data.matches.iter().rev().find(|m| m.session_id.as_deref() == Some(sid)) {
            Some(m) => m.ended_at,
            None => self.session().started_at,
        }
    }

    /// Démarre une nouvelle session si la dernière activité est trop ancienne.
    pub fn auto_reset_if_idle(&mut self, now: i64) -> bool {
        let h = match &self.data.settings["session"]["autoResetHours"] {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::String(s) => s.trim().parse().unwrap_or(0.0),
            _ => 0.0,
        };
        if h.is_nan() || h <= 0.0 {
            return false;
        }
        let idle = now - self.last_activity();
        let sid = self.current_session_id().to_owned();
        let has_matches = self.data.matches.iter().any(|m| m.session_id.as_deref() == Some(&sid));
        if has_matches && idle as f64 > h * 3600e3 {
            self.new_session();
            return true;
        }
        false
    }

    // ---- parties
    pub fn has_match(&self, id: &str) -> bool {
        !id.is_empty() && self.data.matches.iter().any(|m| m.id == id)
    }

    pub fn get_match(&self, id: &str) -> Option<&MatchRecord> {
        self.data.matches.iter().rev().find(|m| m.id == id)
    }

    pub fn get_match_mut(&mut self, id: &str) -> Option<&mut MatchRecord> {
        self.data.matches.iter_mut().rev().find(|m| m.id == id)
    }

    /// Ajoute une partie à la session en cours.
    pub fn add_match(&mut self, mut record: MatchRecord) -> &MatchRecord {
        record.session_id = self.data.current_session_id.clone();
        self.data.matches.push(record);
        let n = self.data.matches.len();
        if n > MAX_MATCHES {
            self.data.matches.drain(0..n - MAX_MATCHES);
        }
        self.save();
        self.data.matches.last().unwrap()
    }

    /// Partie comptée après coup (depuis le diagnostic) : rangée à sa place dans le temps,
    /// dans la session de l'époque.
    pub fn insert_match(&mut self, mut record: MatchRecord) -> &MatchRecord {
        let sid = match self.data.sessions.iter().rev().find(|s| s.started_at <= record.ended_at) {
            Some(s) => s.id.clone(),
            None => self.session().id.clone(),
        };
        record.session_id = Some(sid);
        let ms = &mut self.data.matches;
        let mut i = ms.len();
        while i > 0 && ms[i - 1].ended_at > record.ended_at {
            i -= 1;
        }
        ms.insert(i, record);
        self.save();
        &self.data.matches[i]
    }

    pub fn remove_match(&mut self, id: &str) -> Option<MatchRecord> {
        let i = self.data.matches.iter().position(|m| m.id == id)?;
        let r = self.data.matches.remove(i);
        self.save();
        Some(r)
    }

    /// Retire la dernière partie de la session (optionnellement d'un résultat donné).
    pub fn remove_last(&mut self, result: Option<&str>) -> Option<MatchRecord> {
        let sid = self.data.current_session_id.clone();
        let i = self.data.matches.iter().rposition(|m| m.session_id == sid && result.is_none_or(|r| m.result == r))?;
        let r = self.data.matches.remove(i);
        self.save();
        Some(r)
    }

    /// Mémorise un identifiant de compte du joueur.
    pub fn learn_id(&mut self, id: &str) -> bool {
        if id.is_empty() || id.to_ascii_lowercase().starts_with("unknown|") {
            return false;
        }
        let Some(identity) = self.data.settings.get_mut("identity").and_then(Value::as_object_mut) else { return false };
        let ids = identity.entry("knownIds").or_insert_with(|| json!([]));
        if !ids.is_array() {
            *ids = json!([]);
        }
        let arr = ids.as_array_mut().unwrap();
        if arr.iter().any(|v| v.as_str() == Some(id)) {
            return false;
        }
        arr.push(Value::String(id.to_owned()));
        self.save();
        true
    }
}

/// Lecture qui patiente un peu si le fichier est tenu par un autre programme (antivirus, synchronisation…).
fn read_patiently(f: &Path) -> std::io::Result<Vec<u8>> {
    let mut tries = 0;
    loop {
        match std::fs::read(f) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            r => return r,
        }
    }
}

/// Remplace un fichier d'un coup : une écriture ratée laisse l'ancien contenu en place.
pub(crate) fn write_atomic(f: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = f.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let r = write_synced(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, f));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Écrit et attend que le contenu soit vraiment sur le disque : une coupure de courant juste après le
/// renommage ne laisse pas un fichier vide.
fn write_synced(f: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut h = std::fs::File::create(f)?;
    h.write_all(bytes)?;
    h.sync_all()
}

fn bak_path(file: &Path) -> PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(".bak");
    PathBuf::from(s)
}

fn new_session_in(data: &mut Data) {
    let s = Session { id: new_uuid(), started_at: now_ms(), extra: Map::new() };
    data.current_session_id = Some(s.id.clone());
    data.sessions.push(s);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub struct TmpDir(pub PathBuf);
    impl TmpDir {
        pub fn new() -> TmpDir {
            let p = std::env::temp_dir().join(format!("rlui-test-{}", new_uuid()));
            std::fs::create_dir_all(&p).unwrap();
            TmpDir(p)
        }
    }
    impl Drop for TmpDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn rec(id: &str, result: &str, ended_at: i64) -> MatchRecord {
        MatchRecord { id: id.into(), result: result.into(), ended_at, ..Default::default() }
    }

    #[test]
    fn donnees_neuves_puis_relues() {
        let d = TmpDir::new();
        let mut st = Store::open(&d.0, Vault::none());
        let sid = st.current_session_id().to_owned();
        assert!(!sid.is_empty());
        st.add_match(rec("a", "W", 10));
        st.patch_settings(&json!({ "language": "fr", "overlay": { "scale": 2 } }));
        assert!(st.is_dirty());
        st.flush();
        assert!(!st.is_dirty());
        let again = Store::open(&d.0, Vault::none());
        assert_eq!(again.current_session_id(), sid);
        assert_eq!(again.data.matches[0].session_id.as_deref(), Some(sid.as_str()));
        assert_eq!(again.settings()["language"], "fr");
        assert_eq!(again.settings()["overlay"]["scale"], 2);
    }

    #[test]
    fn bom_tolere_et_cles_inconnues_gardees() {
        let d = TmpDir::new();
        let src = "\u{feff}{\"version\":1,\"settings\":{\"futur\":7},\"matches\":[{\"id\":\"x\",\"endedAt\":5,\"result\":\"L\",\"overtime\":false,\"zz\":1}],\"mmr\":{\"algo\":3},\"autre\":[1]}";
        std::fs::write(d.0.join("data.json"), src).unwrap();
        let mut st = Store::open(&d.0, Vault::none());
        assert_eq!(st.data.matches.len(), 1);
        assert_eq!(st.settings()["futur"], 7);
        st.write().unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(d.0.join("data.json")).unwrap()).unwrap();
        assert_eq!(v["mmr"]["algo"], 3);
        assert_eq!(v["autre"], json!([1]));
        assert_eq!(v["matches"][0]["zz"], 1);
        assert_eq!(v["settings"]["futur"], 7);
        assert!(v["currentSessionId"].is_string());
    }

    #[test]
    fn bloc_mmr_type_relu_et_reecrit_a_l_identique() {
        let d = TmpDir::new();
        let mmr = r#"{"samples":[{"key":"a|11","accountId":"a","playlist":11,"mmr":1100,"mu":50,"tier":null,"partySize":1,"at":5},{"key":"a|11","accountId":"a","playlist":11,"mmr":1101.4,"mu":50.07,"tier":12,"at":6,"futur":[1]}],"last":{"a|11":{"mmr":1101.4,"mu":50.07,"tier":12,"at":6,"playlist":11,"accountId":"a"}},"pending":{"a|11":["x"],"a|13":[]},"algo":3,"autre":{"y":2}}"#;
        let rec = r#"{"key":"a|11","playlist":11,"before":1101.4,"after":1111,"delta":9.6,"status":"estimated","learned":false}"#;
        let src = format!(r#"{{"version":1,"matches":[{{"id":"x","endedAt":9,"result":"W","overtime":false,"mmr":{rec}}}],"mmr":{mmr},"apres":true}}"#);
        std::fs::write(d.0.join("data.json"), src).unwrap();
        let mut st = Store::open(&d.0, Vault::none());
        assert_eq!(st.data.mmr.samples.len(), 2);
        assert_eq!(st.data.mmr.algo, Some(3));
        assert_eq!(st.data.mmr.pending.get("a|11"), Some(&vec!["x".to_owned()]));
        assert!(!st.data.extra.contains_key("mmr") && st.data.extra.contains_key("apres"));
        st.write().unwrap();
        let text = std::fs::read_to_string(d.0.join("data.json")).unwrap();
        // même texte : entiers sans décimale, null gardé, champ absent toujours absent, clés inconnues gardées
        assert!(text.contains(&format!(r#","mmr":{mmr},"apres":true}}"#)), "{text}");
        assert!(text.contains(&format!(r#""mmr":{rec}"#)), "{text}");
        // bloc illisible : repart à vide, sans erreur
        std::fs::write(d.0.join("data.json"), r#"{"mmr":"abîmé"}"#).unwrap();
        let st = Store::open(&d.0, Vault::none());
        assert!(st.data.mmr.samples.is_empty() && st.data.mmr.algo.is_none());
        assert!(st.to_json().unwrap().contains(r#""mmr":{"samples":[],"last":{},"pending":{}}"#));
    }

    #[test]
    fn overlay_en_jeu_allume_apres_la_3_0_0_puis_choix_garde() {
        let d = TmpDir::new();
        std::fs::write(d.0.join("data.json"), r#"{"version":1,"settings":{"ingame":{"enabled":false,"counter":true},"app":{"onboarded":true}}}"#).unwrap();
        let mut st = Store::open(&d.0, Vault::none());
        assert_eq!(st.settings()["ingame"]["enabled"], true);
        // éteint ensuite : ce choix est enregistré avec l'indicateur, et gardé à la relecture
        st.patch_settings(&json!({ "ingame": { "enabled": false } }));
        st.flush();
        let again = Store::open(&d.0, Vault::none());
        assert_eq!(again.settings()["ingame"]["enabled"], false);
        assert_eq!(again.settings()["app"]["ingameIntro"], true);
        assert_eq!(again.settings()["app"]["onboarded"], true);
    }

    #[test]
    fn copie_de_secours_si_le_fichier_est_abime() {
        let d = TmpDir::new();
        let mut st = Store::open(&d.0, Vault::none());
        st.add_match(rec("a", "W", 1));
        st.write().unwrap();
        st.add_match(rec("b", "W", 2));
        st.write().unwrap(); // .bak = la version avec une seule partie
        std::fs::write(d.0.join("data.json"), "{ abîmé").unwrap();
        let again = Store::open(&d.0, Vault::none());
        assert_eq!(again.data.matches.len(), 1);
        assert!(!d.0.join("data.json.tmp").exists());
    }

    #[test]
    fn fichier_abime_mis_de_cote_et_copie_de_secours_intacte() {
        let d = TmpDir::new();
        let mut st = Store::open(&d.0, Vault::none());
        assert!(!st.recovered());
        st.add_match(rec("a", "W", 1));
        st.write().unwrap();
        st.write().unwrap();
        let bak = std::fs::read_to_string(d.0.join("data.json.bak")).unwrap();
        std::fs::write(d.0.join("data.json"), "{ abîmé").unwrap();
        let mut again = Store::open(&d.0, Vault::none());
        assert!(again.recovered());
        again.write().unwrap();
        assert_eq!(std::fs::read_to_string(d.0.join("data.json.bak")).unwrap(), bak);
        let kept: Vec<_> = std::fs::read_dir(&d.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("data.illisible-")).collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(std::fs::read_to_string(kept[0].path()).unwrap(), "{ abîmé");
        assert_eq!(Store::open(&d.0, Vault::none()).data.matches.len(), 1);
    }

    #[test]
    fn ecriture_ratee_reessayee() {
        let d = TmpDir::new();
        let mut st = Store::open(&d.0, Vault::none());
        // un dossier à la place du fichier temporaire : l'écriture échoue
        let tmp = d.0.join("data.json.tmp");
        std::fs::create_dir(&tmp).unwrap();
        st.add_match(rec("a", "W", 1));
        st.flush();
        assert!(st.is_dirty() && st.last_error().is_some());
        assert_eq!(st.save_delay_ms(), RETRY_DELAY_MS);
        std::fs::remove_dir(&tmp).unwrap();
        st.flush();
        assert!(!st.is_dirty() && st.last_error().is_none());
        assert_eq!(Store::open(&d.0, Vault::none()).data.matches.len(), 1);
    }

    #[test]
    fn sessions_et_parties() {
        let d = TmpDir::new();
        let mut st = Store::open(&d.0, Vault::none());
        st.session_mut().started_at = 1000;
        st.add_match(rec("a", "W", 2000));
        st.add_match(rec("b", "L", 3000));
        assert_eq!(st.last_activity(), 3000);
        assert!(!st.auto_reset_if_idle(3000 + 5 * 3_600_000));
        assert!(st.auto_reset_if_idle(3000 + 7 * 3_600_000));
        assert!(st.session_matches(None).is_empty());
        st.session_mut().started_at = 10_000;
        // partie comptée après coup : rangée dans la session de l'époque, à sa place
        let first_session = st.data.sessions[0].id.clone();
        st.insert_match(rec("late", "W", 2500));
        assert_eq!(st.data.matches[1].id, "late");
        assert_eq!(st.data.matches[1].session_id.as_deref(), Some(first_session.as_str()));
        st.add_match(rec("c", "W", 11_000));
        st.add_match(rec("d", "L", 12_000));
        assert_eq!(st.remove_last(Some("W")).unwrap().id, "c");
        assert_eq!(st.remove_last(None).unwrap().id, "d");
        assert!(st.remove_last(None).is_none());
        assert_eq!(st.remove_match("a").unwrap().id, "a");
        assert!(st.has_match("late") && !st.has_match(""));
        assert!(st.learn_id("Steam|1|0") && !st.learn_id("Steam|1|0") && !st.learn_id("Unknown|0|0"));
    }

    #[cfg(windows)]
    #[test]
    fn coffre_secrets_jamais_en_clair_sur_le_disque() {
        let d = TmpDir::new();
        let mut st = Store::open(&d.0, Vault::system(&d.0));
        st.patch_settings(&json!({ "obs": { "password": "MotDePasseOBS", "slToken": "jeton-streamlabs-123" } }));
        st.flush();
        let disk = std::fs::read_to_string(d.0.join("data.json")).unwrap();
        assert!(!disk.contains("MotDePasseOBS") && !disk.contains("jeton-streamlabs-123"), "rien en clair sur le disque");
        assert!(disk.contains("enc:v2:"));
        assert_eq!(st.settings()["obs"]["password"], "MotDePasseOBS", "en mémoire, la valeur reste utilisable");
        let again = Store::open(&d.0, Vault::system(&d.0));
        assert_eq!(again.settings()["obs"]["password"], "MotDePasseOBS");
        assert_eq!(again.settings()["obs"]["slToken"], "jeton-streamlabs-123");
    }

    #[cfg(windows)]
    #[test]
    fn coffre_anciens_secrets_en_clair_chiffres_au_demarrage() {
        let d = TmpDir::new();
        std::fs::write(d.0.join("data.json"), r#"{"settings":{"obs":{"password":"ancien"}}}"#).unwrap();
        let st = Store::open(&d.0, Vault::system(&d.0));
        assert_eq!(st.settings()["obs"]["password"], "ancien");
        assert!(!std::fs::read_to_string(d.0.join("data.json")).unwrap().contains("\"ancien\""));
        // sans chiffrement disponible (autre PC / autre compte) : illisible, donc vide plutôt que du charabia
        let mut blind = Store::open(&d.0, Vault::none());
        assert_eq!(blind.settings()["obs"]["password"], "");
        // … mais la valeur chiffrée n'est pas effacée du disque
        blind.write().unwrap();
        assert_eq!(Store::open(&d.0, Vault::system(&d.0)).settings()["obs"]["password"], "ancien");
    }
}
