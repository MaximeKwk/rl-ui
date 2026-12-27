//! Diagnostic : bilan de santé de la détection, journal des parties en clair et rapport à copier
//! (copie de `core/diagnostic.js`). Tout est calculé ici, dans la langue choisie, pour que le tableau de bord
//! et le rapport disent la même chose.
//!
//! La v2 lisait directement l'objet `core` ; ici l'appelant remplit un [`DiagCore`] (un instantané en JSON des
//! mêmes champs) : le diagnostic ne dépend pas des types du suivi des parties.

use crate::i18n::{self, Lang};
use crate::jsval::{self, str_or_empty, to_js_string, truthy};
use crate::playlists;
use crate::tr;
use chrono::{Datelike, Local, TimeZone, Timelike};
use serde::Serialize;
use serde_json::{Map, Value, json};
use std::path::Path;

/// Ce que le diagnostic lit de l'application (les champs de la v2, en JSON).
pub struct DiagCore<'a> {
    pub version: &'a str,
    /// `store.settings`
    pub settings: &'a Value,
    /// `RocketLeague.exe` tourne.
    pub rl_running: bool,
    /// `stats.status` : `{ state, transport, transportMode, tcpPort, webPort, messages }`
    pub api: &'a Value,
    /// Log watcher : `{ exists, lastWriteAt, logPath, account: { id, name, platform }, playlist: { id }, lastSearch: { at, ok, why, playlist, playlists } }`
    pub log_watcher: &'a Value,
    /// `rlConfig` : `{ known, enabled, effective: { PacketSendRate, Port, WebPort }, installs: [{ platform }] }`, ou rien.
    pub rl_config: Option<&'a Value>,
    /// `mmr.known(account.id)` : `[{ playlist, name, mmr, at }]`
    pub mmr_known: &'a [Value],
    /// `mmr.tracks(playlist)` : le MMR de ce mode est-il suivi ?
    pub mmr_tracks: &'a dyn Fn(&Value) -> bool,
    /// `server.overlayClients()` : `{ nom de l'overlay: nombre de pages ouvertes }`
    pub overlay_clients: &'a Map<String, Value>,
    /// `journal.list` (du plus ancien au plus récent)
    pub journal: &'a [Value],
    /// `store.hasMatch(id)`
    pub has_match: &'a dyn Fn(&str) -> bool,
    /// Journal d'événements : `[{ at, level, tag, msg }]`
    pub logs: &'a [Value],
    pub data_dir: &'a Path,
    pub matches: usize,
    pub sessions: usize,
    /// Port du serveur des overlays (0 : arrêté).
    pub server_port: u16,
    /// Dernière écriture de data.json ratée : pourquoi.
    pub save_error: Option<&'a str>,
    /// data.json était illisible au démarrage.
    pub recovered: bool,
}

fn local(ms: i64) -> Option<chrono::DateTime<Local>> {
    Local.timestamp_millis_opt(ms).single()
}

/// Heure (`14:07` en français, `02:07 PM` en anglais).
fn time_hm(d: &chrono::DateTime<Local>) -> String {
    if i18n::lang() == Lang::Fr {
        format!("{:02}:{:02}", d.hour(), d.minute())
    } else {
        let (pm, h) = d.hour12();
        format!("{:02}:{:02} {}", h, d.minute(), if pm { "PM" } else { "AM" })
    }
}

/// `toLocaleTimeString` (`14:07:33` / `2:07:33 PM`).
fn time_hms(d: &chrono::DateTime<Local>) -> String {
    if i18n::lang() == Lang::Fr {
        format!("{:02}:{:02}:{:02}", d.hour(), d.minute(), d.second())
    } else {
        let (pm, h) = d.hour12();
        format!("{}:{:02}:{:02} {}", h, d.minute(), d.second(), if pm { "PM" } else { "AM" })
    }
}

/// `toLocaleString` (`07/12/2026 14:07:33` / `12/7/2026, 2:07:33 PM`).
fn date_time(d: &chrono::DateTime<Local>) -> String {
    if i18n::lang() == Lang::Fr { format!("{:02}/{:02}/{} {}", d.day(), d.month(), d.year(), time_hms(d)) } else { format!("{}/{}/{}, {}", d.month(), d.day(), d.year(), time_hms(d)) }
}

/// « 14:07 » aujourd'hui, « 08/10 14:07 » sinon (`''` sans date).
pub fn when(at: Option<&Value>, now: i64) -> String {
    let ms = jsval::to_number(at);
    if !truthy(at) || !ms.is_finite() {
        return String::new();
    }
    let Some(d) = local(ms as i64) else { return String::new() };
    let time = time_hm(&d);
    if local(now).is_some_and(|n| n.date_naive() == d.date_naive()) {
        return time;
    }
    let date = if i18n::lang() == Lang::Fr { format!("{:02}/{:02}", d.day(), d.month()) } else { format!("{:02}/{:02}", d.month(), d.day()) };
    format!("{date} {time}")
}

fn when_now(at: Option<&Value>) -> String {
    when(at, crate::util::now_ms())
}

/// `describePlaylist(e.playlistId, e.online).name` (`online` absent = en ligne, comme la v2).
fn mode_name(e: &Value) -> String {
    let id = e.get("playlistId").filter(|v| !v.is_null()).map(|v| jsval::to_number(Some(v))).filter(|n| !n.is_nan()).map(|n| n as i64);
    let online = e.get("online").is_none_or(|o| truthy(Some(o)));
    playlists::describe(id, online).name
}

/// Score vu de mon côté quand mon équipe est connue, sinon bleu - orange.
fn score_of(e: &Value, team: Option<&Value>) -> String {
    let Some(s) = e.get("score").and_then(Value::as_array) else { return String::new() };
    let at = |i: usize| to_js_string(s.get(i));
    match team.and_then(Value::as_f64) {
        Some(t) if t == 0.0 || t == 1.0 => {
            let t = t as usize;
            format!("{}-{}", at(t), at(1 - t))
        }
        _ => format!("{}-{}", at(0), at(1)),
    }
}

/// Un point de contrôle. `level` : `ok` | `warn` | `bad` | `idle` (rien à signaler, en attente).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Check {
    pub id: String,
    pub level: String,
    pub title: String,
    pub detail: String,
    pub fix: Option<String>,
}

/// Bilan de santé de la détection.
pub fn checks(core: &DiagCore) -> Vec<Check> {
    let s = core.settings;
    let api = core.api;
    let lw = core.log_watcher;
    let cfg = core.rl_config;
    let mut out = Vec::new();
    let mut add = |id: &str, level: &str, detail: String, fix: Option<&str>| {
        out.push(Check { id: id.into(), level: level.into(), title: tr!(&format!("s.dg.t.{id}")), detail, fix: fix.map(str::to_owned) });
    };
    let api_state = api.get("state").and_then(Value::as_str).unwrap_or("");
    let live = core.rl_running || api_state == "live";
    add("game", if live { "ok" } else { "idle" }, tr!(if live { "s.dg.gameOn" } else { "s.dg.gameOff" }), None);

    let cfg_known = cfg.is_some_and(|c| truthy(c.get("known")));
    if api_state == "live" {
        let k = if jsval::is_str(api.get("transport"), "ws") { "WebSocket" } else { "TCP" };
        add("api", "ok", tr!("s.dg.apiLive", k = k), None);
    } else if api_state == "waiting" {
        add("api", "ok", tr!("s.dg.apiWaiting"), None);
    } else if api_state == "off" {
        add("api", "idle", tr!("s.dg.apiStopped"), None);
    } else if cfg_known && !cfg.is_some_and(|c| truthy(c.get("enabled"))) {
        add("api", "bad", tr!(if core.rl_running { "s.dg.apiOffRunning" } else { "s.dg.apiOff" }), Some("enable-api"));
    } else if core.rl_running {
        add("api", "warn", tr!("s.dg.apiUnreachable", p = to_js_string(api.get("tcpPort"))), Some("enable-api"));
    } else if cfg.is_some() && !cfg_known {
        add("api", "warn", tr!("s.dg.apiNoCfg"), Some("enable-api"));
    } else {
        add("api", "idle", tr!("s.dg.apiIdle"), None);
    }

    let exists = truthy(lw.get("exists"));
    if exists {
        add("log", "ok", tr!("s.dg.logOk", t = when_now(lw.get("lastWriteAt"))), None);
    } else {
        add("log", "bad", tr!("s.dg.logMissing"), None);
    }

    let names: Vec<String> = s.pointer("/identity/names").and_then(Value::as_array).map(|a| a.iter().filter(|n| truthy(Some(n))).map(|n| to_js_string(Some(n))).collect()).unwrap_or_default();
    let account = lw.get("account").filter(|a| truthy(Some(a)));
    if let Some(a) = account {
        add("account", "ok", tr!("s.dg.accountOk", n = to_js_string(a.get("name")), p = to_js_string(a.get("platform"))), None);
    } else if !names.is_empty() {
        add("account", "warn", tr!("s.dg.accountNames", n = names.join(", ")), None);
    } else {
        add("account", if exists && !core.rl_running { "idle" } else { "warn" }, tr!(if exists { "s.dg.accountWait" } else { "s.dg.accountNone" }), if exists { None } else { Some("identity") });
    }

    let labels = playlists::category_labels();
    let cats = ["ranked", "casual", "extra", "tournament", "private", "offline"];
    let off_cat = |c: &str| s.pointer(&format!("/counting/{c}")) == Some(&Value::Bool(false));
    let label = |c: &&str| str_or_empty(labels.get(*c));
    let on: Vec<String> = cats.iter().filter(|c| !off_cat(c)).map(label).collect();
    let off: Vec<String> = cats.iter().filter(|c| off_cat(c)).map(label).collect();
    if truthy(s.get("paused")) {
        add("counting", "warn", tr!("s.dg.paused"), Some("resume"));
    } else {
        let a = s.get("abandonAsLoss").and_then(Value::as_str).filter(|a| ["always", "ranked", "never"].contains(a)).unwrap_or("ranked");
        let left = tr!(&format!("s.dg.left.{a}"));
        let on_txt = if on.is_empty() { "—".to_owned() } else { on.join(", ") };
        let ignored = if off.is_empty() { String::new() } else { format!(" {}", tr!("s.dg.ignored", off = off.join(", "))) };
        add("counting", if on.is_empty() { "warn" } else { "ok" }, format!("{}{ignored} {left}", tr!("s.dg.counted", on = on_txt)), Some("counting"));
    }

    if !truthy(s.pointer("/mmr/enabled")) {
        add("mmr", "idle", tr!("s.dg.mmrOff"), None);
    } else {
        // la dernière vraie valeur lue, de préférence dans un mode dont le MMR est suivi
        let known = core.mmr_known.iter().find(|k| (core.mmr_tracks)(k.get("playlist").unwrap_or(&Value::Null))).or(core.mmr_known.first());
        let search = lw.get("lastSearch").filter(|s| truthy(Some(s)));
        let newer = |s: &Value| known.is_none_or(|k| jsval::to_number(s.get("at")) > jsval::to_number(k.get("at")));
        match search {
            Some(sr) if !truthy(sr.get("ok")) && newer(sr) => {
                let why = sr.get("why").and_then(Value::as_str).filter(|w| *w == "multi" || *w == "no-account").unwrap_or("other");
                add("mmr", "warn", tr!(&format!("s.dg.mmrSkip.{why}"), t = when_now(sr.get("at"))), None);
            }
            _ => match known {
                Some(k) => add("mmr", "ok", tr!("s.dg.mmrOk", pl = to_js_string(k.get("name")), v = to_js_string(k.get("mmr")), t = when_now(k.get("at"))), None),
                None => add("mmr", "idle", tr!("s.dg.mmrNone"), None),
            },
        }
    }

    // port occupé : les overlays sont servis ailleurs, et les adresses déjà posées dans OBS ne marchent plus
    let wanted = s.get("port").and_then(Value::as_f64).filter(|p| (1.0..=65535.0).contains(p)).unwrap_or(5757.0) as u16;
    match core.server_port {
        0 => add("server", "bad", tr!("s.dg.serverOff"), None),
        p if p != wanted => add("server", "warn", tr!("s.dg.serverMoved", p = wanted, q = p), None),
        p => add("server", "ok", tr!("s.dg.serverOk", p = p), None),
    }

    let n: f64 = core.overlay_clients.values().map(|v| jsval::to_number(Some(v))).sum();
    if n != 0.0 && !n.is_nan() {
        let l = core.overlay_clients.keys().cloned().collect::<Vec<_>>().join(", ");
        add("overlays", "ok", i18n::tn("s.dg.overlays", n, &[("l", l)]), None);
    } else {
        add("overlays", "idle", tr!("s.dg.overlaysNone"), Some("overlays"));
    }

    match core.save_error {
        Some(e) => add("storage", "bad", tr!("s.dg.storageFail", e = e), None),
        None if core.recovered => add("storage", "warn", tr!("s.dg.storageRecovered"), None),
        None => add("storage", "ok", tr!("s.dg.storageOk"), None),
    }

    match core.journal.last() {
        None => add("last", "idle", tr!("s.dg.lastNone"), None),
        Some(last) => {
            let v = entry_view(core, last, false);
            let good = jsval::is_str(last.get("outcome"), "counted") || truthy(last.get("fixed"));
            let r = format!("{}. {}", str_or_empty(v.get("label")), str_or_empty(v.get("why")));
            add("last", if good { "ok" } else { "warn" }, tr!("s.dg.last", t = when_now(last.get("at")), m = str_or_empty(v.get("mode")), r = r), None);
        }
    }
    out
}

/// Niveau global : le pire des points de contrôle (hors « en attente »).
pub fn worst(list: &[Check]) -> &'static str {
    if list.iter().any(|c| c.level == "bad") {
        "bad"
    } else if list.iter().any(|c| c.level == "warn") {
        "warn"
    } else {
        "ok"
    }
}

fn why_text(core: &DiagCore, e: &Value) -> String {
    let acct = core.log_watcher.get("account").filter(|a| truthy(Some(a)));
    let acct_name = || acct.map_or_else(|| "?".to_owned(), |a| to_js_string(a.get("name")));
    if jsval::is_str(e.get("outcome"), "counted") {
        let how = e.get("how").and_then(Value::as_str).unwrap_or("");
        if truthy(e.get("corrected")) {
            return tr!("s.dg.why.corrected");
        }
        if truthy(e.get("abandon")) {
            let k = match how {
                "lost" => "lost",
                "replaced" => "replaced",
                _ => "left",
            };
            return tr!(&format!("s.dg.why.left.{k}"));
        }
        if how.ends_with("-inferred") {
            return tr!("s.dg.why.inferred");
        }
        return tr!("s.dg.why.counted");
    }
    match e.get("code").and_then(Value::as_str).unwrap_or("") {
        "paused" => tr!("s.dg.why.paused"),
        "mode-off" => {
            let cat = str_or_empty(e.get("category"));
            let c = playlists::category_labels().get(&cat).filter(|v| truthy(Some(v))).map(|v| to_js_string(Some(v))).unwrap_or_else(|| mode_name(e));
            tr!("s.dg.why.modeOff", c = c)
        }
        "no-winner" => tr!("s.dg.why.noWinner"),
        "identity" => tr!("s.dg.why.identity"),
        "spectator" => tr!("s.dg.why.spectator", n = acct_name()),
        "not-started" => tr!("s.dg.why.notStarted"),
        "left" => tr!("s.dg.why.leftOff"),
        _ => to_js_string(e.get("code")),
    }
}

/// Entrée du journal telle qu'affichée (sans la photo de la partie ni les identifiants des joueurs).
pub fn entry_view(core: &DiagCore, e: &Value, trace: bool) -> Value {
    let fixed = e.get("fixed").filter(|f| truthy(Some(f)));
    let counted = jsval::is_str(e.get("outcome"), "counted");
    let skipped = jsval::is_str(e.get("outcome"), "skipped");
    let result = if counted { e.get("result").cloned() } else { fixed.map(|f| f.get("result").cloned().unwrap_or(Value::Null)) }.filter(|r| !r.is_null());
    let id = to_js_string(e.get("id"));
    let recorded = (core.has_match)(&id);
    let removed = truthy(e.get("removedAt")) || ((counted || fixed.is_some()) && !recorded);
    let word = |r: &Value| tr!(if jsval::is_str(Some(r), "W") { "s.win" } else { "s.loss" });
    let label = if removed {
        tr!("s.dg.removed")
    } else if let Some(r) = result.as_ref().filter(|r| truthy(Some(r))) {
        format!("{}{}{}", word(r), if truthy(e.get("overtime")) { tr!("s.inOt") } else { String::new() }, if truthy(e.get("abandon")) { tr!("s.ab") } else { String::new() })
    } else {
        tr!("s.dg.notCounted")
    };
    let acct = core.log_watcher.get("account").filter(|a| truthy(Some(a)));
    let fixed_team = fixed.and_then(|f| f.get("team")).filter(|t| !t.is_null());
    let my = e.get("myTeam");
    let draft = e.get("draft").filter(|d| truthy(Some(d)));
    let open = skipped && fixed.is_none() && draft.is_some();
    let why = why_text(core, e);
    let players: Vec<Value> = if open {
        draft
            .and_then(|d| d.get("players"))
            .and_then(Value::as_array)
            .map(|ps| ps.iter().enumerate().map(|(i, p)| json!({ "i": i, "name": p.get("name"), "team": p.get("team") })).collect())
            .unwrap_or_default()
    } else {
        vec![]
    };
    let mut v = json!({
        "id": e.get("id"),
        "at": e.get("at"),
        "when": when_now(e.get("at")),
        "outcome": e.get("outcome"),
        "code": e.get("code"),
        "mode": mode_name(e),
        "score": score_of(e, fixed_team.or(my)),
        "mySide": jsval::is_num(my, 0.0) || jsval::is_num(my, 1.0) || fixed_team.is_some(),
        "overtime": truthy(e.get("overtime")),
        "result": result,
        "label": label,
        "why": if fixed.is_some() { tr!("s.dg.why.fixed", w = why) } else { why },
        "warn": if counted && truthy(e.get("accountAbsent")) && !removed { tr!("s.dg.why.camera", n = acct.map_or_else(|| "?".to_owned(), |a| to_js_string(a.get("name")))) } else { String::new() },
        "removed": removed,
        "recorded": recorded,
        "needs": if open { jsval::or_val(e.get("needs"), json!([])) } else { json!([]) },
        "canFix": open && !recorded,
        // si la partie a été quittée, la seule issue possible est une défaite
        "leftDraft": draft.is_some_and(|d| truthy(d.get("abandon"))),
        "players": players,
    });
    if trace {
        let t: Vec<Value> = e.get("trace").and_then(Value::as_array).map(|a| a.iter().map(|x| json!({ "t": x.get(0), "text": x.get(1) })).collect()).unwrap_or_default();
        v["trace"] = Value::Array(t);
    }
    v
}

/// Le journal des parties, de la plus récente à la plus ancienne.
pub fn journal_view(core: &DiagCore, trace: bool) -> Vec<Value> {
    core.journal.iter().rev().map(|e| entry_view(core, e, trace)).collect()
}

/// Avis pour l'accueil : la dernière partie vue n'a pas été comptée (et peut l'être).
pub fn notice(core: &DiagCore) -> Option<Value> {
    let e = core.journal.last()?;
    if !jsval::is_str(e.get("outcome"), "skipped") || truthy(e.get("fixed")) || truthy(e.get("dismissed")) || jsval::is_str(e.get("code"), "not-started") {
        return None;
    }
    let v = entry_view(core, e, false);
    let mut out = Map::new();
    for k in ["id", "when", "mode", "score", "mySide", "why", "canFix", "needs", "leftDraft"] {
        out.insert(k.into(), v[k].clone());
    }
    Some(Value::Object(out))
}

/// Version de Windows (`10.0.26200`), lue dans le registre.
fn os_release() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW};
        use windows::core::{HSTRING, PCWSTR};
        let key = HSTRING::from("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let dword = |name: &str| -> Option<u32> {
            let mut v = 0u32;
            let mut len = 4u32;
            let n = HSTRING::from(name);
            unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut v as *mut u32 as *mut _), Some(&mut len)).ok().ok()? };
            Some(v)
        };
        let build = {
            let mut buf = [0u16; 32];
            let mut len = (buf.len() * 2) as u32;
            let n = HSTRING::from("CurrentBuildNumber");
            let ok = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr()), PCWSTR(n.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut len)).is_ok() };
            if ok { String::from_utf16_lossy(&buf[..(len as usize / 2).saturating_sub(1)]) } else { String::new() }
        };
        if let (Some(a), Some(b)) = (dword("CurrentMajorVersionNumber"), dword("CurrentMinorVersionNumber")) {
            return format!("{a}.{b}.{build}");
        }
        String::new()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

fn platform() -> &'static str {
    match std::env::consts::OS {
        "windows" => "win32",
        "macos" => "darwin",
        o => o,
    }
}

fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "ia32",
        a => a,
    }
}

/// Remplace le dossier personnel (qui contient le nom Windows) par `~`, sans tenir compte de la casse.
fn hide_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches(['\\', '/']);
    if home.is_empty() {
        return text.to_owned();
    }
    // (casse ASCII seulement : les positions restent les mêmes dans les deux textes)
    let (low, h) = (text.to_ascii_lowercase(), home.to_ascii_lowercase());
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (i, _) in low.match_indices(&h) {
        // `C:\Users\max` n'est pas le début de `C:\Users\maxime`
        if !text[i + h.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_' || c == '-' || c == '.') {
            out.push_str(&text[from..i]);
            out.push('~');
            from = i + h.len();
        }
    }
    out.push_str(&text[from..]);
    out
}

/// Texte à envoyer pour demander de l'aide : ni clé d'accès, ni jeton, ni identifiant de compte, ni nom d'autres joueurs.
pub fn report(core: &DiagCore) -> String {
    let s = core.settings;
    let lw = core.log_watcher;
    let api = core.api;
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    let tidy = |p: &str| hide_home(p, &home);
    let mark = |l: &str| match l {
        "ok" => "OK ",
        "warn" => "!  ",
        "bad" => "X  ",
        "idle" => "-  ",
        _ => "",
    };
    let b = |v: Option<&Value>| truthy(v).to_string();
    let js = to_js_string;
    let mut l: Vec<String> = Vec::new();
    let now = local(crate::util::now_ms()).map(|d| date_time(&d)).unwrap_or_default();
    l.push(format!("RL-UI {} — {} — {now}", core.version, tr!("s.dg.reportTitle")));
    l.push(format!("{} {} · {} · Rust · {}", platform(), os_release(), arch(), i18n::lang().code()));
    l.push(String::new());
    l.push(format!("== {} ==", tr!("s.dg.reportChecks")));
    for c in checks(core) {
        l.push(format!("{}{} : {}", mark(&c.level), c.title, tidy(&c.detail)));
    }
    l.push(String::new());
    l.push(format!("== {} ==", tr!("s.dg.reportSettings")));
    l.push(format!("paused={} · abandonAsLoss={} · autoResetHours={}", b(s.get("paused")), js(s.get("abandonAsLoss")), js(s.pointer("/session/autoResetHours"))));
    let counting =
        s.get("counting").and_then(Value::as_object).map(|m| m.iter().map(|(k, v)| format!("{k}={}", if truthy(Some(v)) { 1 } else { 0 })).collect::<Vec<_>>().join(" ")).unwrap_or_default();
    l.push(format!("counting: {counting}"));
    let len = |p: &str| s.pointer(p).and_then(Value::as_array).map_or(0, Vec::len);
    l.push(format!("identity: names={} knownIds={} camera={}", len("/identity/names"), len("/identity/knownIds"), b(s.pointer("/identity/useCameraTarget"))));
    l.push(format!("mmr: enabled={} casual={} default={}", b(s.pointer("/mmr/enabled")), b(s.pointer("/mmr/includeCasual")), js(s.pointer("/mmr/defaultDelta"))));
    let transport = if truthy(api.get("transport")) { js(api.get("transport")) } else { "-".into() };
    l.push(format!(
        "stats api: state={} transport={transport} ({}) tcp={} ws={} messages={}",
        js(api.get("state")),
        js(api.get("transportMode")),
        js(api.get("tcpPort")),
        js(api.get("webPort")),
        js(api.get("messages"))
    ));
    if let Some(cfg) = core.rl_config {
        let e = cfg.get("effective").cloned().unwrap_or_else(|| json!({}));
        let installs = cfg.get("installs").and_then(Value::as_array).map(|a| a.iter().map(|i| str_or_empty(i.get("platform"))).collect::<Vec<_>>().join(",")).unwrap_or_default();
        l.push(format!(
            "game config: known={} enabled={} PacketSendRate={} Port={} WebPort={} installs={}",
            b(cfg.get("known")),
            b(cfg.get("enabled")),
            js(e.get("PacketSendRate")),
            js(e.get("Port")),
            js(e.get("WebPort")),
            if installs.is_empty() { "-".into() } else { installs }
        ));
    }
    let account = lw.get("account").filter(|a| truthy(Some(a)));
    let acct = account.map_or_else(|| "-".to_owned(), |a| format!("{} ({})", js(a.get("name")), js(a.get("platform"))));
    let mode = lw.get("playlist").filter(|p| truthy(Some(p))).map_or_else(|| "-".to_owned(), |p| js(p.get("id")));
    l.push(format!("game log: found={} path={} account={acct} mode={mode}", b(lw.get("exists")), tidy(&str_or_empty(lw.get("logPath")))));
    if let Some(ls) = lw.get("lastSearch").filter(|x| truthy(Some(x))) {
        let why = if truthy(ls.get("why")) { format!(" why={}", js(ls.get("why"))) } else { String::new() };
        let modes = match ls.get("playlist").filter(|p| !p.is_null()) {
            Some(p) => js(Some(p)),
            None => ls.get("playlists").and_then(Value::as_array).map(|a| a.iter().map(|x| js(Some(x))).collect::<Vec<_>>().join(",")).unwrap_or_default(),
        };
        l.push(format!("last search: {} ok={}{why} modes={modes}", when_now(ls.get("at")), b(ls.get("ok"))));
    }
    l.push(format!("data: {} · matches={} · sessions={}", tidy(&core.data_dir.to_string_lossy()), core.matches, core.sessions));
    l.push(String::new());
    l.push(format!("== {} ==", tr!("s.dg.reportJournal")));
    if core.journal.is_empty() {
        l.push(tr!("s.dg.lastNone"));
    }
    for (i, e) in core.journal.iter().rev().enumerate() {
        let v = entry_view(core, e, false);
        let warn = if truthy(v.get("warn")) { format!(" ({})", js(v.get("warn"))) } else { String::new() };
        let how = if truthy(e.get("how")) { format!("/{}", js(e.get("how"))) } else { String::new() };
        let via = if truthy(e.get("via")) { format!(" via {}", js(e.get("via"))) } else { String::new() };
        l.push(format!(
            "{}  {}  {}  {} — {}{warn} [{}/{}{how}{via}]",
            js(v.get("when")),
            js(v.get("mode")),
            js(v.get("score")),
            js(v.get("label")),
            js(v.get("why")),
            js(e.get("outcome")),
            js(e.get("code"))
        ));
        // la trace technique des 5 dernières parties
        if i < 5 {
            for t in e.get("trace").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
                l.push(format!("      {:>6}s  {}", js(t.get(0)), js(t.get(1))));
            }
        }
    }
    l.push(String::new());
    l.push(format!("== {} ==", tr!("s.dg.reportLog")));
    let logs: Vec<&Value> = core.logs.iter().filter(|x| !jsval::is_str(x.get("tag"), "chat")).collect();
    for x in &logs[logs.len().saturating_sub(60)..] {
        let at = local(jsval::to_number(x.get("at")) as i64).map(|d| time_hms(&d)).unwrap_or_default();
        let level = if jsval::is_str(x.get("level"), "info") { String::new() } else { format!("({}) ", js(x.get("level"))) };
        l.push(format!("[{at}] {level}{}", tidy(&js(x.get("msg")))));
    }
    l.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::set_thread_lang;

    struct Fixture {
        settings: Value,
        api: Value,
        lw: Value,
        cfg: Value,
        known: Vec<Value>,
        ov: Map<String, Value>,
        journal: Vec<Value>,
        logs: Vec<Value>,
    }

    fn fixture() -> Fixture {
        let mut s = crate::settings::default_settings();
        s["identity"]["names"] = json!(["Zoxam", ""]);
        Fixture {
            settings: s,
            api: json!({ "state": "live", "transport": "ws", "transportMode": "auto", "tcpPort": 49123, "webPort": 49124, "messages": 12 }),
            lw: json!({ "exists": true, "lastWriteAt": crate::util::now_ms(), "logPath": "C:\\Jeux\\Launch.log", "account": { "id": "steam|1", "name": "Zoxam", "platform": "Steam" }, "playlist": { "id": 11 } }),
            cfg: json!({ "known": true, "enabled": true, "effective": { "PacketSendRate": 30, "Port": 49123, "WebPort": 49124 }, "installs": [{ "platform": "epic" }] }),
            known: vec![json!({ "playlist": 11, "name": "2v2 Ranked", "mmr": 1104, "at": crate::util::now_ms() })],
            ov: serde_json::from_value(json!({ "counter": 1, "alerts": 2 })).unwrap(),
            journal: vec![
                json!({ "id": "m1", "at": 1_788_285_600_000i64, "outcome": "counted", "code": "ok", "how": "winner", "result": "W", "overtime": true, "playlistId": 11, "online": true, "score": [3, 2], "myTeam": 1, "trace": [[0, "début"], [312.5, "fin"]] }),
                json!({ "id": "m2", "at": crate::util::now_ms(), "outcome": "skipped", "code": "identity", "playlistId": 10, "score": [1, 0], "draft": { "abandon": false, "players": [{ "name": "A", "team": 0 }, { "name": "B", "team": 1 }] }, "needs": ["player"] }),
            ],
            logs: vec![json!({ "at": crate::util::now_ms(), "level": "info", "tag": "match", "msg": "Partie vue" }), json!({ "at": 0, "level": "warn", "tag": "chat", "msg": "secret du chat" })],
        }
    }

    fn core<'a>(f: &'a Fixture, has: &'a dyn Fn(&str) -> bool, tracks: &'a dyn Fn(&Value) -> bool) -> DiagCore<'a> {
        DiagCore {
            version: "3.0.0",
            settings: &f.settings,
            rl_running: true,
            api: &f.api,
            log_watcher: &f.lw,
            rl_config: Some(&f.cfg),
            mmr_known: &f.known,
            mmr_tracks: tracks,
            overlay_clients: &f.ov,
            journal: &f.journal,
            has_match: has,
            logs: &f.logs,
            data_dir: Path::new("C:\\Données\\RL-UI"),
            matches: 1,
            sessions: 1,
            server_port: 5757,
            save_error: None,
            recovered: false,
        }
    }

    #[test]
    fn bilan_journal_avis_et_rapport() {
        set_thread_lang(Some(Lang::En));
        let f = fixture();
        let has = |id: &str| id == "m1";
        let tracks = |_: &Value| true;
        let c = core(&f, &has, &tracks);
        let list = checks(&c);
        let ids: Vec<&str> = list.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["game", "api", "log", "account", "counting", "mmr", "server", "overlays", "storage", "last"]);
        let lv = |id: &str| list.iter().find(|c| c.id == id).unwrap().clone();
        assert_eq!(lv("api").detail, "The game is sending its data (WebSocket).");
        assert_eq!(lv("account").detail, "Recognized: Zoxam (Steam).");
        assert_eq!(lv("overlays").detail, "3 overlays open in OBS (counter, alerts).");
        assert!(lv("mmr").detail.starts_with("Last real value: 2v2 Ranked 1104"));
        assert_eq!(lv("last").level, "warn");
        assert_eq!(worst(&list), "warn");
        // journal : le plus récent d'abord ; la partie comptée a son score vu de mon côté
        let j = journal_view(&c, true);
        assert_eq!(j[1]["score"], "2-3");
        assert_eq!(j[1]["label"], "Win in overtime");
        assert_eq!(j[1]["trace"][1], json!({ "t": 312.5, "text": "fin" }));
        assert_eq!(j[0]["label"], "Not counted");
        assert_eq!(j[0]["canFix"], true);
        assert_eq!(j[0]["players"], json!([{ "i": 0, "name": "A", "team": 0 }, { "i": 1, "name": "B", "team": 1 }]));
        let n = notice(&c).unwrap();
        assert_eq!(n["id"], "m2");
        assert_eq!(n["why"], "RL-UI could not tell which player you were.");
        // rapport : rien du chat, le dossier personnel raccourci
        let r = report(&c);
        assert!(r.starts_with("RL-UI 3.0.0 — diagnostic report — "));
        assert!(r.contains("OK Rocket League : The game is running."));
        assert!(r.contains("stats api: state=live transport=ws (auto) tcp=49123 ws=49124 messages=12"));
        assert!(r.contains("game config: known=true enabled=true PacketSendRate=30 Port=49123 WebPort=49124 installs=epic"));
        assert!(r.contains("     312.5s  fin"));
        assert!(r.contains("Win in overtime — Result announced by the game. [counted/ok/winner]"), "{r}");
        assert!(r.contains("Not counted — RL-UI could not tell which player you were. [skipped/identity]"));
        assert!(r.contains("counting: ranked=1 casual=1 extra=1 tournament=1 private=0 offline=0"), "{r}");
        assert!(!r.contains("secret du chat"));
        // une partie comptée puis retirée de l'historique
        let gone = |_: &str| false;
        let c2 = core(&f, &gone, &tracks);
        assert_eq!(journal_view(&c2, false)[1]["label"], "Removed by you");
    }

    #[test]
    fn serveur_et_enregistrement() {
        set_thread_lang(Some(Lang::En));
        let f = fixture();
        let (has, tracks) = (|_: &str| true, |_: &Value| true);
        let level = |c: &DiagCore, id: &str| checks(c).into_iter().find(|c| c.id == id).unwrap();
        let mut c = core(&f, &has, &tracks);
        assert_eq!(level(&c, "server").level, "ok");
        assert_eq!(level(&c, "storage").level, "ok");
        c.server_port = 5758;
        let s = level(&c, "server");
        assert_eq!(s.level, "warn");
        assert!(s.detail.contains("5757") && s.detail.contains("5758"), "{}", s.detail);
        c.server_port = 0;
        assert_eq!(level(&c, "server").level, "bad");
        c.recovered = true;
        assert_eq!(level(&c, "storage").level, "warn");
        c.save_error = Some("disk full");
        let s = level(&c, "storage");
        assert!(s.level == "bad" && s.detail.contains("disk full"), "{}", s.detail);
    }

    #[test]
    fn dossier_personnel_masque() {
        let h = "C:\\Users\\Zoé";
        assert_eq!(hide_home("Écrit : c:\\users\\Zoé\\Docs, C:\\Users\\Zoé", h), "Écrit : ~\\Docs, ~");
        assert_eq!(hide_home("C:\\Users\\Zoélie\\x", h), "C:\\Users\\Zoélie\\x");
        assert_eq!(hide_home("rien", ""), "rien");
    }

    #[test]
    fn heures_et_dates_locales() {
        let now = crate::util::now_ms();
        set_thread_lang(Some(Lang::Fr));
        let t = when(Some(&json!(now)), now);
        assert!(t.len() == 5 && t.as_bytes()[2] == b':', "{t}");
        let older = when(Some(&json!(now - 3 * 86_400_000)), now);
        assert!(older.len() == 11 && older.as_bytes()[2] == b'/', "{older}");
        set_thread_lang(Some(Lang::En));
        assert!(when(Some(&json!(now)), now).ends_with('M'));
        assert_eq!(when(Some(&json!(0)), now), "");
        assert_eq!(when(None, now), "");
        assert!(!os_release().is_empty() || !cfg!(windows));
    }
}
