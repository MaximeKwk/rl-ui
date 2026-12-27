//! Interface native (egui) : les pages du tableau de bord de la v2, branchées en direct sur le moteur
//! (pas de HTTP). L'état est relu quand le moteur signale un changement ; les réglages modifiés partent en
//! patch strict, comme ceux des pages web.

/// Texte du dictionnaire sans HTML : `tx!("clé")` ou `tx!("clé", n = 3)`.
macro_rules! tx {
    ($key:expr) => { $crate::ui::text::t($key) };
    ($key:expr, $($name:ident = $val:expr),+ $(,)?) => {
        $crate::ui::text::tv($key, &[$((stringify!($name), rlui_core::i18n::ToVar::to_var(&$val))),+])
    };
}

mod caster;
mod diag;
mod glass;
mod help;
mod home;
mod ingame;
mod overlays;
mod settings;
mod shots;
mod stats;
mod stream;
pub mod style;
pub mod text;
mod widgets;

use eframe::egui::{self, Align, Align2, CentralPanel, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, Panel, RichText, ScrollArea, Sense, Stroke, Theme, Ui, pos2, vec2};
use rlui_core::engine::Engine;
use rlui_core::util::JsonExt;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use style::{DISPLAY_BOLD, SEMI, family, pal};
use text::n;
use tokio::runtime::Handle;
use widgets::{Dot, Icon, Pills, chip};

/// Les pages, dans l'ordre du menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Page {
    Home,
    Overlays,
    InGame,
    Stream,
    Caster,
    Stats,
    Diag,
    Settings,
    Help,
}

impl Page {
    pub const ALL: [Page; 9] = [Page::Home, Page::Overlays, Page::InGame, Page::Stream, Page::Caster, Page::Stats, Page::Diag, Page::Settings, Page::Help];

    pub fn id(self) -> &'static str {
        match self {
            Page::Home => "home",
            Page::Overlays => "overlays",
            Page::InGame => "ingame",
            Page::Stream => "stream",
            Page::Caster => "caster",
            Page::Stats => "stats",
            Page::Diag => "diag",
            Page::Settings => "settings",
            Page::Help => "help",
        }
    }

    pub fn from_id(s: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.id() == s)
    }

    /// Pages du menu en pastilles ; les autres ([`Page::TOOLS`]) sont des boutons ronds à droite.
    const MAIN: [Page; 6] = [Page::Home, Page::Overlays, Page::InGame, Page::Stream, Page::Caster, Page::Stats];
    const TOOLS: [(Page, Icon); 3] = [(Page::Diag, Icon::Pulse), (Page::Settings, Icon::Sliders), (Page::Help, Icon::Help)];

    fn label(self) -> String {
        match self {
            Page::Home => tx!("h.nav.home"),
            Page::Overlays => tx!("h.nav.stream"),
            Page::InGame => n("nav.ingame").to_owned(),
            Page::Stream => tx!("h.nav.obs"),
            Page::Caster => tx!("h.nav.caster"),
            Page::Stats => tx!("h.nav.history"),
            Page::Diag => tx!("h.nav.diag"),
            Page::Settings => tx!("h.nav.settings"),
            Page::Help => tx!("h.nav.help"),
        }
    }
}

/// Travail rendu par une tâche asynchrone, appliqué au début de l'image suivante.
type Job = Box<dyn FnOnce(&mut App) + Send>;

struct Toast {
    text: String,
    color: Color32,
    until: f64,
}

/// Demande de confirmation (suppression, nouvelle session…).
struct Confirm {
    title: String,
    body: String,
    ok: String,
    danger: bool,
    then: Box<dyn FnOnce(&mut App)>,
}

/// Où va le prochain fichier glissé sur la fenêtre (un `.zip` de thème est toujours reconnu).
#[derive(Clone, PartialEq, Eq)]
enum DropTarget {
    ThemeZip,
    Sound(String),
    /// Logo d'équipe (`logo`, `0` / `1`) ou photo de joueur (`photo`, clé du joueur).
    Caster(String, String),
}

/// Ce que l'application de bureau branche sur l'interface (zone de notification, overlay en jeu…).
#[derive(Default)]
pub struct Extras {
    /// État de l'overlay en jeu pour la page En jeu : `shown`, `disabled`, `noGame`, `fullscreen`,
    /// `minimized`, `notFocused` ou `nothing` (codes de `ingame::IngameStatus`).
    pub ingame_status: Option<Arc<dyn Fn() -> String + Send + Sync>>,
}

pub struct App {
    engine: Engine,
    rt: Handle,
    ctx: egui::Context,
    dirty: Arc<AtomicBool>,
    inbox: Arc<Mutex<Vec<Job>>>,
    /// État du tableau de bord (`dashboard_state`) et état public (`public_state`), relus à chaque changement.
    d: Value,
    p: Value,
    /// Numéro de l'état lu (les pages s'en servent pour savoir si leurs données sont à relire).
    rev: u64,
    page: Page,
    /// Réglages modifiés pas encore envoyés (glissières, couleurs : envoyés au relâchement).
    pending: BTreeMap<String, Value>,
    /// Champs de texte en cours d'édition, par chemin du réglage.
    bufs: HashMap<String, String>,
    toasts: Vec<Toast>,
    confirm: Option<Confirm>,
    drop_target: Option<DropTarget>,
    dark: Option<bool>,
    extras: Extras,
    shots: Option<shots::Shots>,
    ov: overlays::State,
    stream: stream::State,
    caster: caster::State,
    stats: stats::State,
    diag: diag::State,
    settings: settings::State,
    ingame: ingame::State,
    home: home::State,
}

/// Ouvre un dossier ou une adresse avec l'application par défaut de Windows.
pub fn open_target(target: &str) -> bool {
    std::process::Command::new("explorer").arg(target).spawn().is_ok()
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Engine, rt: Handle, dirty: Arc<AtomicBool>, extras: Extras) -> App {
        style::install_fonts(&cc.egui_ctx);
        let page = std::env::var("RLUI_PAGE").ok().and_then(|p| Page::from_id(&p)).unwrap_or(Page::Home);
        let mut app = App {
            engine,
            rt,
            ctx: cc.egui_ctx.clone(),
            dirty,
            inbox: Arc::default(),
            d: Value::Null,
            p: Value::Null,
            rev: 0,
            page,
            pending: BTreeMap::new(),
            bufs: HashMap::new(),
            toasts: Vec::new(),
            confirm: None,
            drop_target: None,
            dark: None,
            extras,
            shots: shots::Shots::from_env(),
            ov: Default::default(),
            stream: Default::default(),
            caster: Default::default(),
            stats: Default::default(),
            diag: Default::default(),
            settings: Default::default(),
            ingame: Default::default(),
            home: Default::default(),
        };
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        let (d, p) = self.engine.with(|c| (c.dashboard_state(), c.public_state()));
        self.d = d;
        self.p = p;
        self.rev += 1;
    }

    /// Relit l'état du moteur s'il a changé (aussi appelé fenêtre cachée, par la zone de notification).
    pub fn sync(&mut self) {
        if self.dirty.swap(false, Ordering::AcqRel) {
            self.refresh();
        }
    }

    /// État du tableau de bord (`dashboard_state` : réglages complets sous `settings`).
    pub fn dashboard(&self) -> &Value {
        &self.d
    }

    /// État public (le message `state` des overlays web).
    pub fn public(&self) -> &Value {
        &self.p
    }

    /// Lien `rlui://theme/<id>` : la galerie s'ouvre filtrée sur ce thème (rien n'est installé sans un clic).
    pub fn open_market(&mut self, id: &str) {
        self.page = Page::Overlays;
        self.ov.tab = overlays::Tab::Market;
        self.ov.market_query = id.to_owned();
        self.ctx.request_repaint();
    }

    // ------------------------------------------------------------ réglages

    /// Valeur d'un réglage (celle en cours de modification d'abord).
    fn s(&self, path: &str) -> &Value {
        self.pending.get(path).unwrap_or_else(|| self.d["settings"].at(path))
    }

    fn s_bool(&self, path: &str) -> bool {
        rlui_core::util::truthy(self.s(path))
    }

    fn s_str(&self, path: &str) -> String {
        match self.s(path) {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            v => v.to_string(),
        }
    }

    fn s_f64(&self, path: &str, def: f64) -> f64 {
        self.s(path).as_f64().unwrap_or(def)
    }

    /// Modifie un réglage (envoyé au moteur à la fin de l'image, bouton de la souris relâché).
    fn set(&mut self, path: &str, v: Value) {
        self.pending.insert(path.to_owned(), v);
    }

    /// Envoie les réglages modifiés en un seul patch.
    fn flush(&mut self, ctx: &egui::Context) {
        if self.pending.is_empty() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let mut patch = Map::new();
        for (path, v) in std::mem::take(&mut self.pending) {
            nest(&mut patch, &path, v);
        }
        let s = self.engine.with(|c| c.patch_settings(&Value::Object(patch)));
        self.d["settings"] = s;
    }

    // ------------------------------------------------------------ actions

    /// Action nommée du moteur (`win`, `undo`, `new-session`…).
    fn act(&mut self, name: &str) -> Value {
        self.act_with(name, Map::new())
    }

    fn act_with(&mut self, name: &str, params: Map<String, Value>) -> Value {
        let r = self.engine.with(|c| c.action(name, &params));
        self.report(&r);
        r
    }

    /// Message d'erreur d'une réponse `{ ok: false, error }`.
    fn report(&mut self, r: &Value) {
        if r.get("ok") == Some(&Value::Bool(false))
            && let Some(e) = r.get("error").and_then(Value::as_str).filter(|e| !e.is_empty())
        {
            let e = text::plain(e);
            self.toast_err(e);
        }
    }

    /// Lance une tâche asynchrone (galerie, OBS, Twitch…) ; `then` s'applique à l'interface quand elle finit.
    fn spawn<T: Send + 'static>(&self, fut: impl Future<Output = T> + Send + 'static, then: impl FnOnce(&mut App, T) + Send + 'static) {
        let inbox = self.inbox.clone();
        let ctx = self.ctx.clone();
        self.rt.spawn(async move {
            let r = fut.await;
            inbox.lock().unwrap_or_else(PoisonError::into_inner).push(Box::new(move |app: &mut App| then(app, r)));
            ctx.request_repaint();
        });
    }

    fn toast(&mut self, text: impl Into<String>) {
        let until = self.ctx.input(|i| i.time) + 2.6;
        self.toasts.push(Toast { text: text.into(), color: pal().accent, until });
    }

    fn toast_err(&mut self, text: impl Into<String>) {
        let until = self.ctx.input(|i| i.time) + 5.0;
        self.toasts.push(Toast { text: text.into(), color: pal().loss, until });
    }

    fn copy(&mut self, text: &str) {
        self.ctx.copy_text(text.to_owned());
        self.toast(n("copied"));
    }

    fn ask(&mut self, title: String, body: String, ok: String, danger: bool, then: impl FnOnce(&mut App) + 'static) {
        self.confirm = Some(Confirm { title, body, ok, danger, then: Box::new(then) });
    }

    /// Adresse d'une page du serveur local.
    fn local_url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port())
    }

    fn port(&self) -> u64 {
        self.d["port"].as_u64().unwrap_or(0)
    }

    /// Adresse d'un overlay pour OBS (avec la clé).
    fn overlay_url(&self, id: &str) -> String {
        self.engine.with(|c| c.overlay_url(id))
    }

    fn open_url(&mut self, url: &str) {
        if !open_target(url) {
            self.toast_err(n("error"));
        }
    }

    fn go(&mut self, page: Page) {
        self.page = page;
    }

    // ------------------------------------------------------------ thème, mise en page

    fn sync_theme(&mut self, ctx: &egui::Context) {
        let dark = match self.s("app.theme").as_str() {
            Some("light") => false,
            Some("dark") => true,
            _ => ctx.system_theme() != Some(Theme::Light),
        };
        if self.dark != Some(dark) {
            self.dark = Some(dark);
            style::apply(ctx, dark);
        }
    }

    /// Barre du haut : logo, menu en pastilles (centré quand il y a la place), pause et pages d'aide à droite.
    fn top_bar(&mut self, ui: &mut Ui) {
        const SIDE: f32 = 20.0;
        const ROUND: f32 = 36.0;
        let bar = ui.max_rect();
        let row = |min: f32, max: f32| egui::Rect::from_min_max(pos2(min, bar.top()), pos2(max, bar.bottom()));
        let place = |ui: &mut Ui, r: egui::Rect, layout: Layout| ui.new_child(egui::UiBuilder::new().max_rect(r).layout(layout));

        let mut left = place(ui, row(bar.left() + SIDE, bar.right()), Layout::left_to_right(Align::Center));
        brand(&mut left);
        let from = left.min_rect().right() + 16.0;

        let mut right = place(ui, row(from, bar.right() - SIDE), Layout::right_to_left(Align::Center));
        right.spacing_mut().item_spacing.x = 6.0;
        let mut go = None;
        for (page, icon) in Page::TOOLS.into_iter().rev() {
            let r = widgets::round_icon(&mut right, icon, ROUND, self.page == page, &page.label());
            if page == Page::Diag {
                let lvl = self.d.str_at("diag.level");
                if lvl == "warn" || lvl == "error" {
                    let c = if lvl == "error" { pal().loss } else { pal().ot };
                    right.painter().circle(r.rect.right_top() + vec2(-6.0, 6.0), 4.5, c, Stroke::new(1.5, pal().desk));
                }
            }
            if r.clicked() {
                go = Some(page);
            }
        }
        let paused = self.s_bool("paused");
        let (icon, label) = if paused { (Icon::Play, tx!("d.resume")) } else { (Icon::Pause, tx!("d.pause")) };
        if widgets::round_icon(&mut right, icon, ROUND, paused, &label).clicked() {
            self.act("toggle-pause");
        }
        let to = right.min_rect().left() - 16.0;

        let labels = Page::MAIN.map(Page::label);
        let mut st = Pills::NAV;
        // fenêtre étroite : des pastilles plus serrées
        while st.width(ui, &labels) > to - from && st.pad > 8.0 {
            st.pad -= 1.0;
        }
        let w = st.width(ui, &labels);
        let x = (bar.center().x - w / 2.0).min(to - w).max(from);
        let mut nav = place(ui, row(x, to.max(x + w)), Layout::left_to_right(Align::Center));
        if let Some(i) = widgets::pills(&mut nav, &st, &labels, Page::MAIN.iter().position(|p| *p == self.page)) {
            go = Some(Page::MAIN[i]);
        }
        if let Some(page) = go {
            self.go(page);
        }
    }

    /// Barre du bas : état du jeu, de la Stats API, du compte et d'OBS ; version et port à droite.
    fn status_bar(&mut self, ui: &mut Ui) {
        let p = pal();
        ui.horizontal_centered(|ui| {
            ui.add_space(20.0);
            self.chips(ui);
            let info = format!("RL-UI {} · {} · {}", self.d.str_at("version"), tx!("d.byZoxam"), tx!("d.serverPort", p = self.port()));
            let text = ui.painter().layout_no_wrap(info, FontId::proportional(11.5), p.faint);
            if ui.available_width() > text.size().x + 40.0 {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(20.0);
                    ui.label(text);
                });
            }
        });
    }

    fn chips(&mut self, ui: &mut Ui) {
        let st = &self.d["status"];
        let rl = st.str_at("rl");
        if self.s_bool("paused") {
            chip(ui, Dot::Warn, "", &tx!("d.paused"));
            ui.add_space(10.0);
        }
        let (d, v) = match rl {
            "live" => (Dot::Live, tx!("d.inMatch")),
            "running" => (Dot::Ok, tx!("d.running")),
            _ => (Dot::Off, tx!("d.closed")),
        };
        chip(ui, d, "Rocket League", &v);
        ui.add_space(10.0);
        let cfg = &st["rlConfig"];
        let api = &st["api"];
        let (d, v) = if cfg.bool_at("known") && !cfg.bool_at("enabled") {
            (Dot::Err, tx!("d.disabled"))
        } else if api.str_at("state") == "live" {
            (Dot::Live, tx!("d.live", t = if api.str_at("transport") == "tcp" { "TCP" } else { "WebSocket" }))
        } else if api.str_at("state") == "waiting" {
            (Dot::Ok, tx!("d.connected"))
        } else if rl != "closed" {
            (Dot::Warn, tx!("d.unreachableApi"))
        } else {
            (Dot::Off, tx!("d.waitingGame"))
        };
        chip(ui, d, "Stats API", &v);
        ui.add_space(10.0);
        let acc = &st["account"];
        if acc.is_object() {
            chip(ui, Dot::Ok, &tx!("d.account"), &format!("{} · {}", acc.str_at("name"), acc.str_at("platform")));
        } else {
            chip(ui, Dot::Warn, &tx!("d.account"), &tx!("d.notDetected"));
        }
        if self.s_bool("obs.enabled") {
            ui.add_space(10.0);
            let o = st.str_at("obs.state");
            let name = Some(st.str_at("obs.name")).filter(|s| !s.is_empty()).unwrap_or("OBS").to_owned();
            let (d, v) = match o {
                "connected" => (Dot::Ok, tx!("d.connected")),
                "connecting" => (Dot::Warn, tx!("d.connecting")),
                _ => (Dot::Err, tx!("d.error")),
            };
            chip(ui, d, &name, &v);
        }
        let live = &self.d["live"];
        if live.bool_at("inMatch") && live.bool_at("overtime") {
            ui.add_space(10.0);
            ui.label(RichText::new("OVERTIME").size(12.5).family(family(SEMI)).color(pal().ot));
        }
    }

    fn page_ui(&mut self, ui: &mut Ui) {
        match self.page {
            Page::Home => self.home(ui),
            Page::Overlays => self.overlays(ui),
            Page::InGame => self.ingame(ui),
            Page::Stream => self.stream(ui),
            Page::Caster => self.caster(ui),
            Page::Stats => self.stats(ui),
            Page::Diag => self.diag(ui),
            Page::Settings => self.settings(ui),
            Page::Help => self.help(ui),
        }
    }

    fn confirm_ui(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else { return };
        let (title, body, ok, danger) = (c.title.clone(), c.body.clone(), c.ok.clone(), c.danger);
        let mut choice = None;
        let modal = egui::Modal::new(Id::unique("rlui-confirm")).frame(widgets::modal_frame()).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(widgets::h3(&title));
            ui.add_space(4.0);
            if !body.is_empty() {
                ui.label(widgets::muted(&body));
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                let okr = if danger { widgets::danger(ui, &ok) } else { widgets::primary(ui, &ok) };
                if okr.clicked() {
                    choice = Some(true);
                }
                if widgets::ghost(ui, n("cancel")).clicked() {
                    choice = Some(false);
                }
            });
        });
        if modal.should_close() && choice.is_none() {
            choice = Some(false);
        }
        if let Some(yes) = choice
            && let Some(c) = self.confirm.take()
            && yes
        {
            (c.then)(self);
        }
    }

    fn toasts_ui(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        let p = pal();
        egui::Area::new(Id::unique("rlui-toasts")).anchor(Align2::RIGHT_BOTTOM, vec2(-20.0, -20.0)).interactable(false).show(ctx, |ui| {
            for t in &self.toasts {
                Frame::new().fill(p.panel).stroke(Stroke::new(1.0, style::mix(p.line2, t.color, 0.6))).corner_radius(CornerRadius::same(18)).inner_margin(Margin::symmetric(14, 9)).show(ui, |ui| {
                    ui.set_max_width(360.0);
                    ui.label(RichText::new(&t.text).size(13.0));
                });
                ui.add_space(6.0);
            }
        });
        let next = self.toasts.iter().map(|t| t.until).fold(f64::INFINITY, f64::min);
        ctx.request_repaint_after(Duration::from_secs_f64((next - now).max(0.05)));
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let jobs = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(PoisonError::into_inner));
        for job in jobs {
            job(self);
        }
        self.sync();
        self.sync_theme(&ctx);
        self.handle_drops(&ctx);
        glass::backdrop(ui.painter(), ctx.content_rect());
        Panel::top("rlui-top").exact_size(68.0).resizable(false).show_separator_line(false).frame(Frame::NONE).show(ui, |ui| self.top_bar(ui));
        Panel::bottom("rlui-status").exact_size(36.0).resizable(false).show_separator_line(false).frame(Frame::NONE).show(ui, |ui| self.status_bar(ui));
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
            ScrollArea::vertical().id_salt(self.page.id()).auto_shrink(false).show(ui, |ui| {
                ui.add_space(14.0);
                let w = ui.available_width();
                let side = ((w - 1240.0) / 2.0).clamp(24.0, 120.0);
                Frame::new().inner_margin(Margin::symmetric(side as i8, 0)).show(ui, |ui| {
                    ui.set_width((w - side * 2.0).max(300.0));
                    self.page_ui(ui);
                });
                ui.add_space(28.0);
            });
            let (window, view) = (ctx.content_rect(), ui.max_rect());
            glass::fade(ui.painter(), window, view.top(), 14.0, true);
            glass::fade(ui.painter(), window, view.bottom(), 26.0, false);
        });
        self.confirm_ui(&ctx);
        self.toasts_ui(&ctx);
        self.flush(&ctx);
        self.shots_step(&ctx);
        // « il y a 5 min » : relu de temps en temps même sans changement
        ctx.request_repaint_after(Duration::from_secs(30));
    }
}

/// Logo : le carré au coin coupé de RL-UI, en dégradé violet et citron, et « RL-UI ».
fn brand(ui: &mut Ui) {
    let p = pal();
    let (rect, _) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
    let pts = widgets::cut_rect(rect, 8.0, 10.0);
    let mut mesh = egui::Mesh::default();
    let (a, b) = (style::DARK.accent, style::DARK.win);
    let color = |q: egui::Pos2| style::mix(a, b, (((q.x - rect.left()) + (rect.bottom() - q.y)) / (rect.width() * 2.0)).powf(2.4));
    mesh.colored_vertex(rect.center(), color(rect.center()));
    for q in &pts {
        mesh.colored_vertex(*q, color(*q));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
    ui.painter().text(rect.center() + vec2(-0.5, 0.5), Align2::CENTER_CENTER, "RL", FontId::new(12.5, family(style::BOLD)), Color32::WHITE);
    ui.label(RichText::new("RL-UI").family(family(DISPLAY_BOLD)).size(17.0).color(p.text));
}

/// En-tête de page : titre, sous-titre, actions à droite.
fn page_head(ui: &mut Ui, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(widgets::h2(title));
            if !sub.is_empty() {
                ui.label(widgets::muted(sub));
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), actions);
    });
    ui.add_space(14.0);
}

/// Range `valeur` sous `chemin.pointé` dans un patch imbriqué.
fn nest(patch: &mut Map<String, Value>, path: &str, v: Value) {
    match path.split_once('.') {
        None => {
            patch.insert(path.to_owned(), v);
        }
        Some((head, rest)) => {
            let e = patch.entry(head.to_owned()).or_insert_with(|| Value::Object(Map::new()));
            if !e.is_object() {
                *e = Value::Object(Map::new());
            }
            if let Value::Object(m) = e {
                nest(m, rest, v);
            }
        }
    }
}

// ---------------------------------------------------------------- contrôles liés aux réglages

impl App {
    /// Interrupteur lié à un réglage, sur une ligne de réglage.
    fn sw(&mut self, ui: &mut Ui, path: &str, label: &str, desc: Option<&str>) -> bool {
        let mut on = self.s_bool(path);
        let changed = widgets::setting_row(ui, label, desc, 44.0, |ui| widgets::switch(ui, &mut on).changed());
        if changed {
            self.set(path, Value::Bool(on));
        }
        changed
    }

    /// Contrôle segmenté lié à un réglage texte.
    fn seg_row(&mut self, ui: &mut Ui, path: &str, label: &str, desc: Option<&str>, opts: &[(&str, String)]) {
        let cur = self.s_str(path);
        let w = opts.iter().map(|(_, l)| l.chars().count() as f32 * 7.4 + 26.0).sum::<f32>() + 8.0;
        if let Some(v) = widgets::setting_row(ui, label, desc, w, |ui| widgets::seg(ui, &cur, opts)) {
            self.set(path, Value::String(v));
        }
    }

    /// Liste déroulante liée à un réglage texte.
    fn combo_row(&mut self, ui: &mut Ui, path: &str, label: &str, desc: Option<&str>, opts: &[(String, String)]) {
        let cur = self.s_str(path);
        let shown = opts.iter().find(|(v, _)| *v == cur).map_or_else(|| cur.clone(), |(_, l)| l.clone());
        let mut pick = None;
        widgets::setting_row(ui, label, desc, 220.0, |ui| {
            egui::ComboBox::from_id_salt(path).selected_text(shown).width(210.0).truncate().show_ui(ui, |ui| {
                for (v, l) in opts {
                    if ui.selectable_label(*v == cur, l).clicked() && *v != cur {
                        pick = Some(v.clone());
                    }
                }
            });
        });
        if let Some(v) = pick {
            self.set(path, Value::String(v));
        }
    }

    /// Glissière liée à un réglage numérique (envoyé au relâchement).
    #[allow(clippy::too_many_arguments)]
    fn slider_row(&mut self, ui: &mut Ui, path: &str, label: &str, desc: Option<&str>, range: std::ops::RangeInclusive<f64>, step: f64, fmt: impl Fn(f64) -> String) {
        let mut v = self.s_f64(path, *range.start());
        let changed = widgets::setting_row(ui, label, desc, 270.0, |ui| {
            // valeur à droite dans une colonne fixe (la case du curseur egui déborde dans une ligne de droite à gauche)
            let shown = fmt(v);
            widgets::fixed_label(ui, 52.0, egui::RichText::new(shown).family(family(SEMI)).size(13.0));
            ui.add(egui::Slider::new(&mut v, range).step_by(step).show_value(false)).changed()
        });
        if changed {
            self.set(path, rlui_core::util::num_value(v));
        }
    }

    /// Champ de texte lié à un réglage (envoyé quand on quitte le champ ou avec Entrée).
    fn text_input(&mut self, ui: &mut Ui, path: &str, hint: &str, width: f32, password: bool) -> egui::Response {
        let mut buf = self.bufs.get(path).cloned().unwrap_or_else(|| self.s_str(path));
        let resp = ui.add(egui::TextEdit::singleline(&mut buf).hint_text(hint).desired_width(width).password(password).margin(vec2(8.0, 5.0)));
        if resp.lost_focus() {
            if buf != self.s_str(path) {
                self.set(path, Value::String(buf));
            }
            self.bufs.remove(path);
        } else if resp.has_focus() {
            self.bufs.insert(path.to_owned(), buf);
        }
        resp
    }

    fn text_row(&mut self, ui: &mut Ui, path: &str, label: &str, desc: Option<&str>, hint: &str) {
        widgets::setting_row(ui, label, desc, 270.0, |ui| self.text_input(ui, path, hint, 260.0, false));
    }

    /// Champ numérique entier lié à un réglage (ports, durées…), borné.
    fn int_input(&mut self, ui: &mut Ui, path: &str, min: f64, max: f64, width: f32) -> egui::Response {
        let cur = self.s_f64(path, min);
        let key = format!("#{path}");
        let mut buf = self.bufs.get(&key).cloned().unwrap_or_else(|| rlui_core::util::js_num_str(cur));
        let resp = ui.add(egui::TextEdit::singleline(&mut buf).desired_width(width).margin(vec2(8.0, 5.0)));
        if resp.lost_focus() {
            if let Ok(v) = buf.trim().replace(',', ".").parse::<f64>()
                && v.is_finite()
            {
                let v = v.clamp(min, max);
                if v != cur {
                    self.set(path, rlui_core::util::num_value(v));
                }
            }
            self.bufs.remove(&key);
        } else if resp.has_focus() {
            self.bufs.insert(key, buf);
        }
        resp
    }

    fn int_row(&mut self, ui: &mut Ui, path: &str, label: &str, desc: Option<&str>, min: f64, max: f64) {
        widgets::setting_row(ui, label, desc, 110.0, |ui| self.int_input(ui, path, min, max, 100.0));
    }

    /// Couleur `#rrggbb` liée à un réglage.
    fn color_input(&mut self, ui: &mut Ui, path: &str) {
        let cur = self.s_str(path);
        let mut c = style::parse_hex(&cur).unwrap_or(Color32::WHITE);
        if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
            self.set(path, Value::String(style::to_hex(c)));
        }
    }
}

// ---------------------------------------------------------------- fichiers glissés sur la fenêtre

impl App {
    fn handle_drops(&mut self, ctx: &egui::Context) {
        let p = pal();
        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            let screen = ctx.content_rect();
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, Id::unique("rlui-drop")));
            painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(150));
            let hint = if text::fr() { "Dépose le fichier ici" } else { "Drop the file here" };
            painter.text(screen.center(), Align2::CENTER_CENTER, hint, FontId::new(22.0, family(DISPLAY_BOLD)), p.accent);
        }
        let files = ctx.input(|i| i.raw.dropped_files.clone());
        for f in files {
            let path = f.path().to_path_buf();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let Ok(buf) = std::fs::read(&path) else {
                self.toast_err(n("error"));
                continue;
            };
            let target = if ext == "zip" { Some(DropTarget::ThemeZip) } else { self.drop_target.clone() };
            let r = match target {
                Some(DropTarget::ThemeZip) => {
                    let r = self.engine.with(|c| c.install_theme(&buf));
                    if r.truthy_at("ok") {
                        self.toast(tx!("d.themeInstalled", n = r.str_at("name")));
                    }
                    r
                }
                Some(DropTarget::Sound(ty)) => {
                    let r = self.engine.with(|c| c.save_sound(&ty, &buf, &ext));
                    if r.truthy_at("ok") {
                        self.toast(tx!("d.soundReplaced", n = tx!(&format!("type.{ty}"))));
                    }
                    r
                }
                Some(DropTarget::Caster(kind, key)) => {
                    let r = self.engine.with(|c| c.caster_image(&kind, &key, &buf, &ext));
                    if r.truthy_at("ok") {
                        self.toast(tx!(if kind == "logo" { "d.cs.logoSaved" } else { "d.cs.photoSaved" }));
                    }
                    r
                }
                None => continue,
            };
            self.report(&r);
            self.drop_target = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn patch_imbrique() {
        let mut m = Map::new();
        nest(&mut m, "overlay.showMmr", Value::Bool(false));
        nest(&mut m, "overlay.scale", Value::from(1.2));
        nest(&mut m, "paused", Value::Bool(true));
        assert_eq!(Value::Object(m), json!({ "overlay": { "showMmr": false, "scale": 1.2 }, "paused": true }));
    }
}
