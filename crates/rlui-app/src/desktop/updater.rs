//! Mises à jour depuis les releases GitHub (portage de `electron/updater.js`) :
//! - version installée : lecture de `latest.yml` (version, fichier, SHA-512), téléchargement en arrière-plan,
//!   vérification de l'empreinte, puis « Redémarrer pour installer » lance l'installeur en silencieux ;
//! - version portable (et développement, sur demande) : on signale seulement la nouvelle version (lien) ;
//! - version Microsoft Store : c'est le Store qui met à jour, on ne fait rien.
//!
//! Le réseau passe par le trait [`Fetch`] de `rlui-core` (un faux client dans les tests) ; le lancement de
//! l'installeur passe par un rappel, pour que les tests ne lancent rien.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use rlui_core::fetch::{Fetch, Request, encode_uri_component};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha512};

pub const REPO: &str = "MaximeKwk/rl-ui";
/// Page de la dernière release (lien « Télécharger » de la version portable).
pub const RELEASES: &str = "https://github.com/MaximeKwk/rl-ui/releases/latest";
/// Base des téléchargements des releases.
pub const DOWNLOAD_BASE: &str = "https://github.com/MaximeKwk/rl-ui/releases";
/// Vérification toutes les 4 h, la première 15 s après le démarrage (comme la v2).
pub const EVERY: Duration = Duration::from_secs(4 * 60 * 60);
/// Après un échec (pas de réseau au démarrage…) : nouvel essai après 10 min, puis de plus en plus espacé.
pub const RETRY: Duration = Duration::from_secs(10 * 60);
pub const FIRST_CHECK: Duration = Duration::from_secs(15);
/// Arguments de l'installeur NSIS d'electron-builder pour `quitAndInstall(isSilent = true, isForceRunAfter = true)`.
pub const INSTALL_ARGS: [&str; 3] = ["--updated", "/S", "--force-run"];
/// Désinstalleur posé à côté de l'exécutable par l'installeur NSIS (nom de la v2, gardé par un futur installeur v3) :
/// sa présence fait de RL-UI une version installée, mise à jour par l'installeur.
pub const UNINSTALLER: &str = "Uninstall RL-UI.exe";
/// Taille maximale acceptée pour l'installeur.
const MAX_INSTALLER: usize = 400 * 1024 * 1024;

/// Manière dont l'application est installée.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Installed,
    Portable,
    Store,
    Dev,
}

impl Mode {
    pub fn code(self) -> &'static str {
        match self {
            Mode::Installed => "installed",
            Mode::Portable => "portable",
            Mode::Store => "store",
            Mode::Dev => "dev",
        }
    }

    /// Mode d'après l'exécutable : `dev` (version de développement), Store (`\WindowsApps\`), installée si un
    /// installeur l'a posé (son désinstalleur [`UNINSTALLER`] à côté), sinon portable : RL-UI est un exécutable
    /// unique, qu'on ne remplace jamais tout seul (on signale seulement la nouvelle version).
    pub fn detect(exe: &Path, dev: bool) -> Mode {
        if dev {
            Mode::Dev
        } else if exe.to_string_lossy().to_ascii_lowercase().contains("\\windowsapps\\") {
            Mode::Store
        } else if exe.with_file_name(UNINSTALLER).is_file() {
            Mode::Installed
        } else {
            Mode::Portable
        }
    }
}

/// `newer(a, b)` de la v2 : `a` est-elle plus récente que `b` (trois nombres, `v` initial ignoré) ?
pub fn newer(a: &str, b: &str) -> bool {
    // String(a).replace(/^v/, '').split('.').map(Number) puis `|| 0` : une partie illisible (NaN) vaut 0
    let parts = |s: &str| -> [f64; 3] {
        let s = s.strip_prefix('v').unwrap_or(s);
        let mut out = [0.0; 3];
        for (i, p) in s.split('.').take(3).enumerate() {
            let p = p.trim();
            let n = if p.is_empty() { 0.0 } else { p.parse::<f64>().unwrap_or(f64::NAN) };
            out[i] = if n.is_nan() { 0.0 } else { n };
        }
        out
    };
    let (pa, pb) = (parts(a), parts(b));
    for i in 0..3 {
        if pa[i] != pb[i] {
            return pa[i] > pb[i];
        }
    }
    false
}

/// Contenu utile de `latest.yml` (electron-builder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Latest {
    pub version: String,
    /// Nom du fichier de l'installeur dans la release
    pub path: String,
    /// SHA-512 en base64
    pub sha512: String,
    pub size: Option<u64>,
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    let q = (v.starts_with('\'') && v.ends_with('\'')) || (v.starts_with('"') && v.ends_with('"'));
    if q && v.len() >= 2 { v[1..v.len() - 1].to_owned() } else { v.to_owned() }
}

/// Lit `latest.yml` : clés de premier niveau `version`, `path`, `sha512`, et la liste `files` (url, sha512, size).
/// `None` s'il manque la version, le fichier ou l'empreinte, ou si le nom de fichier n'est pas un simple nom d'`.exe`.
pub fn parse_latest(text: &str) -> Option<Latest> {
    let mut top: Map<String, Value> = Map::new();
    let mut files: Vec<Map<String, Value>> = Vec::new();
    let mut in_files = false;
    for line in text.lines() {
        let l = line.trim_end();
        if l.trim().is_empty() || l.trim_start().starts_with('#') {
            continue;
        }
        let body = l.trim_start();
        if !l.starts_with(' ') {
            in_files = false;
            if let Some((k, v)) = body.split_once(':') {
                if k == "files" && v.trim().is_empty() {
                    in_files = true;
                } else {
                    top.insert(k.trim().to_owned(), Value::String(unquote(v)));
                }
            }
            continue;
        }
        if !in_files {
            continue;
        }
        let (start, kv) = match body.strip_prefix("- ") {
            Some(rest) => (true, rest),
            None => (false, body),
        };
        if start || files.is_empty() {
            files.push(Map::new());
        }
        if let (Some(f), Some((k, v))) = (files.last_mut(), kv.split_once(':')) {
            f.insert(k.trim().to_owned(), Value::String(unquote(v)));
        }
    }
    let s = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_str).map(str::to_owned).filter(|v| !v.is_empty());
    let version = s(&top, "version")?;
    let path = s(&top, "path").or_else(|| files.first().and_then(|f| s(f, "url")))?;
    let entry = files.iter().find(|f| s(f, "url").as_deref() == Some(path.as_str()));
    let sha512 = s(&top, "sha512").or_else(|| entry.and_then(|f| s(f, "sha512")))?;
    let size = entry.and_then(|f| s(f, "size")).and_then(|v| v.parse().ok());
    let plain = !path.contains(['/', '\\', ':']) && !path.starts_with('.') && path.to_ascii_lowercase().ends_with(".exe");
    plain.then_some(Latest { version, path, sha512, size })
}

/// Attente avant la prochaine vérification, après `failures` échecs de suite.
pub fn next_check(failures: u32) -> Duration {
    if failures == 0 { EVERY } else { RETRY.saturating_mul(1 << (failures - 1).min(8)).min(EVERY) }
}

/// L'empreinte SHA-512 (base64, comme dans `latest.yml`) correspond-elle ?
pub fn verify_sha512(bytes: &[u8], b64: &str) -> bool {
    let Ok(want) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else { return false };
    want.len() == 64 && Sha512::digest(bytes).as_slice() == want.as_slice()
}

/// Lance l'installeur (`exe`, arguments) sans attendre ; le vrai : [`launch_detached`].
pub type Launcher = Arc<dyn Fn(&Path, &[&str]) -> std::io::Result<()> + Send + Sync>;
/// Reçoit chaque nouvel état (pour `engine.set_update_status`).
pub type OnStatus = Arc<dyn Fn(&Value) + Send + Sync>;

/// Lance un programme détaché (l'application peut quitter juste après).
pub fn launch_detached(exe: &Path, args: &[&str]) -> std::io::Result<()> {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x0000_0008 | 0x0000_0200);
    }
    cmd.spawn().map(|_| ())
}

pub struct UpdaterOptions {
    pub fetch: Arc<dyn Fetch>,
    /// Version installée
    pub version: String,
    pub mode: Mode,
    /// Dossier où l'installeur est téléchargé (hors des données de l'utilisateur, ex. `%LOCALAPPDATA%\RL-UI-v3\updates`)
    pub dir: PathBuf,
    pub on_status: OnStatus,
    pub launcher: Launcher,
    /// Base des téléchargements ([`DOWNLOAD_BASE`] ; un faux serveur dans les tests)
    pub base: String,
}

impl UpdaterOptions {
    pub fn new(fetch: Arc<dyn Fetch>, version: &str, mode: Mode, dir: PathBuf, on_status: impl Fn(&Value) + Send + Sync + 'static) -> UpdaterOptions {
        UpdaterOptions { fetch, version: version.to_owned(), mode, dir, on_status: Arc::new(on_status), launcher: Arc::new(launch_detached), base: DOWNLOAD_BASE.to_owned() }
    }
}

pub struct Updater {
    o: UpdaterOptions,
    status: Mutex<Value>,
    /// Installeur téléchargé et vérifié
    file: Mutex<Option<PathBuf>>,
    /// Une vérification à la fois
    busy: tokio::sync::Mutex<()>,
}

impl Updater {
    pub fn new(o: UpdaterOptions) -> Updater {
        let status = json!({ "state": "idle", "mode": o.mode.code() });
        Updater { o, status: Mutex::new(status), file: Mutex::new(None), busy: tokio::sync::Mutex::new(()) }
    }

    pub fn mode(&self) -> Mode {
        self.o.mode
    }

    pub fn status(&self) -> Value {
        self.status.lock().unwrap().clone()
    }

    /// `_set` de la v2 : fusion avec l'état précédent, `mode` et `current` toujours à jour.
    fn set(&self, patch: Value) {
        let st = {
            let mut st = self.status.lock().unwrap();
            if let (Value::Object(cur), Value::Object(p)) = (&mut *st, patch) {
                cur.extend(p);
                cur.insert("mode".into(), Value::from(self.o.mode.code()));
                cur.insert("current".into(), Value::from(self.o.version.clone()));
            }
            st.clone()
        };
        (self.o.on_status)(&st);
    }

    fn fail(&self, e: impl std::fmt::Display) {
        let msg: String = e.to_string().lines().next().unwrap_or("").chars().take(200).collect();
        self.set(json!({ "state": "error", "error": msg }));
    }

    /// Premier état publié (`start()` de la v2, sans les minuteries : voir [`Updater::run`]).
    pub fn start(&self) {
        self.set(json!({ "state": "idle" }));
    }

    /// Boucle de vérification : 15 s après le démarrage puis toutes les 4 h, si `enabled()` (réglage
    /// `app.autoUpdate`). À lancer avec `tokio::spawn` ; ne fait rien pour le Store et le développement.
    pub async fn run(self: Arc<Self>, enabled: impl Fn() -> bool + Send + 'static) {
        if matches!(self.o.mode, Mode::Store | Mode::Dev) {
            return;
        }
        tokio::time::sleep(FIRST_CHECK).await;
        let mut failures = 0;
        loop {
            let on = enabled();
            let failed = self.check(false, on).await["state"] == "error";
            failures = if on && failed { failures + 1 } else { 0 };
            tokio::time::sleep(next_check(failures)).await;
        }
    }

    /// Vérifie (et, version installée, télécharge) ; `manual` : bouton « Vérifier » (passe outre `enabled`).
    pub async fn check(&self, manual: bool, enabled: bool) -> Value {
        if !manual && !enabled {
            return self.status();
        }
        let _guard = self.busy.lock().await;
        match self.o.mode {
            Mode::Store => {}
            Mode::Dev if !manual => {}
            Mode::Installed => {
                if self.status()["state"] == "ready" {
                    return self.status();
                }
                self.set(json!({ "state": "checking" }));
                match self.latest().await {
                    Err(e) => self.fail(e),
                    Ok(l) if !newer(&l.version, &self.o.version) => {
                        self.clean(None);
                        self.set(json!({ "state": "none", "checkedAt": now_ms() }));
                    }
                    Ok(l) => {
                        // déjà téléchargé lors d'un lancement précédent (et vérifié à nouveau) : rien à reprendre
                        let file = match self.downloaded(&l).await {
                            Some(f) => Ok(f),
                            None => {
                                self.set(json!({ "state": "downloading", "version": l.version, "percent": 0 }));
                                self.download(&l).await
                            }
                        };
                        match file {
                            Ok(file) => {
                                self.clean(Some(&l.path));
                                *self.file.lock().unwrap() = Some(file);
                                self.set(json!({ "state": "ready", "version": l.version, "percent": 100 }));
                            }
                            Err(e) => self.fail(e),
                        }
                    }
                }
            }
            Mode::Portable | Mode::Dev => {
                self.set(json!({ "state": "checking" }));
                match self.latest().await {
                    Err(e) => self.fail(e),
                    Ok(l) if newer(&l.version, &self.o.version) => {
                        let v = l.version.strip_prefix('v').unwrap_or(&l.version).to_owned();
                        self.set(json!({ "state": "manual", "version": v, "url": RELEASES }));
                    }
                    Ok(_) => self.set(json!({ "state": "none", "checkedAt": now_ms() })),
                }
            }
        }
        self.status()
    }

    async fn latest(&self) -> Result<Latest, String> {
        let url = format!("{}/latest/download/latest.yml", self.o.base);
        let r = self.o.fetch.fetch(request(url, 15, 64 * 1024)).await.map_err(|e| e.to_string())?;
        if r.status != 200 {
            return Err(format!("HTTP {}", r.status));
        }
        parse_latest(&String::from_utf8_lossy(&r.body)).ok_or_else(|| "latest.yml illisible".to_owned())
    }

    async fn downloaded(&self, l: &Latest) -> Option<PathBuf> {
        let file = self.o.dir.join(&l.path);
        let bytes = tokio::fs::read(&file).await.ok()?;
        verify_sha512(&bytes, &l.sha512).then_some(file)
    }

    /// Retire les installeurs qui ne servent plus, sauf `keep`.
    fn clean(&self, keep: Option<&str>) {
        for e in std::fs::read_dir(&self.o.dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if keep != Some(name.as_str()) && name.starts_with("RL-UI") && (name.ends_with(".exe") || name.ends_with(".part")) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    async fn download(&self, l: &Latest) -> Result<PathBuf, String> {
        let tag = if l.version.starts_with('v') { l.version.clone() } else { format!("v{}", l.version) };
        let url = format!("{}/download/{}/{}", self.o.base, encode_uri_component(&tag), encode_uri_component(&l.path));
        let r = self.o.fetch.fetch(request(url, 30 * 60, MAX_INSTALLER)).await.map_err(|e| e.to_string())?;
        if r.status != 200 {
            return Err(format!("HTTP {}", r.status));
        }
        if r.body.len() > MAX_INSTALLER || l.size.is_some_and(|s| s != r.body.len() as u64) {
            return Err("taille de l'installeur inattendue".into());
        }
        if !verify_sha512(&r.body, &l.sha512) {
            return Err("empreinte SHA-512 de l'installeur incorrecte".into());
        }
        tokio::fs::create_dir_all(&self.o.dir).await.map_err(|e| e.to_string())?;
        let file = self.o.dir.join(&l.path);
        let part = self.o.dir.join(format!("{}.part", l.path));
        tokio::fs::write(&part, &r.body).await.map_err(|e| e.to_string())?;
        tokio::fs::rename(&part, &file).await.map_err(|e| e.to_string())?;
        Ok(file)
    }

    /// Lance l'installeur téléchargé en silencieux (il relance l'application) ; `false` s'il n'y a rien de prêt.
    /// `main.rs` arrête le moteur et quitte juste après.
    pub fn install(&self) -> bool {
        if self.status()["state"] != "ready" {
            return false;
        }
        let Some(file) = self.file.lock().unwrap().clone() else { return false };
        match (self.o.launcher)(&file, &INSTALL_ARGS) {
            Ok(()) => true,
            Err(e) => {
                self.fail(e);
                false
            }
        }
    }
}

fn request(url: String, timeout_secs: u64, limit: usize) -> Request {
    let mut r = Request::get(url).header("User-Agent", "RL-UI");
    r.timeout = Some(Duration::from_secs(timeout_secs));
    r.limit = Some(limit);
    r
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rlui_core::fetch::{FetchError, FetchFuture, Response};
    use std::collections::HashMap;

    const YML: &str = "version: 3.1.0
files:
  - url: RL-UI-Setup-3.1.0.exe
    sha512: SHA
    size: SIZE
    isAdminRightsRequired: false
path: RL-UI-Setup-3.1.0.exe
sha512: SHA
releaseDate: '2026-12-01T10:00:00.000Z'
";

    /// Faux client : réponses par URL, et journal des URL demandées. Aucun accès au réseau.
    struct Fake {
        routes: HashMap<String, (u16, Vec<u8>)>,
        log: Mutex<Vec<String>>,
    }

    impl Fetch for Fake {
        fn fetch(&self, req: Request) -> FetchFuture<'_> {
            self.log.lock().unwrap().push(req.url.clone());
            let r = self.routes.get(&req.url).cloned();
            Box::pin(async move {
                match r {
                    Some((status, body)) => Ok(Response { status, headers: vec![], body }),
                    None => Err(FetchError::Network("connexion refusée".into())),
                }
            })
        }
    }

    const BASE: &str = "http://127.0.0.1:9/releases";

    fn sha(b: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(Sha512::digest(b))
    }

    fn yml_for(installer: &[u8], version: &str) -> String {
        YML.replace("3.1.0", version).replace("SHA", &sha(installer)).replace("SIZE", &installer.len().to_string())
    }

    type Launched = Arc<Mutex<Vec<(PathBuf, Vec<String>)>>>;

    struct Setup {
        up: Updater,
        fake: Arc<Fake>,
        launched: Launched,
        statuses: Arc<Mutex<Vec<Value>>>,
        dir: PathBuf,
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn setup(mode: Mode, version: &str, routes: Vec<(&str, u16, Vec<u8>)>) -> Setup {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("rlui-v3-updater-test-{}-{n}", std::process::id()));
        let fake = Arc::new(Fake { routes: routes.into_iter().map(|(u, s, b)| (format!("{BASE}{u}"), (s, b))).collect(), log: Mutex::new(vec![]) });
        let launched: Launched = Arc::new(Mutex::new(Vec::new()));
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let st = statuses.clone();
        let mut o = UpdaterOptions::new(fake.clone(), version, mode, dir.clone(), move |s| st.lock().unwrap().push(s.clone()));
        o.base = BASE.into();
        let l = launched.clone();
        o.launcher = Arc::new(move |p: &Path, a: &[&str]| {
            l.lock().unwrap().push((p.to_owned(), a.iter().map(|s| s.to_string()).collect()));
            Ok(())
        });
        Setup { up: Updater::new(o), fake, launched, statuses, dir }
    }

    fn states(s: &Setup) -> Vec<String> {
        s.statuses.lock().unwrap().iter().map(|v| v["state"].as_str().unwrap_or("").to_owned()).collect()
    }

    #[test]
    fn comparaison_des_versions() {
        assert!(newer("v3.0.1", "3.0.0"));
        assert!(newer("3.1.0", "v3.0.9"));
        assert!(newer("4", "3.9.9"));
        assert!(newer("3.10.0", "3.9.0"));
        assert!(!newer("3.0.0", "3.0.0"));
        assert!(!newer("v3.0.0", "3.0"));
        assert!(!newer("2.9.9", "3.0.0"));
        // partie illisible : 0, comme `Number('x') || 0`
        assert!(!newer("3.0.x", "3.0.0"));
        assert!(!newer("3.0.1-beta", "3.0.0"));
    }

    #[test]
    fn lecture_de_latest_yml() {
        let l = parse_latest(&yml_for(b"abc", "3.1.0")).unwrap();
        assert_eq!(l, Latest { version: "3.1.0".into(), path: "RL-UI-Setup-3.1.0.exe".into(), sha512: sha(b"abc"), size: Some(3) });
        // sans `path` de premier niveau : le premier fichier de la liste
        let l = parse_latest("version: \"3.2.0\"\nfiles:\n  - url: 'A B.exe'\n    sha512: xyz\n").unwrap();
        assert_eq!((l.path.as_str(), l.sha512.as_str(), l.size), ("A B.exe", "xyz", None));
        // incomplet ou nom de fichier dangereux
        assert_eq!(parse_latest("version: 1\n"), None);
        assert_eq!(parse_latest("version: 1\npath: ..\\x.exe\nsha512: a\n"), None);
        assert_eq!(parse_latest("version: 1\npath: a/x.exe\nsha512: a\n"), None);
        assert_eq!(parse_latest("version: 1\npath: x.msi\nsha512: a\n"), None);
    }

    #[test]
    fn empreinte_et_mode() {
        assert!(verify_sha512(b"installeur", &sha(b"installeur")));
        assert!(!verify_sha512(b"installeur!", &sha(b"installeur")));
        assert!(!verify_sha512(b"x", "pas du base64 !"));
        assert!(!verify_sha512(b"x", "YWJj"));
        assert_eq!(Mode::detect(Path::new("C:\\Program Files\\WindowsApps\\Zoxam.RL-UI\\RL-UI.exe"), false), Mode::Store);
        assert_eq!(Mode::detect(Path::new("C:\\x\\RL-UI.exe"), true), Mode::Dev);
        // exécutable seul : portable ; désinstalleur à côté : installée
        let dir = std::env::temp_dir().join(format!("rlui-mode-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Mode::detect(&dir.join("RL-UI.exe"), false), Mode::Portable);
        std::fs::write(dir.join(UNINSTALLER), b"MZ").unwrap();
        assert_eq!(Mode::detect(&dir.join("RL-UI.exe"), false), Mode::Installed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn version_installee_telecharge_verifie_et_installe() {
        let exe = b"MZ faux installeur".to_vec();
        let s = setup(Mode::Installed, "3.0.0", vec![("/latest/download/latest.yml", 200, yml_for(&exe, "3.1.0").into_bytes()), ("/download/v3.1.0/RL-UI-Setup-3.1.0.exe", 200, exe.clone())]);
        assert!(!s.up.install(), "rien de prêt");
        let st = s.up.check(false, true).await;
        assert_eq!(st["state"], "ready");
        assert_eq!(st["version"], "3.1.0");
        assert_eq!(st["current"], "3.0.0");
        assert_eq!(st["mode"], "installed");
        assert_eq!(states(&s), ["checking", "downloading", "ready"]);
        let file = s.dir.join("RL-UI-Setup-3.1.0.exe");
        assert_eq!(std::fs::read(&file).unwrap(), exe);
        assert!(!s.dir.join("RL-UI-Setup-3.1.0.exe.part").exists());
        // déjà prêt : pas de second téléchargement
        s.up.check(true, true).await;
        assert_eq!(s.fake.log.lock().unwrap().len(), 2);
        assert!(s.up.install());
        let l = s.launched.lock().unwrap();
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].0, file);
        assert_eq!(l[0].1, ["--updated", "/S", "--force-run"]);
    }

    #[tokio::test]
    async fn installeur_deja_la_reutilise_et_anciens_retires() {
        let exe = b"MZ faux installeur".to_vec();
        let s = setup(Mode::Installed, "3.0.0", vec![("/latest/download/latest.yml", 200, yml_for(&exe, "3.1.0").into_bytes()), ("/download/v3.1.0/RL-UI-Setup-3.1.0.exe", 200, exe.clone())]);
        std::fs::create_dir_all(&s.dir).unwrap();
        for f in ["RL-UI-Setup-3.0.0.exe", "RL-UI-Setup-3.1.0.exe.part", "autre.txt"] {
            std::fs::write(s.dir.join(f), b"x").unwrap();
        }
        std::fs::write(s.dir.join("RL-UI-Setup-3.1.0.exe"), &exe).unwrap();
        assert_eq!(s.up.check(false, true).await["state"], "ready");
        assert_eq!(s.fake.log.lock().unwrap().len(), 1, "seul latest.yml est demandé");
        let mut left: Vec<String> = std::fs::read_dir(&s.dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        left.sort();
        assert_eq!(left, ["RL-UI-Setup-3.1.0.exe", "autre.txt"]);
        assert!(s.up.install());
        // fichier abîmé : retéléchargé
        let s = setup(Mode::Installed, "3.0.0", vec![("/latest/download/latest.yml", 200, yml_for(&exe, "3.1.0").into_bytes()), ("/download/v3.1.0/RL-UI-Setup-3.1.0.exe", 200, exe.clone())]);
        std::fs::create_dir_all(&s.dir).unwrap();
        std::fs::write(s.dir.join("RL-UI-Setup-3.1.0.exe"), b"coupe").unwrap();
        assert_eq!(s.up.check(false, true).await["state"], "ready");
        assert_eq!(std::fs::read(s.dir.join("RL-UI-Setup-3.1.0.exe")).unwrap(), exe);
    }

    #[test]
    fn nouvel_essai_rapproche_apres_un_echec() {
        assert_eq!(next_check(0), EVERY);
        assert_eq!(next_check(1), RETRY);
        assert_eq!(next_check(2), RETRY * 2);
        assert_eq!(next_check(40), EVERY);
    }

    #[tokio::test]
    async fn empreinte_fausse_rien_d_installe() {
        let exe = b"MZ vrai".to_vec();
        let s = setup(Mode::Installed, "3.0.0", vec![("/latest/download/latest.yml", 200, yml_for(&exe, "3.1.0").into_bytes()), ("/download/v3.1.0/RL-UI-Setup-3.1.0.exe", 200, b"MZ faux".to_vec())]);
        // même taille, contenu différent : c'est l'empreinte qui refuse
        let st = s.up.check(false, true).await;
        assert_eq!(st["state"], "error");
        assert!(st["error"].as_str().unwrap().contains("SHA-512"), "{st}");
        assert!(!s.dir.join("RL-UI-Setup-3.1.0.exe").exists());
        assert!(!s.up.install());
        assert!(s.launched.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_jour_desactive_et_erreurs() {
        let s = setup(Mode::Installed, "3.1.0", vec![("/latest/download/latest.yml", 200, yml_for(b"x", "3.1.0").into_bytes())]);
        // désactivé (réglage app.autoUpdate) : rien, sauf vérification manuelle
        assert_eq!(s.up.check(false, false).await["state"], "idle");
        assert!(s.fake.log.lock().unwrap().is_empty());
        let st = s.up.check(true, false).await;
        assert_eq!(st["state"], "none");
        assert!(st["checkedAt"].as_i64().unwrap() > 0);
        // serveur injoignable / HTTP 404
        let s = setup(Mode::Installed, "3.0.0", vec![]);
        let st = s.up.check(false, true).await;
        assert_eq!((st["state"].as_str(), st["error"].as_str()), (Some("error"), Some("connexion refusée")));
        let s = setup(Mode::Installed, "3.0.0", vec![("/latest/download/latest.yml", 404, vec![])]);
        assert_eq!(s.up.check(false, true).await["error"], "HTTP 404");
    }

    #[tokio::test]
    async fn portable_store_et_developpement() {
        let yml = yml_for(b"x", "3.1.0").into_bytes();
        let s = setup(Mode::Portable, "3.0.0", vec![("/latest/download/latest.yml", 200, yml.clone())]);
        let st = s.up.check(false, true).await;
        assert_eq!((st["state"].as_str(), st["version"].as_str(), st["url"].as_str()), (Some("manual"), Some("3.1.0"), Some(RELEASES)));
        assert_eq!(s.fake.log.lock().unwrap().len(), 1, "pas de téléchargement en portable");
        let s = setup(Mode::Store, "3.0.0", vec![("/latest/download/latest.yml", 200, yml.clone())]);
        assert_eq!(s.up.check(true, true).await["state"], "idle");
        assert!(s.fake.log.lock().unwrap().is_empty());
        let s = setup(Mode::Dev, "3.0.0", vec![("/latest/download/latest.yml", 200, yml)]);
        assert_eq!(s.up.check(false, true).await["state"], "idle");
        assert_eq!(s.up.check(true, true).await["state"], "manual");
    }
}
