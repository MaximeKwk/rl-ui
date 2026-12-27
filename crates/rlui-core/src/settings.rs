//! Réglages : valeurs par défaut, fusion des patchs, mise à jour des anciennes valeurs.
//!
//! Les réglages restent un objet JSON (même forme que la v2, lue et écrite telle quelle dans data.json) :
//! les pages web les reçoivent et les modifient par patchs, et un réglage inconnu d'une autre version
//! n'est jamais perdu.

use crate::util::random_api_key;
use serde_json::{Map, Value, json};

pub const ALERT_TYPES: [&str; 6] = ["win", "loss", "overtime", "ot_win", "ot_loss", "streak"];

/// Thème des overlays par défaut.
pub const DEFAULT_THEME: &str = "signature";
/// Thèmes intégrés des versions 1.x, retirés avec la V2 : un réglage qui les désigne revient au thème par défaut.
pub const RETIRED_THEMES: [&str; 3] = ["classique", "neon", "or-noir"];

/// Réglages contenant des secrets (chiffrés sur le disque) : [section, champ].
pub const SECRET_SETTINGS: [(&str, &str); 2] = [("obs", "password"), ("obs", "slToken")];

pub fn default_settings() -> Value {
    let obs_action = || json!({ "type": "none", "scene": "", "source": "", "duration": 8, "returnBack": true });
    let actions: Map<String, Value> = ALERT_TYPES.iter().map(|t| (t.to_string(), obs_action())).collect();
    json!({
        "language": "en",
        "port": 5757,
        "lanAccess": false,
        "apiKey": random_api_key(),
        "paused": false,
        // 0 = lu dans l'ini du jeu
        "stats": { "transport": "auto", "host": "127.0.0.1", "tcpPort": 0, "webPort": 0 },
        "identity": { "names": [], "knownIds": [], "useCameraTarget": true },
        "counting": { "ranked": true, "casual": true, "extra": true, "tournament": true, "private": false, "offline": false, "unknown": true },
        // always | ranked | never
        "abandonAsLoss": "ranked",
        "session": { "autoResetHours": 6 },
        "mmr": { "enabled": true, "includeCasual": false, "defaultDelta": 10, "showInAlerts": true },
        "overlay": {
            "theme": "arena",
            "themePack": DEFAULT_THEME,
            "themeColors": true,
            // horizontal | vertical | boost (collé à la jauge de boost du jeu)
            "layout": "horizontal",
            "boostScale": 1,
            "boostX": 0,
            "boostY": 0,
            "boostTeamColor": true,
            "boostGuide": false,
            "labelWin": "",
            "labelLoss": "",
            "showWinrate": true,
            "showStreak": true,
            "showOt": true,
            "showPlaylist": false,
            "showOtBadge": true,
            "showMmr": true,
            // session (+45) | value (1175) | both
            "mmrMode": "session",
            "winColor": "#c6f24e",
            "lossColor": "#ff6f7d",
            "otColor": "#ffb454",
            "scale": 1
        },
        "alerts": {
            "enabled": { "win": true, "loss": true, "overtime": true, "ot_win": true, "ot_loss": true, "streak": true },
            // vide = texte par défaut dans la langue choisie
            "texts": { "win": "", "loss": "", "overtime": "", "ot_win": "", "ot_loss": "", "streak": "" },
            "duration": { "win": 5, "loss": 4, "overtime": 4, "ot_win": 7, "ot_loss": 4.5, "streak": 4 },
            "streakMilestones": [3, 5, 10, 15, 20],
            "alertOnAbandon": false,
            "sound": true,
            "volume": 0.7,
            "customSounds": {},
            // center | top | bottom
            "position": "center",
            "scale": 1
        },
        "text": { "enabled": true, "dir": "", "template": "" },
        "obs": {
            "enabled": false,
            "software": "obs",
            "host": "127.0.0.1",
            "port": 4455,
            "password": "",
            "slPort": 59650,
            "slToken": "",
            "actions": actions
        },
        "hotkeys": {
            "enabled": true,
            "win": "Ctrl+Alt+Shift+Up",
            "loss": "Ctrl+Alt+Shift+Down",
            "undo": "Ctrl+Alt+Shift+Backspace",
            "ingame": "Ctrl+Alt+Shift+O"
        },
        // theme : system | light | dark ; ingameIntro : l'overlay en jeu a déjà été allumé une fois (voir migrate_defaults)
        "app": { "minimizeToTray": true, "startWithWindows": false, "startMinimized": false, "trayHintShown": false, "autoUpdate": true, "onboarded": false, "stepsHidden": false, "theme": "system", "ingameIntro": false },
        "chat": {
            "enabled": true,
            "cooldown": 10,
            "commands": [
                { "name": "wl", "aliases": "record, score", "enabled": true, "text": "" },
                { "name": "mmr", "aliases": "elo", "enabled": true, "text": "" },
                { "name": "last", "aliases": "lastgame", "enabled": true, "text": "" },
                { "name": "streak", "aliases": "", "enabled": true, "text": "" },
                { "name": "ot", "aliases": "overtime", "enabled": false, "text": "" }
            ]
        },
        // url vide = le catalogue officiel
        "market": { "url": "" },
        "caster": {
            "title": "",
            "names": ["", ""],
            "bestOf": 5,
            "wins": [0, 0],
            "autoSeries": true,
            "showSeries": true,
            "showBoosts": true,
            "showTarget": true,
            "showGoals": true,
            "showFeed": true,
            "showPostgame": true,
            "speedUnit": "kmh",
            "themePack": ""
        },
        // v3 : overlay dessiné par-dessus Rocket League (fenêtre transparente qui laisse passer les clics)
        "ingame": {
            "enabled": true,
            "counter": true,
            "caster": true,
            // boost (collé à la jauge de boost) | horizontal | vertical
            "counterLayout": "boost",
            // top-left | top-right | bottom-left | bottom-right (dispositions horizontal / vertical)
            "position": "top-left",
            "scale": 1,
            "onlyWhenFocused": true
        }
    })
}

/// `typeof` JavaScript d'une valeur JSON.
fn js_typeof(v: &Value) -> &'static str {
    match v {
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Null | Value::Array(_) | Value::Object(_) => "object",
    }
}

/// Fusion profonde. `strict` (patchs venant de l'interface) : clé inconnue ignorée, type à respecter ;
/// seules les maps libres (`customSounds`) acceptent de nouvelles clés.
/// Écart volontaire avec la v2 : en mode strict, un objet n'est jamais remplacé par autre chose qu'un objet.
pub fn deep_merge(target: &mut Value, src: &Value, strict: bool) {
    let (Value::Object(t), Value::Object(s)) = (target, src) else { return };
    for (k, v) in s {
        if k == "__proto__" || k == "constructor" || k == "prototype" {
            continue;
        }
        if strict && !t.contains_key(k) {
            continue;
        }
        if let Some(tv) = t.get_mut(k)
            && v.is_object()
            && tv.is_object()
        {
            deep_merge(tv, v, strict && k != "customSounds");
            continue;
        }
        let accept = !strict
            || match t.get(k) {
                None | Some(Value::Null) => true,
                Some(Value::Array(_)) => v.is_array(),
                Some(Value::Object(_)) => false,
                Some(tv) => js_typeof(tv) == js_typeof(v),
            };
        if accept {
            t.insert(k.clone(), v.clone());
        }
    }
}

/// Anciennes valeurs par défaut (en français) : remplacées par « vide » pour suivre la langue choisie.
const OLD_TEXTS: [(&str, &str); 6] =
    [("win", "VICTOIRE"), ("loss", "DÉFAITE"), ("overtime", "OVERTIME"), ("ot_win", "VICTOIRE EN OVERTIME"), ("ot_loss", "DÉFAITE EN OVERTIME"), ("streak", "SÉRIE DE {n}")];
const OLD_TEMPLATE: &str = "{w}{lw} - {l}{ll} · {wr}% · Série {streak}";

/// Couleurs par défaut jusqu'à la 3.0.2 (victoire, défaite, overtime) : remplacées par les nouvelles si aucune des
/// trois n'a été changée.
const OLD_COLORS: [(&str, &str); 3] = [("winColor", "#2ef2a0"), ("lossColor", "#ff4d6d"), ("otColor", "#ffb020")];

fn set(s: &mut Value, section: &str, key: &str, v: Value) {
    if let Some(o) = s.get_mut(section).and_then(Value::as_object_mut) {
        o.insert(key.into(), v);
    }
}

pub fn migrate_defaults(s: &mut Value) {
    let lang = s["language"].as_str().unwrap_or("");
    if lang != "en" && lang != "fr" {
        s["language"] = json!("en");
    }
    let theme = s["app"]["theme"].as_str().unwrap_or("");
    if !["system", "light", "dark"].contains(&theme) {
        set(s, "app", "theme", json!("system"));
    }
    if s["overlay"]["themePack"].as_str().is_some_and(|t| RETIRED_THEMES.contains(&t)) {
        set(s, "overlay", "themePack", json!(DEFAULT_THEME));
    }
    if s["caster"]["themePack"].as_str().is_some_and(|t| RETIRED_THEMES.contains(&t)) {
        set(s, "caster", "themePack", json!(""));
    }
    if let Some(texts) = s.get_mut("alerts").and_then(|a| a.get_mut("texts")).and_then(Value::as_object_mut) {
        for (k, old) in OLD_TEXTS {
            if texts.get(k).and_then(Value::as_str) == Some(old) {
                texts.insert(k.into(), json!(""));
            }
        }
    }
    if OLD_COLORS.iter().all(|(k, old)| s["overlay"][k].as_str().is_some_and(|c| c.eq_ignore_ascii_case(old))) {
        let new = default_settings();
        for (k, _) in OLD_COLORS {
            set(s, "overlay", k, new["overlay"][k].clone());
        }
    }
    if s["overlay"]["labelWin"] == "V" {
        set(s, "overlay", "labelWin", json!(""));
    }
    if s["overlay"]["labelLoss"] == "D" {
        set(s, "overlay", "labelLoss", json!(""));
    }
    if s["text"]["template"] == OLD_TEMPLATE {
        set(s, "text", "template", json!(""));
    }
    // ancienne estimation par défaut (12) : en réalité une partie classée fait plutôt ±9 / ±10
    if s["mmr"]["defaultDelta"].as_f64() == Some(12.0) {
        set(s, "mmr", "defaultDelta", json!(10));
    }
    // 3.0.0 laissait l'overlay en jeu éteint, même après la mise à jour depuis la v2 : il est allumé une fois pour
    // tout le monde (ingameIntro part sur le disque avec le prochain enregistrement), puis le choix de chacun est gardé
    if s["app"]["ingameIntro"] != Value::Bool(true) {
        set(s, "ingame", "enabled", json!(true));
        set(s, "app", "ingameIntro", json!(true));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fusion_stricte_des_patchs() {
        let mut s = default_settings();
        deep_merge(
            &mut s,
            &json!({
                "overlay": { "scale": 1.5, "inconnu": 1, "winColor": 5 },
                "alerts": { "customSounds": { "win": "a.mp3" } },
                "nouveau": true,
                "obs": "pas un objet",
                "__proto__": { "x": 1 }
            }),
            true,
        );
        assert_eq!(s["overlay"]["scale"], 1.5);
        assert!(s["overlay"].get("inconnu").is_none());
        assert_eq!(s["overlay"]["winColor"], "#c6f24e", "type différent refusé");
        assert_eq!(s["alerts"]["customSounds"]["win"], "a.mp3", "map libre : nouvelle clé acceptée");
        assert!(s.get("nouveau").is_none());
        assert!(s["obs"].is_object());
    }

    #[test]
    fn fusion_au_chargement_garde_l_inconnu() {
        let mut s = default_settings();
        deep_merge(&mut s, &json!({ "futur": { "a": 1 }, "overlay": { "layout": "boost" }, "identity": { "names": ["Moi"] } }), false);
        assert_eq!(s["futur"]["a"], 1);
        assert_eq!(s["overlay"]["layout"], "boost");
        assert_eq!(s["overlay"]["scale"], 1, "le reste des valeurs par défaut est gardé");
        assert_eq!(s["identity"]["names"], json!(["Moi"]));
    }

    #[test]
    fn anciennes_valeurs_mises_a_jour() {
        let mut s = default_settings();
        deep_merge(
            &mut s,
            &json!({ "language": "de", "app": { "theme": "blue" }, "overlay": { "themePack": "neon", "labelWin": "V" },
                     "alerts": { "texts": { "win": "VICTOIRE", "loss": "Perdu" } }, "mmr": { "defaultDelta": 12 },
                     "text": { "template": OLD_TEMPLATE } }),
            false,
        );
        migrate_defaults(&mut s);
        assert_eq!(s["language"], "en");
        assert_eq!(s["app"]["theme"], "system");
        assert_eq!(s["overlay"]["themePack"], DEFAULT_THEME);
        assert_eq!(s["overlay"]["labelWin"], "");
        assert_eq!(s["alerts"]["texts"]["win"], "");
        assert_eq!(s["alerts"]["texts"]["loss"], "Perdu");
        assert_eq!(s["mmr"]["defaultDelta"], 10);
        assert_eq!(s["text"]["template"], "");
    }

    /// Réglages relus : valeurs par défaut + ce qui est sur le disque, puis mise à jour (comme `Store::load`).
    fn loaded(disk: Value) -> Value {
        let mut s = default_settings();
        deep_merge(&mut s, &disk, false);
        migrate_defaults(&mut s);
        s
    }

    #[test]
    fn anciennes_couleurs_par_defaut_remplacees() {
        let s = loaded(json!({ "overlay": { "winColor": "#2EF2A0", "lossColor": "#ff4d6d", "otColor": "#ffb020" } }));
        assert_eq!((s["overlay"]["winColor"].as_str(), s["overlay"]["otColor"].as_str()), (Some("#c6f24e"), Some("#ffb454")));
        // une seule couleur choisie : les trois sont gardées
        let s = loaded(json!({ "overlay": { "winColor": "#112233", "lossColor": "#ff4d6d", "otColor": "#ffb020" } }));
        assert_eq!((s["overlay"]["winColor"].as_str(), s["overlay"]["lossColor"].as_str()), (Some("#112233"), Some("#ff4d6d")));
    }

    #[test]
    fn overlay_en_jeu_allume_une_fois() {
        // réglages écrits par la 3.0.0 (overlay éteint par défaut) ou repris de la v2 (pas de section ingame)
        for disk in [json!({ "ingame": { "enabled": false, "counterLayout": "horizontal" }, "app": { "onboarded": true } }), json!({ "app": { "onboarded": true } })] {
            let s = loaded(disk);
            assert_eq!(s["ingame"]["enabled"], true);
            assert_eq!(s["app"]["ingameIntro"], true);
            assert_eq!(s["app"]["onboarded"], true);
        }
        assert_eq!(loaded(json!({ "ingame": { "enabled": false, "counterLayout": "horizontal" } }))["ingame"]["counterLayout"], "horizontal", "le reste est gardé");
        // éteint ensuite par l'utilisateur : son choix est gardé
        let off = loaded(json!({ "ingame": { "enabled": false }, "app": { "ingameIntro": true } }));
        assert_eq!(off["ingame"]["enabled"], false);
        // installation neuve
        assert_eq!(loaded(json!({}))["ingame"]["enabled"], true);
    }

    #[test]
    fn valeurs_par_defaut_v3() {
        let s = default_settings();
        assert_eq!(s["apiKey"].as_str().unwrap().len(), 12);
        assert_eq!(s["hotkeys"]["ingame"], "Ctrl+Alt+Shift+O");
        assert_eq!(s["ingame"]["enabled"], true, "overlay en jeu allumé dès l'installation");
        assert_eq!(s["ingame"]["counterLayout"], "boost");
        assert_eq!(s["obs"]["actions"]["streak"]["duration"], 8);
        assert_eq!(s["alerts"]["duration"]["ot_loss"], 4.5);
    }
}
