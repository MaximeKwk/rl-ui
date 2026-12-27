//! Overlay en surcouche du jeu : une fenêtre transparente, toujours au-dessus, qui laisse passer les clics
//! et ne prend jamais le focus, calée exactement sur la zone de jeu de Rocket League.
//!
//! `main.rs` appelle [`Overlay::show`] à chaque image de la fenêtre principale (et quand le suivi de la fenêtre
//! du jeu ou le moteur changent) ; l'overlay crée, place ou cache son viewport egui et ne se repeint que si ce
//! qu'il affiche change (plus quelques images pendant une animation courte).

pub mod draw;
pub mod layout;
pub mod view;
pub mod watch;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use eframe::egui::{Context, LayerId, Rect, ViewportBuilder, ViewportId, vec2};
use rlui_core::rl_config::WindowMode;
use serde_json::Value;

use draw::{Anim, CounterPlace, FLASH_SECS, GOAL_SECS};
use view::{CasterView, Corner, CounterLayout, CounterView, GoalView};

/// Titre (unique) de la fenêtre de l'overlay : sert à la retrouver pour la placer au pixel près.
pub const OVERLAY_TITLE: &str = "RL-UI - overlay en jeu";
const VIEWPORT: &str = "rlui-ingame";

/// Rectangle en pixels écran : x, y, largeur, hauteur.
type Zone = (i32, i32, i32, i32);

/// Pixels laissés libres à droite et en bas de la zone de jeu. Une fenêtre OpenGL qui couvre exactement l'écran est
/// prise pour un jeu en plein écran par Windows et certains pilotes (NVIDIA surtout) : elle perd sa transparence et
/// l'écran devient noir ou clignote.
const GAP: i32 = 1;

/// Zone de la fenêtre de l'overlay pour cette zone de jeu.
fn window_rect((x, y, w, h): Zone) -> Zone {
    (x, y, (w - GAP).max(1), (h - GAP).max(1))
}

/// Images dessinées hors de l'écran avant de poser la fenêtre sur le jeu.
const READY_FRAMES: u32 = 2;

/// Identifiant egui du viewport de l'overlay.
pub fn viewport_id() -> ViewportId {
    ViewportId::from_hash_of(VIEWPORT)
}

/// Entrée de l'overlay, lue à chaque appel.
pub struct IngameInput<'a> {
    /// `engine.with(|c| c.public_state())` : le message `state` des overlays web
    pub state: &'a Value,
    /// `engine.with(|c| c.caster_state())` quand je suis spectateur ([`spectating`])
    pub caster: Option<&'a Value>,
    /// Réglages complets (`ingame`, `overlay` pour les couleurs et le calibrage du compteur)
    pub settings: &'a Value,
    pub game: watch::GameWindow,
    /// Lu depuis `TASystemSettings.ini`
    pub mode: WindowMode,
}

/// Pourquoi l'overlay est caché (la page « En jeu » l'affiche).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenReason {
    /// `ingame.enabled` est faux
    Disabled,
    /// Rocket League ne tourne pas (ou sa fenêtre n'est pas trouvée)
    GameNotRunning,
    /// Plein écran exclusif : aucune fenêtre ne peut s'afficher par-dessus (passer en « Sans bordure »)
    ExclusiveFullscreen,
    /// Fenêtre du jeu réduite
    Minimized,
    /// Le jeu n'est pas au premier plan (`ingame.onlyWhenFocused`)
    NotFocused,
    /// Rien à afficher (compteur et HUD caster désactivés, ou compteur « boost » hors partie)
    NothingToShow,
}

impl HiddenReason {
    pub fn code(self) -> &'static str {
        match self {
            HiddenReason::Disabled => "disabled",
            HiddenReason::GameNotRunning => "noGame",
            HiddenReason::ExclusiveFullscreen => "fullscreen",
            HiddenReason::Minimized => "minimized",
            HiddenReason::NotFocused => "notFocused",
            HiddenReason::NothingToShow => "nothing",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngameStatus {
    Shown,
    Hidden(HiddenReason),
}

impl IngameStatus {
    pub fn is_shown(self) -> bool {
        self == IngameStatus::Shown
    }

    /// `shown` ou le code de la raison.
    pub fn code(self) -> &'static str {
        match self {
            IngameStatus::Shown => "shown",
            IngameStatus::Hidden(r) => r.code(),
        }
    }
}

/// Ce que l'overlay dessine (comparé d'une image à l'autre : pas de repeinte s'il ne change pas).
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub counter: Option<(CounterView, CounterPlace)>,
    /// HUD caster et son échelle (`ingame.scale`)
    pub caster: Option<(CasterView, f32)>,
}

fn num_or(v: &Value, def: f64) -> f64 {
    v.as_f64().filter(|n| n.is_finite()).unwrap_or(def)
}

/// Je regarde la partie sans y jouer : mon compte du jeu est connu mais n'est pas parmi les joueurs
/// (`live.identityState`, message `state`). Seul cas où le HUD caster s'affiche : en partie, freeplay compris,
/// c'est le compteur (le flux caster, lui, suit toutes les parties, pour l'overlay caster d'OBS).
pub fn spectating(state: &Value) -> bool {
    state["live"]["identityState"] == "spectator"
}

/// Décision pure : affiché ou caché (et pourquoi), et la scène à dessiner. En spectateur, le HUD caster passe avant
/// le compteur (la session du joueur n'est pas à l'écran).
pub fn decide(input: &IngameInput) -> (IngameStatus, Option<Scene>) {
    let ig = &input.settings["ingame"];
    let hidden = |r| (IngameStatus::Hidden(r), None);
    if ig["enabled"] != Value::Bool(true) {
        return hidden(HiddenReason::Disabled);
    }
    let g = &input.game;
    if !g.found {
        return hidden(HiddenReason::GameNotRunning);
    }
    if input.mode == WindowMode::Fullscreen {
        return hidden(HiddenReason::ExclusiveFullscreen);
    }
    if g.minimized {
        return hidden(HiddenReason::Minimized);
    }
    if ig["onlyWhenFocused"] != Value::Bool(false) && !g.foreground {
        return hidden(HiddenReason::NotFocused);
    }
    let scale = num_or(&ig["scale"], 1.0).clamp(0.5, 2.5) as f32;
    let caster = if ig["caster"] != Value::Bool(false) && spectating(input.state) { input.caster.and_then(view::caster_view).map(|v| (v, scale)) } else { None };
    let counter = if caster.is_none() && ig["counter"] != Value::Bool(false) {
        let layout = CounterLayout::parse(ig["counterLayout"].as_str().unwrap_or("boost"));
        view::counter_view(input.state, input.settings).filter(|v| layout != CounterLayout::Boost || v.in_match).map(|v| {
            let o = &input.settings["overlay"];
            let place = CounterPlace {
                layout,
                corner: Corner::parse(ig["position"].as_str().unwrap_or("top-left")),
                scale,
                boost_offset: vec2(num_or(&o["boostX"], 0.0) as f32, num_or(&o["boostY"], 0.0) as f32),
                guide: o["boostGuide"] == Value::Bool(true),
            };
            (v, place)
        })
    } else {
        None
    };
    if counter.is_none() && caster.is_none() {
        return hidden(HiddenReason::NothingToShow);
    }
    (IngameStatus::Shown, Some(Scene { counter, caster }))
}

/// État partagé avec le rappel du viewport (appelé par egui au moment où il repeint l'overlay).
#[derive(Default)]
struct Shared {
    scene: Option<Scene>,
    flash: Option<(bool, Instant)>,
    goal: Option<(GoalView, Instant)>,
    /// Images déjà dessinées depuis la création de la fenêtre
    frames: u32,
}

impl Shared {
    /// Animations à l'instant `now` (les finies sont retirées) ; `true` s'il faut encore des images.
    fn anim(&mut self, now: Instant) -> (Anim, bool) {
        let t = |at: Instant, secs: f32| now.saturating_duration_since(at).as_secs_f32() / secs;
        if self.flash.is_some_and(|(_, at)| t(at, FLASH_SECS) >= 1.0) {
            self.flash = None;
        }
        if self.goal.as_ref().is_some_and(|(_, at)| t(*at, GOAL_SECS) >= 1.0) {
            self.goal = None;
        }
        let anim = Anim { flash: self.flash.map(|(w, at)| (w, t(at, FLASH_SECS))), goal: self.goal.as_ref().map(|(g, at)| (g.clone(), t(*at, GOAL_SECS))) };
        let more = anim.flash.is_some() || anim.goal.is_some();
        (anim, more)
    }
}

/// L'overlay en jeu.
pub struct Overlay {
    shared: Arc<Mutex<Shared>>,
    status: IngameStatus,
    /// Le viewport existe (fenêtre créée ou en cours de création)
    open: bool,
    /// Fenêtre de l'overlay (HWND), 0 tant qu'elle n'est pas trouvée
    hwnd: isize,
    /// Zone, visibilité et jeu au premier plan lors du dernier placement
    placed: Option<(Zone, bool, bool)>,
    last_record: Option<(String, i64, i64)>,
    last_scores: Option<[i64; 2]>,
}

impl Default for Overlay {
    fn default() -> Self {
        Overlay::new()
    }
}

impl Overlay {
    pub fn new() -> Overlay {
        Overlay { shared: Arc::new(Mutex::new(Shared::default())), status: IngameStatus::Hidden(HiddenReason::Disabled), open: false, hwnd: 0, placed: None, last_record: None, last_scores: None }
    }

    /// Dernier statut calculé.
    pub fn status(&self) -> IngameStatus {
        self.status
    }

    /// Image de l'overlay à sa prochaine repeinte (pixels RGBA prémultipliés, transparence comprise) : aperçu de
    /// la page « En jeu », captures de l'exemple `ingame_demo`. Sans effet si l'overlay n'est pas ouvert.
    pub fn screenshot(&self, ctx: &Context, done: impl FnOnce(Arc<eframe::egui::ColorImage>) + Send + 'static) -> bool {
        if !self.open {
            return false;
        }
        ctx.send_viewport_cmd_to(viewport_id(), eframe::egui::ViewportCommand::Screenshot(eframe::egui::ScreenshotCallback::new(done)));
        true
    }

    /// La fenêtre de l'overlay est trouvée et calée sur la zone de jeu.
    pub fn is_placed(&self) -> bool {
        self.placed.is_some_and(|(_, visible, _)| visible)
    }

    /// La fenêtre attend d'être calée : il faut une nouvelle passe, même si rien d'autre ne change.
    pub fn is_pending(&self) -> bool {
        self.open && self.placed.is_none()
    }

    /// Événement du flux caster (`casterEvent`) : un but montre le bandeau avec le buteur, la passe et la vitesse.
    pub fn caster_event(&mut self, ctx: &Context, e: &Value, mph: bool) {
        let Some(g) = GoalView::from_event(e, mph) else { return };
        let mut sh = self.shared.lock().unwrap();
        // le score a pu monter juste avant : on garde l'instant de départ du bandeau déjà visible
        let at = match &sh.goal {
            Some((_, at)) if at.elapsed() < Duration::from_secs(3) => *at,
            _ => Instant::now(),
        };
        sh.goal = Some((g, at));
        drop(sh);
        ctx.request_repaint_of(viewport_id());
    }

    /// Animations déclenchées par un changement de la scène (victoire / défaite ajoutée, but marqué).
    fn detect(&mut self, scene: Option<&Scene>) {
        let now = Instant::now();
        let mut sh = self.shared.lock().unwrap();
        if let Some((v, _)) = scene.and_then(|s| s.counter.as_ref()) {
            if let Some((id, w, l)) = &self.last_record
                && *id == v.session
            {
                if v.wins > *w {
                    sh.flash = Some((true, now));
                } else if v.losses > *l {
                    sh.flash = Some((false, now));
                }
            }
            self.last_record = Some((v.session.clone(), v.wins, v.losses));
        }
        match scene.and_then(|s| s.caster.as_ref()) {
            Some((v, _)) => {
                let scores = [v.teams[0].score, v.teams[1].score];
                if let Some(prev) = self.last_scores {
                    for t in 0..2 {
                        let recent = sh.goal.as_ref().is_some_and(|(_, at)| now.saturating_duration_since(*at) < Duration::from_secs(3));
                        if scores[t] > prev[t] && !recent {
                            sh.goal = Some((GoalView { team: t, scorer: String::new(), assist: String::new(), speed: String::new() }, now));
                        }
                    }
                }
                self.last_scores = Some(scores);
            }
            None => self.last_scores = None,
        }
    }

    /// Crée / place / cache le viewport. Appelé à chaque image de la fenêtre principale.
    pub fn show(&mut self, ctx: &Context, input: &IngameInput) -> IngameStatus {
        let (status, scene) = decide(input);
        self.status = status;
        // réduit ou pas au premier plan : la fenêtre est seulement cachée (retour rapide au jeu)
        let keep = match status {
            IngameStatus::Shown => true,
            IngameStatus::Hidden(HiddenReason::Minimized | HiddenReason::NotFocused) => self.open,
            IngameStatus::Hidden(_) => false,
        };
        if !keep {
            // plus d'appel à show_viewport_deferred : egui ferme la fenêtre
            self.open = false;
            self.hwnd = 0;
            self.placed = None;
            self.last_record = None;
            self.last_scores = None;
            let mut sh = self.shared.lock().unwrap();
            *sh = Shared::default();
            return status;
        }
        if status.is_shown() {
            self.detect(scene.as_ref());
            let mut sh = self.shared.lock().unwrap();
            if sh.scene != scene || sh.flash.is_some() || sh.goal.is_some() {
                sh.scene = scene;
                ctx.request_repaint_of(viewport_id());
            }
        }
        self.open = true;
        let shared = self.shared.clone();
        let builder = ViewportBuilder::default()
            .with_title(OVERLAY_TITLE)
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top()
            .with_mouse_passthrough(true)
            .with_taskbar(false)
            .with_active(false)
            .with_has_shadow(false)
            .with_resizable(false)
            // créée hors de l'écran puis calée par `place` (pas de `with_visible(false)` : winit croirait la fenêtre
            // cachée et eframe ne la peindrait jamais)
            .with_position([-32000.0, -32000.0])
            .with_inner_size([400.0, 300.0]);
        ctx.show_viewport_deferred(viewport_id(), builder, move |ui, _class| {
            let ctx = ui.ctx().clone();
            let (scene, anim, more) = {
                let mut sh = shared.lock().unwrap();
                sh.frames = sh.frames.saturating_add(1);
                let (anim, more) = sh.anim(Instant::now());
                let more = more || sh.frames < READY_FRAMES;
                (sh.scene.clone(), anim, more)
            };
            // toute la zone de jeu, bord laissé libre compris : le HUD reste aligné sur celui du jeu
            let win = ctx.content_rect();
            let area = Rect::from_min_size(win.min, win.size() + vec2(1.0, 1.0) * (GAP as f32 / ctx.pixels_per_point()));
            let painter = ctx.layer_painter(LayerId::background());
            if let Some(s) = &scene {
                if let Some((c, scale)) = &s.caster {
                    draw::caster(&painter, area, c, *scale, &anim);
                }
                if let Some((v, place)) = &s.counter {
                    draw::counter(&painter, area, v, place, &anim);
                }
            }
            if more {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        });
        self.place(ctx, window_rect(input.game.rect), status.is_shown(), input.game.foreground);
        status
    }

    /// Cale la fenêtre sur la zone de jeu (quand la zone, la visibilité ou le premier plan change, ou si Windows l'a
    /// redimensionnée : écran d'une autre échelle).
    fn place(&mut self, ctx: &Context, rect: Zone, visible: bool, foreground: bool) {
        if self.hwnd == 0 {
            // pas avant ses premières images : une fenêtre encore vide s'afficherait en noir par-dessus le jeu
            let ready = self.shared.lock().unwrap().frames >= READY_FRAMES;
            self.hwnd = if ready { find_overlay_window().unwrap_or(0) } else { 0 };
            if self.hwnd == 0 {
                // fenêtre en cours de création : on réessaie bientôt
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
        }
        if self.placed == Some((rect, visible, foreground)) && (!visible || outer_rect(self.hwnd) == Some(rect)) {
            return;
        }
        if place_window(self.hwnd, rect, visible) {
            self.placed = Some((rect, visible, foreground));
            ctx.request_repaint_of(viewport_id());
        } else {
            // fenêtre détruite entre-temps : on la recherchera
            self.hwnd = 0;
            self.placed = None;
        }
    }
}

/// Place la fenêtre de l'overlay sur la zone de jeu (pixels écran) et lui donne les styles Windows qui
/// garantissent qu'elle ne vole pas le focus et laisse passer les clics. `visible` la montre ou la cache
/// sans la détruire (passage rapide du jeu au bureau).
pub fn place_overlay(rect: Zone, visible: bool) -> bool {
    find_overlay_window().is_some_and(|h| place_window(h, window_rect(rect), visible))
}

/// Fenêtre de l'overlay de ce processus (HWND), si elle existe.
pub fn find_overlay_window() -> Option<isize> {
    #[cfg(windows)]
    {
        own_window(OVERLAY_TITLE).map(|h| h.0 as isize)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn place_window(hwnd: isize, rect: Zone, visible: bool) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, HWND_TOPMOST, IsWindow, SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos,
    };
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        let (style, ex) = (GetWindowLongPtrW(hwnd, GWL_STYLE), GetWindowLongPtrW(hwnd, GWL_EXSTYLE));
        let (want_style, want_ex) = overlay_styles(style as u32, ex as u32);
        if want_style != style as u32 {
            SetWindowLongPtrW(hwnd, GWL_STYLE, want_style as isize);
        }
        if want_ex != ex as u32 {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want_ex as isize);
        }
        let (x, y, w, h) = rect;
        let flags = SWP_NOACTIVATE | SWP_FRAMECHANGED | if visible { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE };
        let mut ok = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w.max(1), h.max(1), flags).is_ok();
        // arrivée sur un écran d'une autre échelle : winit redimensionne la fenêtre pendant l'appel, on la recale
        if visible && ok && outer_rect(hwnd.0 as isize) != Some(rect) {
            ok = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, w.max(1), h.max(1), flags).is_ok();
        }
        ok
    }
}

/// Styles de la fenêtre de l'overlay. winit garde le cadre et le menu système d'une fenêtre « sans décorations » et les
/// recouvre avec son image ; ici l'image est transparente : le liseré et la croix de fermeture se verraient par-dessus
/// le jeu.
#[cfg(windows)]
fn overlay_styles(style: u32, ex: u32) -> (u32, u32) {
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_CAPTION, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_EX_WINDOWEDGE, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    };
    let frame = WS_CAPTION.0 | WS_SYSMENU.0 | WS_THICKFRAME.0 | WS_MINIMIZEBOX.0 | WS_MAXIMIZEBOX.0;
    ((style & !frame) | WS_POPUP.0, (ex & !WS_EX_WINDOWEDGE.0) | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0)
}

/// Rectangle de la fenêtre en pixels écran (sans bordure : c'est aussi sa zone de dessin).
#[cfg(windows)]
fn outer_rect(hwnd: isize) -> Option<Zone> {
    use windows::Win32::Foundation::{HWND, RECT};
    let mut r = RECT::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(HWND(hwnd as *mut _), &mut r).ok()? };
    Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
}

#[cfg(not(windows))]
fn outer_rect(_hwnd: isize) -> Option<Zone> {
    None
}

#[cfg(not(windows))]
fn place_window(_hwnd: isize, _rect: Zone, _visible: bool) -> bool {
    false
}

/// Fenêtre de premier niveau de ce processus portant ce titre.
#[cfg(windows)]
fn own_window(title: &str) -> Option<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId};
    struct Search {
        pid: u32,
        title: Vec<u16>,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lp: LPARAM) -> windows::core::BOOL {
        let s = unsafe { &mut *(lp.0 as *mut Search) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != s.pid {
            return true.into();
        }
        let mut buf = [0u16; 128];
        let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
        if buf[..n] == s.title[..] {
            s.found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    let mut s = Search { pid: unsafe { GetCurrentProcessId() }, title: title.encode_utf16().collect(), found: None };
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(&mut s as *mut Search as isize));
    }
    s.found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings(ingame: Value) -> Value {
        let mut s = rlui_core::settings::default_settings();
        if let (Value::Object(cur), Value::Object(patch)) = (&mut s["ingame"], ingame) {
            cur.extend(patch);
        }
        s
    }

    fn game() -> watch::GameWindow {
        watch::GameWindow { found: true, foreground: true, minimized: false, rect: (0, 0, 1920, 1080), scale: 1.0, hwnd: 1 }
    }

    fn state(in_match: bool) -> Value {
        json!({ "session": { "id": "s", "wins": 2, "losses": 1, "played": 3, "winRate": 67, "streak": 1, "otWins": 0, "otLosses": 0, "mmr": null },
            "live": { "inMatch": in_match, "ended": false } })
    }

    /// En partie avec l'identité donnée (`ok` : je joue, `spectator` : je regarde, `pending`, `unknown`).
    fn state_as(identity: &str) -> Value {
        let mut st = state(true);
        st["live"]["identityState"] = json!(identity);
        st
    }

    fn run(settings: &Value, state: &Value, caster: Option<&Value>, game: watch::GameWindow, mode: WindowMode) -> (IngameStatus, Option<Scene>) {
        decide(&IngameInput { state, caster, settings, game, mode })
    }

    #[test]
    fn statut_et_raisons() {
        let st = state(true);
        let on = settings(json!({ "enabled": true }));
        let b = WindowMode::Borderless;
        // éteint (page En jeu ou Ctrl+Alt+Shift+O) ; allumé par défaut depuis la 3.0.1
        assert_eq!(run(&settings(json!({ "enabled": false })), &st, None, game(), b).0, IngameStatus::Hidden(HiddenReason::Disabled));
        assert!(run(&settings(json!({})), &st, None, game(), b).0.is_shown());
        assert_eq!(run(&on, &st, None, watch::GameWindow::default(), b).0, IngameStatus::Hidden(HiddenReason::GameNotRunning));
        assert_eq!(run(&on, &st, None, game(), WindowMode::Fullscreen).0, IngameStatus::Hidden(HiddenReason::ExclusiveFullscreen));
        assert_eq!(run(&on, &st, None, watch::GameWindow { minimized: true, ..game() }, b).0, IngameStatus::Hidden(HiddenReason::Minimized));
        let bg = watch::GameWindow { foreground: false, ..game() };
        assert_eq!(run(&on, &st, None, bg, b).0, IngameStatus::Hidden(HiddenReason::NotFocused));
        // onlyWhenFocused désactivé : affiché même derrière une autre fenêtre
        assert!(run(&settings(json!({ "enabled": true, "onlyWhenFocused": false })), &st, None, bg, b).0.is_shown());
        // mode inconnu (fichier absent), fenêtré ou sans bordure : affiché
        for m in [WindowMode::Windowed, WindowMode::Unknown, WindowMode::Borderless] {
            let (s, scene) = run(&on, &st, None, game(), m);
            assert!(s.is_shown());
            let scene = scene.unwrap();
            assert!(scene.caster.is_none());
            let (v, place) = scene.counter.unwrap();
            assert_eq!((v.wins, place.layout, place.scale), (2, CounterLayout::Boost, 1.0));
        }
        assert_eq!(IngameStatus::Hidden(HiddenReason::ExclusiveFullscreen).code(), "fullscreen");
        assert_eq!(IngameStatus::Shown.code(), "shown");
    }

    #[test]
    fn ne_couvre_jamais_tout_l_ecran() {
        assert_eq!(window_rect((0, 0, 1920, 1080)), (0, 0, 1919, 1079));
        assert_eq!(window_rect((-2560, 40, 2560, 1440)), (-2560, 40, 2559, 1439));
        assert_eq!(window_rect((5, 5, 0, 0)), (5, 5, 1, 1));
    }

    #[cfg(windows)]
    #[test]
    fn fenetre_sans_cadre_ni_croix() {
        // styles posés par winit : CAPTION | BORDER | SYSMENU | CLIPSIBLINGS | VISIBLE, puis WINDOWEDGE | TOPMOST | LAYERED
        let (style, ex) = overlay_styles(0x14C8_0000, 0x0008_0108);
        assert_eq!(style, 0x9400_0000);
        assert_eq!(ex, 0x0808_00A8);
        assert_eq!(overlay_styles(style, ex), (style, ex));
    }

    #[test]
    fn compteur_et_caster() {
        let b = WindowMode::Borderless;
        // compteur « boost » hors partie : rien (la jauge n'est pas à l'écran)
        let on = settings(json!({ "enabled": true }));
        assert_eq!(run(&on, &state(false), None, game(), b).0, IngameStatus::Hidden(HiddenReason::NothingToShow));
        // horizontal : toujours là, coin et échelle des réglages, calibrage du compteur OBS
        let mut h = settings(json!({ "enabled": true, "counterLayout": "horizontal", "position": "bottom-right", "scale": 1.4 }));
        h["overlay"]["boostX"] = json!(12);
        let (s, scene) = run(&h, &state(false), None, game(), b);
        assert!(s.is_shown());
        let (_, place) = scene.unwrap().counter.unwrap();
        assert_eq!((place.layout, place.corner, place.scale, place.boost_offset.x), (CounterLayout::Horizontal, Corner::BottomRight, 1.4, 12.0));
        // échelle bornée
        let (_, scene) = run(&settings(json!({ "enabled": true, "counterLayout": "vertical", "scale": 9 })), &state(false), None, game(), b);
        assert_eq!(scene.unwrap().counter.unwrap().1.scale, 2.5);
        // spectateur : le HUD caster remplace le compteur
        let c = view::tests::caster();
        let (s, scene) = run(&on, &state_as("spectator"), Some(&c), game(), b);
        assert!(s.is_shown());
        let scene = scene.unwrap();
        assert!(scene.counter.is_none() && scene.caster.is_some());
        // je joue (freeplay compris), ou identité pas encore sûre : le compteur, même si le flux caster suit la partie
        for id in ["ok", "pending", "unknown"] {
            let scene = run(&on, &state_as(id), Some(&c), game(), b).1.unwrap();
            assert!(scene.caster.is_none() && scene.counter.is_some(), "{id}");
        }
        assert!(run(&on, &state(true), Some(&c), game(), b).1.unwrap().caster.is_none());
        // HUD caster désactivé : retour au compteur ; tout désactivé : rien
        let (_, scene) = run(&settings(json!({ "enabled": true, "caster": false })), &state_as("spectator"), Some(&c), game(), b);
        assert!(scene.unwrap().counter.is_some());
        let off = settings(json!({ "enabled": true, "caster": false, "counter": false }));
        assert_eq!(run(&off, &state_as("spectator"), Some(&c), game(), b).0, IngameStatus::Hidden(HiddenReason::NothingToShow));
        assert!(spectating(&state_as("spectator")) && !spectating(&state_as("ok")) && !spectating(&json!({})));
    }

    #[test]
    fn animations_victoire_et_but() {
        let mut o = Overlay::new();
        let on = settings(json!({ "enabled": true }));
        let mut st = state(true);
        let scene = |st: &Value| decide(&IngameInput { state: st, caster: None, settings: &on, game: game(), mode: WindowMode::Borderless }).1;
        o.detect(scene(&st).as_ref());
        assert!(o.shared.lock().unwrap().flash.is_none());
        st["session"]["wins"] = json!(3);
        o.detect(scene(&st).as_ref());
        assert_eq!(o.shared.lock().unwrap().flash.map(|f| f.0), Some(true));
        // nouvelle session : pas d'éclat
        o.shared.lock().unwrap().flash = None;
        st["session"]["id"] = json!("s2");
        st["session"]["losses"] = json!(5);
        o.detect(scene(&st).as_ref());
        assert!(o.shared.lock().unwrap().flash.is_none());
        st["session"]["losses"] = json!(6);
        o.detect(scene(&st).as_ref());
        assert_eq!(o.shared.lock().unwrap().flash.map(|f| f.0), Some(false));

        // but déduit du score, puis précisé par l'événement caster (même départ) ; en spectateur
        st["live"]["identityState"] = json!("spectator");
        let mut c = view::tests::caster();
        let cs = |c: &Value| decide(&IngameInput { state: &st, caster: Some(c), settings: &on, game: game(), mode: WindowMode::Borderless }).1;
        o.detect(cs(&c).as_ref());
        assert!(o.shared.lock().unwrap().goal.is_none());
        c["match"]["teams"][0]["score"] = json!(2); // équipe 1 (Apex) : 1 → 2
        o.detect(cs(&c).as_ref());
        let (g, at) = o.shared.lock().unwrap().goal.clone().unwrap();
        assert_eq!((g.team, g.scorer.as_str()), (1, ""));
        let ctx = Context::default();
        o.caster_event(&ctx, &json!({ "kind": "goal", "team": 1, "scorer": "Blaze", "assister": null, "speed": 100 }), false);
        let (g, at2) = o.shared.lock().unwrap().goal.clone().unwrap();
        assert_eq!((g.scorer.as_str(), at2), ("Blaze", at));
        // animations terminées : nettoyées
        let mut sh = o.shared.lock().unwrap();
        let (_, more) = sh.anim(Instant::now() + Duration::from_secs(10));
        assert!(!more && sh.goal.is_none() && sh.flash.is_none());
    }
}
