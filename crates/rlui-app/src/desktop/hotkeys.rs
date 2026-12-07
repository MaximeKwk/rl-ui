//! Raccourcis clavier globaux : `settings.hotkeys` (format des accélérateurs Electron de la v2, ex.
//! `"Ctrl+Alt+Shift+Up"`), actions `win`, `loss`, `undo` et, nouveau en v3, `ingame` (action `toggle-ingame`).
//! Comme `registerHotkeys()` de la v2 : rien si `enabled` est faux, et la liste des raccourcis refusés
//! (illisibles ou déjà pris par une autre application) est rendue pour la page Réglages.
//!
//! Sous Windows, `global-hotkey` crée une fenêtre cachée sur le fil qui crée [`Hotkeys`] : la créer sur le fil
//! principal (boucle eframe/winit), comme la zone de notification.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use serde_json::Value;

/// Action déclenchée par un raccourci.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotkeyAction {
    Win,
    Loss,
    Undo,
    ToggleIngame,
}

impl HotkeyAction {
    /// Ordre d'enregistrement et clé du réglage (`settings.hotkeys.<clé>`).
    pub const ALL: [(HotkeyAction, &'static str); 4] =
        [(HotkeyAction::Win, "win"), (HotkeyAction::Loss, "loss"), (HotkeyAction::Undo, "undo"), (HotkeyAction::ToggleIngame, "ingame")];

    /// Action du moteur (`core.action(...)`, `/api/action/<action>`).
    pub fn action(self) -> &'static str {
        match self {
            HotkeyAction::Win => "win",
            HotkeyAction::Loss => "loss",
            HotkeyAction::Undo => "undo",
            HotkeyAction::ToggleIngame => "toggle-ingame",
        }
    }
}

/// Accélérateur Electron → modificateurs + touche. `None` si la chaîne n'est pas lisible (touche inconnue,
/// pas de touche, ou deux touches). Les noms sont insensibles à la casse, comme dans Electron.
pub fn parse(acc: &str) -> Option<(Modifiers, Code)> {
    let mut mods = Modifiers::empty();
    let mut key = None;
    for part in acc.split('+') {
        let p = part.trim().to_ascii_lowercase();
        let m = match p.as_str() {
            "ctrl" | "control" | "cmdorctrl" | "commandorcontrol" => Some(Modifiers::CONTROL),
            "alt" | "option" | "altgr" => Some(Modifiers::ALT),
            "shift" => Some(Modifiers::SHIFT),
            "super" | "meta" | "cmd" | "command" => Some(Modifiers::META),
            _ => None,
        };
        if let Some(m) = m {
            mods |= m;
            continue;
        }
        if key.is_some() {
            return None;
        }
        key = Some(code(&p)?);
    }
    key.map(|k| (mods, k))
}

/// Nom de touche Electron (en minuscules) → code physique.
fn code(k: &str) -> Option<Code> {
    use Code::*;
    const LETTERS: [Code; 26] = [
        KeyA, KeyB, KeyC, KeyD, KeyE, KeyF, KeyG, KeyH, KeyI, KeyJ, KeyK, KeyL, KeyM, KeyN, KeyO, KeyP, KeyQ, KeyR, KeyS, KeyT, KeyU, KeyV, KeyW, KeyX, KeyY,
        KeyZ,
    ];
    const DIGITS: [Code; 10] = [Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9];
    const NUMPAD: [Code; 10] = [Numpad0, Numpad1, Numpad2, Numpad3, Numpad4, Numpad5, Numpad6, Numpad7, Numpad8, Numpad9];
    const FKEYS: [Code; 24] = [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12, F13, F14, F15, F16, F17, F18, F19, F20, F21, F22, F23, F24];
    let b = k.as_bytes();
    if b.len() == 1 && b[0].is_ascii_lowercase() {
        return Some(LETTERS[(b[0] - b'a') as usize]);
    }
    if b.len() == 1 && b[0].is_ascii_digit() {
        return Some(DIGITS[(b[0] - b'0') as usize]);
    }
    if let Some(n) = k.strip_prefix("num").and_then(|d| d.parse::<usize>().ok()) {
        return NUMPAD.get(n).copied();
    }
    if let Some(n) = k.strip_prefix('f').and_then(|d| d.parse::<usize>().ok()) {
        return n.checked_sub(1).and_then(|i| FKEYS.get(i)).copied();
    }
    Some(match k {
        "up" => ArrowUp,
        "down" => ArrowDown,
        "left" => ArrowLeft,
        "right" => ArrowRight,
        "space" => Space,
        "tab" => Tab,
        "backspace" => Backspace,
        "delete" => Delete,
        "insert" => Insert,
        "return" | "enter" => Enter,
        "home" => Home,
        "end" => End,
        "pageup" => PageUp,
        "pagedown" => PageDown,
        "escape" | "esc" => Escape,
        "capslock" => CapsLock,
        "numlock" => NumLock,
        "scrolllock" => ScrollLock,
        "printscreen" => PrintScreen,
        "numadd" => NumpadAdd,
        "numsub" => NumpadSubtract,
        "nummult" => NumpadMultiply,
        "numdiv" => NumpadDivide,
        "numdec" => NumpadDecimal,
        "plus" | "=" => Equal,
        "-" => Minus,
        "[" => BracketLeft,
        "]" => BracketRight,
        ";" => Semicolon,
        "'" => Quote,
        "," => Comma,
        "." => Period,
        "/" => Slash,
        "\\" => Backslash,
        "`" => Backquote,
        "volumeup" => AudioVolumeUp,
        "volumedown" => AudioVolumeDown,
        "volumemute" => AudioVolumeMute,
        "medianexttrack" => MediaTrackNext,
        "mediaprevioustrack" => MediaTrackPrevious,
        "mediastop" => MediaStop,
        "mediaplaypause" => MediaPlayPause,
        _ => return None,
    })
}

/// Raccourcis voulus par les réglages : `(action, accélérateur)`, vide si `enabled` est faux. Les accélérateurs
/// vides sont ignorés (raccourci désactivé), comme en v2.
pub fn wanted(hotkeys: &Value) -> Vec<(HotkeyAction, String)> {
    if hotkeys["enabled"] == Value::Bool(false) || !hotkeys.is_object() {
        return Vec::new();
    }
    HotkeyAction::ALL
        .iter()
        .filter_map(|(a, k)| match hotkeys[*k].as_str() {
            Some(s) if !s.trim().is_empty() => Some((*a, s.to_owned())),
            _ => None,
        })
        .collect()
}

type Map = Arc<Mutex<Vec<(u32, HotkeyAction)>>>;
type Route = (Map, Sender<HotkeyAction>, Arc<dyn Fn() + Send + Sync>);

/// Destination des raccourcis : le gestionnaire de `global-hotkey` ne se règle qu'une fois par processus.
static ROUTE: Mutex<Option<Route>> = Mutex::new(None);

/// Raccourcis enregistrés auprès de Windows.
pub struct Hotkeys {
    manager: GlobalHotKeyManager,
    registered: Map,
    keys: Vec<HotKey>,
    applied: Option<Value>,
    refused: Vec<String>,
}

impl Hotkeys {
    /// Crée le gestionnaire (sur le fil principal) ; les actions arrivent par le canal, `notify` réveille l'interface.
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Result<(Hotkeys, Receiver<HotkeyAction>), String> {
        let manager = GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let registered: Map = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = channel();
        *ROUTE.lock().unwrap() = Some((registered.clone(), tx, Arc::new(notify)));
        GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
            if e.state != HotKeyState::Pressed {
                return;
            }
            let r = ROUTE.lock().unwrap().clone();
            let Some((map, tx, notify)) = r else { return };
            let act = map.lock().unwrap().iter().find(|(id, _)| *id == e.id).map(|(_, a)| *a);
            if let Some(a) = act
                && tx.send(a).is_ok()
            {
                notify();
            }
        }));
        Ok((Hotkeys { manager, registered, keys: Vec::new(), applied: None, refused: Vec::new() }, rx))
    }

    /// Enregistre les raccourcis de `settings.hotkeys` (à rappeler quand ils changent ; rien n'est refait s'ils
    /// sont identiques). Rend les accélérateurs refusés (`core.hotkeyErrors` de la v2).
    pub fn apply(&mut self, hotkeys: &Value) -> Vec<String> {
        if self.applied.as_ref() == Some(hotkeys) {
            return self.refused.clone();
        }
        let _ = self.manager.unregister_all(&self.keys);
        self.keys.clear();
        let mut map = Vec::new();
        let mut refused = Vec::new();
        for (act, acc) in wanted(hotkeys) {
            let Some((mods, code)) = parse(&acc) else {
                refused.push(acc);
                continue;
            };
            let hk = HotKey::new(Some(mods), code);
            // deux actions sur le même raccourci : la seconde est refusée, comme dans Electron
            if self.keys.iter().any(|k| k.id() == hk.id()) || self.manager.register(hk).is_err() {
                refused.push(acc);
                continue;
            }
            self.keys.push(hk);
            map.push((hk.id(), act));
        }
        *self.registered.lock().unwrap() = map;
        self.applied = Some(hotkeys.clone());
        self.refused = refused.clone();
        refused
    }

    /// Raccourcis refusés lors du dernier [`Hotkeys::apply`].
    pub fn refused(&self) -> &[String] {
        &self.refused
    }

    /// Retire tous les raccourcis (avant de quitter, ou pendant l'installation d'une mise à jour).
    pub fn clear(&mut self) {
        let _ = self.manager.unregister_all(&self.keys);
        self.keys.clear();
        self.registered.lock().unwrap().clear();
        self.applied = None;
        self.refused.clear();
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn mods(list: &[Modifiers]) -> Modifiers {
        list.iter().fold(Modifiers::empty(), |a, m| a | *m)
    }

    #[test]
    fn decoupage_des_accelerateurs() {
        let (c, a, s, w) = (Modifiers::CONTROL, Modifiers::ALT, Modifiers::SHIFT, Modifiers::META);
        // valeurs par défaut (settings.rs)
        assert_eq!(parse("Ctrl+Alt+Shift+Up"), Some((mods(&[c, a, s]), Code::ArrowUp)));
        assert_eq!(parse("Ctrl+Alt+Shift+Down"), Some((mods(&[c, a, s]), Code::ArrowDown)));
        assert_eq!(parse("Ctrl+Alt+Shift+Backspace"), Some((mods(&[c, a, s]), Code::Backspace)));
        assert_eq!(parse("Ctrl+Alt+Shift+O"), Some((mods(&[c, a, s]), Code::KeyO)));
        // ce que la page Réglages de la v2 peut enregistrer
        assert_eq!(parse("F9"), Some((Modifiers::empty(), Code::F9)));
        assert_eq!(parse("F24"), Some((Modifiers::empty(), Code::F24)));
        assert_eq!(parse("num7"), Some((Modifiers::empty(), Code::Numpad7)));
        assert_eq!(parse("Ctrl+numadd"), Some((c, Code::NumpadAdd)));
        assert_eq!(parse("Super+Shift+7"), Some((mods(&[s, w]), Code::Digit7)));
        assert_eq!(parse("Alt+PageDown"), Some((a, Code::PageDown)));
        assert_eq!(parse("Ctrl+\\"), Some((c, Code::Backslash)));
        assert_eq!(parse("Ctrl+`"), Some((c, Code::Backquote)));
        assert_eq!(parse("Ctrl+Plus"), Some((c, Code::Equal)));
        // noms Electron et casse
        assert_eq!(parse("CommandOrControl+shift+enter"), Some((mods(&[c, s]), Code::Enter)));
        assert_eq!(parse("ctrl + alt + a"), Some((mods(&[c, a]), Code::KeyA)));
        // illisibles
        for bad in ["", "Ctrl+Alt", "Ctrl+Foo", "Ctrl+A+B", "F25", "F0", "num10", "Ctrl+é"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn raccourcis_voulus() {
        let h = json!({ "enabled": true, "win": "Ctrl+Alt+Shift+Up", "loss": "", "undo": "Ctrl+Alt+Shift+Backspace", "ingame": "Ctrl+Alt+Shift+O" });
        let w = wanted(&h);
        assert_eq!(w.iter().map(|(a, _)| a.action()).collect::<Vec<_>>(), ["win", "undo", "toggle-ingame"]);
        assert_eq!(w[2].1, "Ctrl+Alt+Shift+O");
        assert!(wanted(&json!({ "enabled": false, "win": "F9" })).is_empty());
        assert!(wanted(&Value::Null).is_empty());
        // `enabled` absent : actif (les réglages complétés par défaut l'ont toujours)
        assert_eq!(wanted(&json!({ "win": "F9" })).len(), 1);
    }

    /// Enregistrement réel auprès de Windows, avec des touches que personne n'utilise (F21-F23 + modificateurs),
    /// retirées à la fin du test.
    #[cfg(windows)]
    #[test]
    fn enregistrement_et_refus() {
        let (mut hk, _rx) = Hotkeys::new(|| {}).unwrap();
        let h = json!({ "enabled": true, "win": "Ctrl+Alt+Shift+F21", "loss": "Ctrl+Alt+Shift+F21", "undo": "Ctrl+Truc", "ingame": "Ctrl+Alt+Shift+F22" });
        let refused = hk.apply(&h);
        assert_eq!(refused, ["Ctrl+Alt+Shift+F21", "Ctrl+Truc"]);
        assert_eq!(hk.registered.lock().unwrap().iter().map(|(_, a)| *a).collect::<Vec<_>>(), [HotkeyAction::Win, HotkeyAction::ToggleIngame]);
        // mêmes réglages : rien n'est refait
        assert_eq!(hk.apply(&h), refused);
        let off = hk.apply(&json!({ "enabled": false, "win": "Ctrl+Alt+Shift+F23" }));
        assert!(off.is_empty() && hk.registered.lock().unwrap().is_empty());
        assert!(hk.apply(&json!({ "enabled": true, "win": "Ctrl+Alt+Shift+F23" })).is_empty());
        hk.clear();
        assert!(hk.refused().is_empty());
    }
}
