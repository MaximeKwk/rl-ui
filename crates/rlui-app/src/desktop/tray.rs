//! Zone de notification : icône, info-bulle (score de la session) et menu, comme `updateTray()` de la v2 :
//! session (grisée), ouvrir, +1 victoire, +1 défaite, annuler, pause / reprendre, nouvelle session, quitter.
//! Un clic gauche sur l'icône ouvre la fenêtre.
//!
//! L'icône se crée sur le fil principal, celui de la boucle eframe/winit qui pompe déjà les messages Windows :
//! appeler [`Tray::new`] dans la fonction de création passée à `eframe::run_native` (ou plus tard dans `ui`).
//! Les clics arrivent par un canal ; le rappel `notify` sert à réveiller l'interface (`request_repaint`).

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use rlui_core::tr;
use serde_json::Value;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// Icône de la zone de notification de la v2 (sans lettres : lisible en 16 px), 64 × 64 RGBA.
pub const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../../web/assets/icon-tray.png");
/// Icône de l'application (fenêtre, barre des tâches), 256 × 256 RGBA.
pub const APP_ICON_PNG: &[u8] = include_bytes!("../../../../web/assets/icon.png");

/// Clic dans la zone de notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    Open,
    Win,
    Loss,
    Undo,
    Pause,
    NewSession,
    Quit,
}

impl TrayEvent {
    const ALL: [TrayEvent; 7] = [TrayEvent::Open, TrayEvent::Win, TrayEvent::Loss, TrayEvent::Undo, TrayEvent::Pause, TrayEvent::NewSession, TrayEvent::Quit];

    /// Action du moteur correspondante (`core.action(...)` de la v2) ; `None` pour ouvrir et quitter.
    pub fn action(self) -> Option<&'static str> {
        match self {
            TrayEvent::Win => Some("win"),
            TrayEvent::Loss => Some("loss"),
            TrayEvent::Undo => Some("undo"),
            TrayEvent::Pause => Some("toggle-pause"),
            TrayEvent::NewSession => Some("new-session"),
            TrayEvent::Open | TrayEvent::Quit => None,
        }
    }

    fn id(self) -> &'static str {
        match self {
            TrayEvent::Open => "rlui-open",
            TrayEvent::Win => "rlui-win",
            TrayEvent::Loss => "rlui-loss",
            TrayEvent::Undo => "rlui-undo",
            TrayEvent::Pause => "rlui-pause",
            TrayEvent::NewSession => "rlui-new-session",
            TrayEvent::Quit => "rlui-quit",
        }
    }

    /// Clé du texte fixe de l'entrée (celui de pause dépend de l'état).
    fn label_key(self) -> &'static str {
        match self {
            TrayEvent::Open => "e.open",
            TrayEvent::Win => "e.win",
            TrayEvent::Loss => "e.loss",
            TrayEvent::Undo => "e.undo",
            TrayEvent::Pause => "e.pause",
            TrayEvent::NewSession => "e.newSession",
            TrayEvent::Quit => "e.quit",
        }
    }

    fn from_id(id: &str) -> Option<TrayEvent> {
        TrayEvent::ALL.into_iter().find(|e| e.id() == id)
    }
}

/// Ce que montre la zone de notification.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TrayModel {
    pub wins: i64,
    pub losses: i64,
    pub played: i64,
    pub win_rate: i64,
    /// Lettre des victoires (`overlay.labelWin`, sinon « V » / « W »)
    pub label_win: String,
    pub label_loss: String,
    pub paused: bool,
}

impl TrayModel {
    /// Depuis le message `state` des overlays (`public_state`) et les réglages complets.
    pub fn from_state(state: &Value, settings: &Value) -> TrayModel {
        let n = |v: &Value| v.as_f64().unwrap_or(0.0).round() as i64;
        let s = &state["session"];
        let label = |k: &str, def: &str| match settings["overlay"][k].as_str() {
            Some(l) if !l.is_empty() => l.to_owned(),
            _ => tr!(def),
        };
        TrayModel {
            wins: n(&s["wins"]),
            losses: n(&s["losses"]),
            played: n(&s["played"]),
            win_rate: n(&s["winRate"]),
            label_win: label("labelWin", "lbl.w"),
            label_loss: label("labelLoss", "lbl.l"),
            paused: settings["paused"].as_bool().or_else(|| state["status"]["paused"].as_bool()).unwrap_or(false),
        }
    }
}

/// Textes calculés du modèle (dans la langue de l'application).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayTexts {
    pub tooltip: String,
    pub session: String,
    pub pause: String,
}

pub fn texts(m: &TrayModel) -> TrayTexts {
    let paused_tip = if m.paused { tr!("e.pausedTip") } else { String::new() };
    let wr = if m.played > 0 { format!(" ({}%)", m.win_rate) } else { String::new() };
    TrayTexts {
        tooltip: format!("RL-UI — {}{} - {}{}{}", m.wins, m.label_win, m.losses, m.label_loss, paused_tip),
        session: tr!("e.session", w = m.wins, lw = m.label_win, l = m.losses, ll = m.label_loss, wr = wr),
        pause: tr!(if m.paused { "e.resume" } else { "e.pause" }),
    }
}

/// Décode un PNG en RGBA 8 bits (palette, gris et RGB convertis), sans autre dépendance que `png`.
pub fn decode_png(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    let px = (info.width * info.height) as usize;
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf,
        png::ColorType::Rgb => buf.as_chunks::<3>().0.iter().flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        png::ColorType::GrayscaleAlpha => buf.as_chunks::<2>().0.iter().flat_map(|c| [c[0], c[0], c[0], c[1]]).collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    (rgba.len() == px * 4).then_some((rgba, info.width, info.height))
}

/// Réduit une image RGBA de moitié (moyenne de 2 × 2 pixels pondérée par l'opacité) : l'icône de 64 px
/// devient nette en 32 px, la taille de la zone de notification en 200 %.
pub fn halve(rgba: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            let mut acc = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                let i = ((sy * w + sx) * 4) as usize;
                let a = u32::from(rgba[i + 3]);
                for c in 0..3 {
                    acc[c] += u32::from(rgba[i + c]) * a;
                }
                acc[3] += a;
            }
            let a = acc[3];
            for c in acc.iter().take(3) {
                out.push(c.checked_div(a).unwrap_or(0) as u8);
            }
            out.push((a / 4) as u8);
        }
    }
    (out, nw, nh)
}

type Route = (Sender<TrayEvent>, Arc<dyn Fn() + Send + Sync>);

/// Destination des clics : les gestionnaires de `tray-icon` sont globaux (et celui de l'icône ne se règle qu'une
/// fois par processus), ils passent donc par ici.
static ROUTE: Mutex<Option<Route>> = Mutex::new(None);

fn route(e: TrayEvent) {
    let r = ROUTE.lock().unwrap().clone();
    if let Some((tx, notify)) = r
        && tx.send(e).is_ok()
    {
        notify();
    }
}

/// Icône de la zone de notification ; elle disparaît quand la valeur est détruite.
pub struct Tray {
    icon: TrayIcon,
    session: MenuItem,
    items: Vec<(TrayEvent, MenuItem)>,
    shown: Option<TrayModel>,
}

impl Tray {
    /// Crée l'icône (sur le fil principal). `png` : [`TRAY_ICON_PNG`] en général.
    pub fn new(png: &[u8], notify: impl Fn() + Send + Sync + 'static) -> Result<(Tray, Receiver<TrayEvent>), String> {
        let (rgba, w, h) = decode_png(png).ok_or("icône illisible")?;
        let (rgba, w, h) = if w >= 64 { halve(&rgba, w, h) } else { (rgba, w, h) };
        let icon = Icon::from_rgba(rgba, w, h).map_err(|e| e.to_string())?;

        let (tx, rx) = channel();
        *ROUTE.lock().unwrap() = Some((tx, Arc::new(notify)));
        MenuEvent::set_event_handler(Some(Arc::new(|e: MenuEvent| {
            if let Some(ev) = TrayEvent::from_id(e.id.as_ref()) {
                route(ev);
            }
        })));
        TrayIconEvent::set_event_handler(Some(|e: TrayIconEvent| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                route(TrayEvent::Open);
            }
        }));

        let session = MenuItem::new("RL-UI", false, None);
        let items: Vec<(TrayEvent, MenuItem)> = TrayEvent::ALL.into_iter().map(|e| (e, MenuItem::with_id(e.id(), tr!(e.label_key()), true, None))).collect();
        let menu = Menu::new();
        let (sep1, sep2) = (PredefinedMenuItem::separator(), PredefinedMenuItem::separator());
        let it = |i: usize| &items[i].1;
        menu.append_items(&[&session, &sep1, it(0), it(1), it(2), it(3), it(4), it(5), &sep2, it(6)]).map_err(|e| e.to_string())?;
        let icon = TrayIconBuilder::new()
            .with_id("rlui")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("RL-UI")
            .with_icon(icon)
            .build()
            .map_err(|e| e.to_string())?;
        Ok((Tray { icon, session, items, shown: None }, rx))
    }

    /// Met à jour l'info-bulle et le menu (seulement si quelque chose a changé). La v2 regroupait les mises à
    /// jour sur 1 s ; ici elles ne coûtent presque rien, `main.rs` peut appeler à chaque changement du moteur.
    pub fn update(&mut self, m: &TrayModel) {
        if self.shown.as_ref() == Some(m) {
            return;
        }
        let t = texts(m);
        let _ = self.icon.set_tooltip(Some(&t.tooltip));
        self.session.set_text(&t.session);
        if let Some((_, pause)) = self.items.iter().find(|(e, _)| *e == TrayEvent::Pause) {
            pause.set_text(&t.pause);
        }
        self.shown = Some(m.clone());
    }

    /// Retraduit les entrées du menu (changement de langue) ; le prochain [`Tray::update`] refait le reste.
    pub fn retranslate(&mut self) {
        for (e, item) in &self.items {
            item.set_text(tr!(e.label_key()));
        }
        self.shown = None;
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        *ROUTE.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rlui_core::i18n::{Lang, set_thread_lang};
    use serde_json::json;

    #[test]
    fn textes_comme_la_v2() {
        set_thread_lang(Some(Lang::Fr));
        let st = json!({ "session": { "wins": 5, "losses": 2, "played": 7, "winRate": 71 }, "status": { "paused": false } });
        let mut m = TrayModel::from_state(&st, &json!({ "overlay": { "labelWin": "", "labelLoss": "" }, "paused": false }));
        assert_eq!((m.wins, m.losses, m.label_win.as_str(), m.label_loss.as_str()), (5, 2, "V", "D"));
        let t = texts(&m);
        assert_eq!(t.tooltip, "RL-UI — 5V - 2D");
        assert_eq!(t.session, "Session : 5V - 2D (71%)");
        assert_eq!(t.pause, "Mettre en pause");
        m.paused = true;
        m.played = 0;
        let t = texts(&m);
        assert_eq!(t.tooltip, "RL-UI — 5V - 2D (pause)");
        assert_eq!(t.session, "Session : 5V - 2D");
        assert_eq!(t.pause, "Reprendre le tracking");
        set_thread_lang(Some(Lang::En));
        let m = TrayModel::from_state(&st, &json!({ "overlay": { "labelWin": "G", "labelLoss": "P" }, "paused": true }));
        let t = texts(&m);
        assert_eq!(t.tooltip, "RL-UI — 5G - 2P (paused)");
        assert_eq!(t.session, "Session: 5G - 2P (71%)");
        set_thread_lang(None);
    }

    #[test]
    fn evenements_et_actions() {
        for e in TrayEvent::ALL {
            assert_eq!(TrayEvent::from_id(e.id()), Some(e));
        }
        assert_eq!(TrayEvent::from_id("x"), None);
        assert_eq!(TrayEvent::Pause.action(), Some("toggle-pause"));
        assert_eq!(TrayEvent::NewSession.action(), Some("new-session"));
        assert_eq!(TrayEvent::Quit.action(), None);
    }

    #[test]
    fn icones_decodees() {
        let (rgba, w, h) = decode_png(TRAY_ICON_PNG).unwrap();
        assert_eq!((w, h, rgba.len()), (64, 64, 64 * 64 * 4));
        let (small, sw, sh) = halve(&rgba, w, h);
        assert_eq!((sw, sh, small.len()), (32, 32, 32 * 32 * 4));
        assert!(small.as_chunks::<4>().0.iter().any(|p| p[3] > 200), "icône visible");
        let (_, w, h) = decode_png(APP_ICON_PNG).unwrap();
        assert_eq!((w, h), (256, 256));
        assert!(decode_png(b"pas un png").is_none());
        // moyenne pondérée par l'opacité : un pixel transparent ne noircit pas ses voisins
        let px = [255, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 0, 0];
        let (o, _, _) = halve(&px, 2, 2);
        assert_eq!(o, [255, 0, 0, 127]);
    }
}
