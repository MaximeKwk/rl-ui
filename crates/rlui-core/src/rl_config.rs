//! Localisation de Rocket League (Steam / Epic), configuration de la Stats API officielle
//! (`TAGame\Config\DefaultStatsAPI.ini` dans le dossier du jeu, `TAStatsAPI.ini` dans Documents)
//! et mode d'affichage du jeu (`TASystemSettings.ini`) pour l'overlay en jeu.

use crate::util::{Num, js_num_str};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const SECTION: &str = "TAGame.MatchStatsExporter_TA";
pub const DEFAULT_PORT: f64 = 49123.0;
pub const DEFAULT_WEB_PORT: f64 = 49124.0;
pub const DEFAULT_RATE: f64 = 1.0;

// ---------------------------------------------------------------- INI minimaliste

/// Sections → clés → valeurs (commentaires `;` / `#` ignorés ; une clé répétée garde la dernière valeur).
pub type Ini = HashMap<String, HashMap<String, String>>;

pub fn parse_ini(text: &str) -> Ini {
    let mut out: Ini = HashMap::new();
    let mut sec: Option<String> = None;
    for raw in text.split('\n') {
        let line = raw.strip_suffix('\r').unwrap_or(raw).trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.len() >= 3 && line.starts_with('[') && line.ends_with(']') {
            let s = line[1..line.len() - 1].trim().to_owned();
            out.entry(s.clone()).or_default();
            sec = Some(s);
            continue;
        }
        if let (Some(eq), Some(s)) = (line.find('='), &sec)
            && eq > 0
        {
            out.get_mut(s).unwrap().insert(line[..eq].trim().to_owned(), line[eq + 1..].trim().to_owned());
        }
    }
    out
}

/// Ligne `clé=valeur` d'une section : la clé (sans espaces autour), si la ligne en est une.
fn ini_key(line: &str) -> Option<&str> {
    let eq = line.find('=')?;
    let pre = &line[..eq];
    let key = pre.trim();
    (!key.is_empty() && !pre.contains(';') && !pre.contains('#')).then_some(key)
}

fn is_section_line(l: &str) -> bool {
    let t = l.trim();
    t.len() >= 3 && t.starts_with('[') && t.ends_with(']')
}

/// Écrit des valeurs dans une section en préservant le reste du fichier (commentaires, autres sections,
/// fins de ligne). Section absente : créée en tête.
pub fn set_ini_values(text: &str, section: &str, values: &[(&str, String)]) -> String {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = if text.is_empty() { Vec::new() } else { text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_owned()).collect() };
    let header = format!("[{section}]");
    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        let mut block = vec![header];
        block.extend(values.iter().map(|(k, v)| format!("{k}={v}")));
        block.push(String::new());
        block.extend(lines);
        return block.join(eol);
    };
    let end = lines.iter().enumerate().position(|(i, l)| i > start && is_section_line(l)).unwrap_or(lines.len());
    let mut pending: Vec<(&str, &String)> = values.iter().map(|(k, v)| (*k, v)).collect();
    for line in lines.iter_mut().take(end).skip(start + 1) {
        let Some(key) = ini_key(line).map(str::to_owned) else { continue };
        if let Some(i) = pending.iter().position(|(k, _)| *k == key) {
            *line = format!("{key}={}", pending[i].1);
            pending.remove(i);
        }
    }
    if !pending.is_empty() {
        // on insère après la dernière ligne non vide de la section
        let mut at = end;
        while at > start + 1 && lines[at - 1].trim().is_empty() {
            at -= 1;
        }
        let new: Vec<String> = pending.iter().map(|(k, v)| format!("{k}={v}")).collect();
        lines.splice(at..at, new);
    }
    lines.join(eol)
}

/// Les fichiers du jeu sont en latin1.
pub fn read_latin1(file: &Path) -> std::io::Result<String> {
    Ok(std::fs::read(file)?.iter().map(|&b| b as char).collect())
}

fn write_latin1(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(file, text.chars().map(|c| c as u32 as u8).collect::<Vec<u8>>())
}

// ---------------------------------------------------------------- Stats API

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StatsIni {
    pub file: String,
    pub exists: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<bool>,
    #[serde(rename = "Port", skip_serializing_if = "Option::is_none")]
    pub port: Option<Num>,
    #[serde(rename = "WebPort", skip_serializing_if = "Option::is_none")]
    pub web_port: Option<Num>,
    #[serde(rename = "PacketSendRate", skip_serializing_if = "Option::is_none")]
    pub packet_send_rate: Option<Num>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub platform: Option<String>,
}

impl StatsIni {
    fn has_section(&self) -> bool {
        self.exists && self.section == Some(true)
    }
}

/// `Number(v)` : vide = absent, illisible = NaN.
fn js_number(v: Option<&String>) -> Option<Num> {
    let v = v?.trim();
    if v.is_empty() {
        return None;
    }
    Some(Num(v.parse::<f64>().unwrap_or(f64::NAN)))
}

fn finite(n: Option<Num>) -> Option<f64> {
    n.map(|x| x.0).filter(|x| x.is_finite())
}

pub fn read_stats_ini(file: &Path) -> StatsIni {
    let name = file.to_string_lossy().into_owned();
    let Ok(text) = read_latin1(file) else {
        return StatsIni { file: name, exists: false, ..Default::default() };
    };
    let ini = parse_ini(&text);
    match ini.get(SECTION) {
        None => StatsIni { file: name, exists: true, section: Some(false), ..Default::default() },
        Some(s) => StatsIni {
            file: name,
            exists: true,
            section: Some(true),
            port: js_number(s.get("Port")),
            web_port: js_number(s.get("WebPort")),
            packet_send_rate: js_number(s.get("PacketSendRate")),
            platform: None,
        },
    }
}

pub fn user_config_dir(documents_dir: &Path) -> PathBuf {
    documents_dir.join("My Games").join("Rocket League").join("TAGame").join("Config")
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Install {
    pub dir: String,
    pub platform: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Effective {
    #[serde(rename = "Port")]
    pub port: Num,
    #[serde(rename = "WebPort")]
    pub web_port: Num,
    #[serde(rename = "PacketSendRate")]
    pub packet_send_rate: Num,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct StatsConfig {
    pub installs: Vec<Install>,
    pub user: StatsIni,
    pub defaults: Vec<StatsIni>,
    pub effective: Effective,
    pub enabled: bool,
    pub known: bool,
}

/// État de la configuration Stats API : le fichier utilisateur (généré par le jeu) a priorité,
/// sinon DefaultStatsAPI.ini.
pub fn get_stats_config(documents_dir: &Path) -> StatsConfig {
    let installs = find_installs();
    stats_config_for(documents_dir, installs)
}

fn stats_config_for(documents_dir: &Path, installs: Vec<Install>) -> StatsConfig {
    let user = read_stats_ini(&user_config_dir(documents_dir).join("TAStatsAPI.ini"));
    let defaults: Vec<StatsIni> =
        installs.iter().map(|i| StatsIni { platform: Some(i.platform.clone()), ..read_stats_ini(&Path::new(&i.dir).join("TAGame").join("Config").join("DefaultStatsAPI.ini")) }).collect();
    let src = std::iter::once(&user).chain(defaults.iter()).find(|c| c.has_section());
    let pick = |f: fn(&StatsIni) -> Option<Num>, def: f64| Num(src.and_then(|s| finite(f(s))).unwrap_or(def));
    let effective = Effective { port: pick(|s| s.port, DEFAULT_PORT), web_port: pick(|s| s.web_port, DEFAULT_WEB_PORT), packet_send_rate: pick(|s| s.packet_send_rate, DEFAULT_RATE) };
    StatsConfig { enabled: src.is_some() && effective.packet_send_rate.0 > 0.0, known: src.is_some(), installs, user, defaults, effective }
}

fn stats_values(cur: &StatsIni, rate: f64, force: bool) -> Vec<(&'static str, String)> {
    let pos = |n: Option<Num>| finite(n).filter(|x| *x > 0.0);
    vec![
        ("Port", js_num_str(pos(cur.port).unwrap_or(DEFAULT_PORT))),
        ("WebPort", js_num_str(pos(cur.web_port).unwrap_or(DEFAULT_WEB_PORT))),
        ("PacketSendRate", js_num_str(if force { rate } else { pos(cur.packet_send_rate).unwrap_or(rate) })),
    ]
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WriteResult {
    pub file: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs_admin: Option<bool>,
}

fn write_stats_values(file: &Path, rate: f64, force: bool) -> WriteResult {
    let cur = read_stats_ini(file);
    let values = stats_values(&cur, rate, force);
    // fichier présent mais illisible (tenu par le jeu, droits) : le réécrire effacerait le reste de son contenu
    let text = match read_latin1(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        t => Ok(t.unwrap_or_default()),
    };
    match text.and_then(|t| write_latin1(file, &set_ini_values(&t, SECTION, &values))) {
        Ok(()) => WriteResult { file: cur.file, ok: true, error: None, needs_admin: None },
        Err(e) => {
            let denied = e.kind() == std::io::ErrorKind::PermissionDenied;
            WriteResult { file: cur.file, ok: false, error: Some(if denied { "EPERM".into() } else { e.to_string() }), needs_admin: Some(denied) }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnableResult {
    pub results: Vec<WriteResult>,
    pub config: StatsConfig,
}

/// Active la Stats API (PacketSendRate > 0) dans tous les fichiers trouvés. Le TAStatsAPI.ini de Documents
/// n'est créé que si aucun fichier du jeu n'a pu être modifié. `force` remplace aussi une fréquence déjà
/// réglée (mode caster : barres de boost fluides).
pub fn enable_stats_api(documents_dir: &Path, rate: f64, force: bool) -> EnableResult {
    let cfg = get_stats_config(documents_dir);
    let mut targets: Vec<PathBuf> = cfg.defaults.iter().filter(|d| d.exists).map(|d| PathBuf::from(&d.file)).collect();
    if cfg.user.exists {
        targets.push(PathBuf::from(&cfg.user.file));
    }
    let mut results: Vec<WriteResult> = targets.iter().map(|f| write_stats_values(f, rate, force)).collect();
    if !results.iter().any(|r| r.ok) {
        results.push(write_stats_values(Path::new(&cfg.user.file), rate, force));
    }
    EnableResult { results, config: get_stats_config(documents_dir) }
}

/// Écriture avec élévation (UAC) des fichiers du jeu protégés.
pub fn enable_stats_api_elevated(documents_dir: &Path, rate: f64, force: bool) -> StatsConfig {
    let cfg = get_stats_config(documents_dir);
    for d in cfg.defaults.iter().filter(|d| d.exists) {
        let file = Path::new(&d.file);
        let Ok(text) = read_latin1(file) else { continue };
        write_elevated(file, &set_ini_values(&text, SECTION, &stats_values(d, rate, force)));
    }
    get_stats_config(documents_dir)
}

#[cfg(windows)]
fn write_elevated(file: &Path, text: &str) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let tmp = std::env::temp_dir().join(format!("rl-ui-statsapi-{}.ini", crate::util::now_ms()));
    if write_latin1(&tmp, text).is_err() {
        return false;
    }
    let q = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "''"));
    let inner = format!("Copy-Item -LiteralPath {} -Destination {} -Force", q(&tmp), q(file));
    let utf16: Vec<u8> = inner.encode_utf16().flat_map(u16::to_le_bytes).collect();
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(utf16);
    let cmd = format!("Start-Process powershell -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile','-EncodedCommand','{encoded}'");
    let ok = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &cmd]).creation_flags(CREATE_NO_WINDOW).status().is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(&tmp);
    ok
}

#[cfg(not(windows))]
fn write_elevated(_: &Path, _: &str) -> bool {
    false
}

// ---------------------------------------------------------------- installations

fn normalize(p: &str) -> String {
    let s = p.trim().replace('/', "\\");
    let t = s.trim_end_matches('\\');
    if t.ends_with(':') { format!("{t}\\") } else { t.to_owned() }
}

#[cfg(windows)]
fn steam_path_from_registry() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;
    let mut buf = [0u16; 1024];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, w!("Software\\Valve\\Steam"), w!("SteamPath"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) };
    if r.is_err() {
        return None;
    }
    let n = (size as usize / 2).saturating_sub(1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..n]))
}

#[cfg(not(windows))]
fn steam_path_from_registry() -> Option<String> {
    None
}

fn steam_libraries() -> Vec<String> {
    let mut libs: Vec<String> = Vec::new();
    let roots: Vec<String> = steam_path_from_registry().into_iter().chain(["C:\\Program Files (x86)\\Steam".to_owned(), "C:\\Program Files\\Steam".to_owned()]).collect();
    let add = |p: String, libs: &mut Vec<String>| {
        if !libs.iter().any(|l| l.eq_ignore_ascii_case(&p)) {
            libs.push(p);
        }
    };
    for root in roots {
        let base = normalize(&root);
        add(base.clone(), &mut libs);
        if let Ok(vdf) = std::fs::read_to_string(Path::new(&base).join("steamapps").join("libraryfolders.vdf")) {
            for p in vdf_paths(&vdf) {
                add(normalize(&p.replace("\\\\", "\\")), &mut libs);
            }
        }
    }
    libs
}

/// Valeurs `"path" "…"` de libraryfolders.vdf.
fn vdf_paths(vdf: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = vdf;
    while let Some(i) = rest.find("\"path\"") {
        rest = &rest[i + 6..];
        let t = rest.trim_start();
        if let Some(body) = t.strip_prefix('"')
            && let Some(end) = body.find('"')
        {
            out.push(body[..end].to_owned());
        }
    }
    out
}

fn epic_installs() -> Vec<String> {
    let dir = Path::new("C:\\ProgramData\\Epic\\EpicGamesLauncher\\Data\\Manifests");
    let mut found = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else { return found };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "item") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let Ok(j) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        let name: String = j["DisplayName"].as_str().unwrap_or("").to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
        if (name.contains("rocketleague") || j["AppName"] == "Sugar")
            && let Some(loc) = j["InstallLocation"].as_str()
        {
            found.push(loc.to_owned());
        }
    }
    found
}

/// Dossiers d'installation trouvés.
pub fn find_installs() -> Vec<Install> {
    let mut res: Vec<Install> = Vec::new();
    let mut add = |dir: &str, platform: &str| {
        if dir.is_empty() {
            return;
        }
        let d = normalize(dir);
        if res.iter().any(|i| i.dir.eq_ignore_ascii_case(&d)) {
            return;
        }
        if Path::new(&d).join("TAGame").join("Config").exists() {
            res.push(Install { dir: d, platform: platform.into() });
        }
    };
    for lib in steam_libraries() {
        add(&format!("{lib}\\steamapps\\common\\rocketleague"), "Steam");
    }
    for d in epic_installs() {
        add(&d, "Epic");
    }
    add("C:\\Program Files\\Epic Games\\rocketleague", "Epic");
    res
}

// ---------------------------------------------------------------- jeu lancé, mode d'affichage

/// Rocket League est-il lancé ?
pub fn is_rocket_league_running() -> bool {
    is_process_running("RocketLeague.exe")
}

#[cfg(windows)]
pub fn is_process_running(exe: &str) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return false };
        let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(exe) {
                found = true;
                break;
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
        found
    }
}

#[cfg(not(windows))]
pub fn is_process_running(_: &str) -> bool {
    false
}

/// Mode d'affichage choisi dans le jeu (Réglages → Vidéo → Mode d'affichage).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum WindowMode {
    /// Plein écran exclusif : aucune fenêtre ne peut s'afficher par-dessus le jeu.
    Fullscreen,
    Borderless,
    Windowed,
    Unknown,
}

impl WindowMode {
    /// L'overlay en jeu peut-il s'afficher par-dessus ?
    pub fn allows_overlay(self) -> bool {
        !matches!(self, WindowMode::Fullscreen)
    }
}

pub fn window_mode_from_ini(text: &str) -> WindowMode {
    let ini = parse_ini(text);
    let Some(s) = ini.iter().find(|(k, _)| k.eq_ignore_ascii_case("SystemSettings")).map(|(_, v)| v) else {
        return WindowMode::Unknown;
    };
    let flag = |k: &str| s.iter().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.eq_ignore_ascii_case("true"));
    match (flag("Fullscreen"), flag("Borderless")) {
        (Some(true), _) => WindowMode::Fullscreen,
        (_, Some(true)) => WindowMode::Borderless,
        (Some(false), _) => WindowMode::Windowed,
        _ => WindowMode::Unknown,
    }
}

pub fn system_settings_file(documents_dir: &Path) -> PathBuf {
    user_config_dir(documents_dir).join("TASystemSettings.ini")
}

pub fn window_mode(documents_dir: &Path) -> WindowMode {
    match read_latin1(&system_settings_file(documents_dir)) {
        Ok(t) => window_mode_from_ini(&t),
        Err(_) => WindowMode::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::TmpDir;

    #[test]
    fn ini_lecture_et_modification_en_preservant_les_commentaires() {
        let src = ["[TAGame.MatchStatsExporter_TA]", "", "; Port tcp", "Port=49123", "", "; How many times per second", "PacketSendRate=0", "", "[IniVersion]", "0=1789671498.000000", ""].join("\r\n");
        let vals = [("Port", "49123".to_owned()), ("WebPort", "49124".to_owned()), ("PacketSendRate", "10".to_owned())];
        let out = set_ini_values(&src, SECTION, &vals);
        let ini = parse_ini(&out);
        assert_eq!(ini[SECTION]["PacketSendRate"], "10");
        assert_eq!(ini[SECTION]["WebPort"], "49124");
        assert_eq!(ini["IniVersion"]["0"], "1789671498.000000");
        assert!(out.contains("; Port tcp"));
        assert!(out.contains("\r\n"));
        // WebPort ajouté après la dernière ligne non vide de la section
        assert!(out.contains("PacketSendRate=10\r\nWebPort=49124\r\n\r\n[IniVersion]"));
        let created = parse_ini(&set_ini_values("", SECTION, &[("PacketSendRate", "10".to_owned())]));
        assert_eq!(created[SECTION]["PacketSendRate"], "10");
    }

    #[test]
    fn configuration_stats_api() {
        let docs = TmpDir::new();
        let game = TmpDir::new();
        let cfg_dir = game.0.join("TAGame").join("Config");
        std::fs::create_dir_all(&cfg_dir).unwrap();
        std::fs::write(cfg_dir.join("DefaultStatsAPI.ini"), "[TAGame.MatchStatsExporter_TA]\nPort=49200\nPacketSendRate=0\n").unwrap();
        let installs = vec![Install { dir: game.0.to_string_lossy().into_owned(), platform: "Steam".into() }];
        let c = stats_config_for(&docs.0, installs.clone());
        assert!(c.known && !c.enabled);
        assert_eq!(c.effective.port, Num(49200.0));
        assert_eq!(c.effective.web_port, Num(DEFAULT_WEB_PORT));
        assert!(!c.user.exists);
        let r = write_stats_values(&cfg_dir.join("DefaultStatsAPI.ini"), 10.0, false);
        assert!(r.ok);
        let c = stats_config_for(&docs.0, installs);
        assert!(c.enabled);
        assert_eq!(c.effective.packet_send_rate, Num(10.0));
        let j = serde_json::to_value(&c).unwrap();
        assert_eq!(j["effective"]["Port"], 49200);
        assert_eq!(j["defaults"][0]["platform"], "Steam");
        assert_eq!(j["user"]["exists"], false);
        assert!(j["user"].get("section").is_none());
    }

    #[test]
    fn fichier_illisible_jamais_reecrit() {
        // un dossier à la place du fichier : la lecture échoue, comme pour un fichier tenu par le jeu
        let d = TmpDir::new();
        let f = d.0.join("TAStatsAPI.ini");
        std::fs::create_dir_all(&f).unwrap();
        let r = write_stats_values(&f, 10.0, false);
        assert!(!r.ok && r.error.is_some());
        // fichier absent : créé
        assert!(write_stats_values(&d.0.join("neuf.ini"), 10.0, false).ok);
    }

    #[test]
    fn mode_d_affichage_du_jeu() {
        assert_eq!(window_mode_from_ini("[SystemSettings]\r\nFullscreen=False\r\nBorderless=True\r\n"), WindowMode::Borderless);
        assert_eq!(window_mode_from_ini("[SystemSettings]\nFullscreen=True\nBorderless=False\n"), WindowMode::Fullscreen);
        assert_eq!(window_mode_from_ini("[SystemSettings]\nFullscreen=False\nBorderless=False\n"), WindowMode::Windowed);
        assert_eq!(window_mode_from_ini("[Autre]\nFullscreen=True\n"), WindowMode::Unknown);
        assert!(!WindowMode::Fullscreen.allows_overlay() && WindowMode::Unknown.allows_overlay());
        assert_eq!(window_mode(Path::new("Z:\\nulle-part")), WindowMode::Unknown);
    }

    #[test]
    fn chemins_et_vdf() {
        assert_eq!(normalize("c:/program files (x86)/steam/"), "c:\\program files (x86)\\steam");
        assert_eq!(normalize("D:/"), "D:\\");
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t}\n\t\"1\" { \"path\" \"D:\\\\SteamLibrary\" }\n}";
        assert_eq!(vdf_paths(vdf), vec!["C:\\\\Program Files (x86)\\\\Steam", "D:\\\\SteamLibrary"]);
    }
}
