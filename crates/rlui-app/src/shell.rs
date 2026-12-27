//! Assemblage de l'application de bureau : l'interface ([`ui::App`]) plus la zone de notification, les raccourcis
//! globaux, l'instance unique, les liens `rlui://`, le démarrage avec Windows et l'overlay en jeu.
//!
//! eframe appelle [`eframe::App::logic`] avant chaque image, et aussi fenêtre cachée (dans la zone de
//! notification) dès qu'un fil demande une repeinte : les menus, raccourcis et messages des autres instances
//! sont traités là. L'overlay en jeu, lui, a besoin d'une passe complète (son viewport est déclaré à chaque
//! image de la fenêtre principale) : fenêtre cachée, on la demande seulement quand quelque chose a changé.

use crate::ui;
use eframe::egui::{self, ViewportCommand};
use rlui_app::desktop::autostart::{Autostart, Entry};
use rlui_app::desktop::hotkeys::{HotkeyAction, Hotkeys};
use rlui_app::desktop::links;
use rlui_app::desktop::single_instance::Primary;
use rlui_app::desktop::tray::{Tray, TrayEvent, TrayModel};
use rlui_app::ingame::watch::Watch;
use rlui_app::ingame::{HiddenReason, IngameInput, IngameStatus, Overlay, spectating};
use rlui_core::engine::Engine;
use rlui_core::rl_config::{self, WindowMode};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Le mode d'affichage peut changer dans le jeu sans que la taille de sa fenêtre change : relu à ce rythme.
const MODE_EVERY: Duration = Duration::from_secs(3);

/// Drapeaux partagés avec les autres fils (moteur, suivi du jeu, mise à jour).
#[derive(Clone)]
pub struct Signals {
    /// Quelque chose a changé (moteur, fenêtre du jeu) : fenêtre cachée, l'overlay en jeu est à recalculer.
    pub wake: Arc<AtomicBool>,
    /// « Redémarrer pour installer » : quitter, puis lancer l'installeur une fois le moteur arrêté.
    pub install: Arc<AtomicBool>,
    /// Statut de l'overlay en jeu (`IngameStatus::code`), lu par la page En jeu.
    pub ingame: Arc<Mutex<&'static str>>,
}

impl Default for Signals {
    fn default() -> Self {
        Signals { wake: Arc::default(), install: Arc::default(), ingame: Arc::new(Mutex::new("disabled")) }
    }
}

/// Intégrations au bureau (absentes en mode captures d'écran).
pub struct Desk {
    pub primary: Option<Primary>,
    pub tray: Option<(Tray, Receiver<TrayEvent>)>,
    pub hotkeys: Option<(Hotkeys, Receiver<HotkeyAction>)>,
    pub watch: Option<Watch>,
    /// Écrire le démarrage avec Windows dans le registre (version publiée, vraies données seulement)
    pub registry: bool,
    pub exe: String,
}

pub struct Shell {
    app: ui::App,
    engine: Engine,
    sig: Signals,
    desk: Option<Desk>,
    overlay: Overlay,
    documents: PathBuf,
    visible: bool,
    quitting: bool,
    /// Derniers réglages appliqués (raccourcis, langue du menu, démarrage avec Windows)
    hotkeys_applied: Option<Value>,
    lang: Value,
    autostart: Option<bool>,
    /// Mode d'affichage du jeu, relu quand sa fenêtre apparaît ou change de taille, puis toutes les 3 s
    mode: WindowMode,
    mode_at: Option<Instant>,
    game: Option<(bool, (i32, i32, i32, i32))>,
    /// Ligne « plein écran exclusif » déjà écrite dans le journal (une fois par lancement du jeu)
    fs_logged: bool,
    /// Démarrage caché : eframe montre toujours la fenêtre après sa première image ; elle naît donc hors de
    /// l'écran, est cachée à la deuxième image, puis recentrée la première fois qu'on la montre.
    hide_at_start: bool,
    recenter: bool,
    frames: u64,
}

impl Shell {
    pub fn new(app: ui::App, engine: Engine, sig: Signals, desk: Option<Desk>, documents: PathBuf, visible: bool) -> Shell {
        Shell {
            app,
            engine,
            sig,
            desk,
            overlay: Overlay::new(),
            documents,
            visible,
            quitting: false,
            hotkeys_applied: None,
            lang: Value::Null,
            autostart: None,
            mode: WindowMode::Unknown,
            mode_at: None,
            game: None,
            fs_logged: false,
            hide_at_start: !visible,
            recenter: !visible,
            frames: 0,
        }
    }

    /// Lien `rlui://theme/<id>` (au démarrage ou depuis une autre instance).
    pub fn open_link(&mut self, link: &str) {
        if let Some(id) = links::theme_id(link) {
            self.engine.with(|c| c.open_market_theme(&id));
            self.app.open_market(&id);
        }
    }

    fn show(&mut self, ctx: &egui::Context) {
        self.visible = true;
        self.hide_at_start = false;
        if std::mem::take(&mut self.recenter) {
            let pos = ViewportCommand::center_on_screen(ctx).unwrap_or(ViewportCommand::OuterPosition(egui::pos2(120.0, 80.0)));
            ctx.send_viewport_cmd(pos);
        }
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn quit(&mut self, ctx: &egui::Context) {
        self.quitting = true;
        if let Some((h, _)) = self.desk.as_mut().and_then(|d| d.hotkeys.as_mut()) {
            h.clear();
        }
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn action(&self, name: &str) {
        self.engine.with(|c| c.action(name, &Map::new()));
    }

    /// Menus de la zone de notification, raccourcis globaux, autres instances lancées.
    fn events(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.desk else { return };
        let mut show = false;
        let mut quit = false;
        let mut links_in = Vec::new();
        let mut actions: Vec<&'static str> = Vec::new();
        if let Some(p) = &d.primary {
            while let Ok(args) = p.rx.try_recv() {
                show = true;
                links_in.extend(links::link_in(&args));
            }
        }
        if let Some((_, rx)) = &d.tray {
            while let Ok(e) = rx.try_recv() {
                match e {
                    TrayEvent::Open => show = true,
                    TrayEvent::Quit => quit = true,
                    e => actions.extend(e.action()),
                }
            }
        }
        if let Some((_, rx)) = &d.hotkeys {
            while let Ok(a) = rx.try_recv() {
                actions.push(a.action());
            }
        }
        for a in actions {
            self.action(a);
        }
        for l in links_in {
            self.open_link(&l);
        }
        if show {
            self.show(ctx);
        }
        if quit || (self.sig.install.load(Ordering::Acquire) && !self.quitting) {
            self.quit(ctx);
        }
    }

    /// Réglages qui touchent le bureau : raccourcis, langue du menu, démarrage avec Windows, menu à jour.
    fn sync_settings(&mut self) {
        let s = &self.app.dashboard()["settings"];
        let (hk, lang) = (s["hotkeys"].clone(), s["language"].clone());
        let auto = s["app"]["startWithWindows"] == Value::Bool(true);
        let model = TrayModel::from_state(self.app.public(), s);
        let Some(d) = &mut self.desk else { return };
        if self.hotkeys_applied.as_ref() != Some(&hk) {
            if let Some((h, _)) = &mut d.hotkeys {
                let refused: Vec<Value> = h.apply(&hk).into_iter().map(Value::from).collect();
                self.engine.with(|c| {
                    if c.hotkey_errors != refused {
                        c.hotkey_errors = refused;
                        c.changed();
                    }
                });
            }
            self.hotkeys_applied = Some(hk);
        }
        if let Some((t, _)) = &mut d.tray {
            if self.lang != lang {
                t.retranslate();
                self.lang = lang;
            }
            t.update(&model);
        }
        if d.registry && self.autostart != Some(auto) {
            apply_autostart(auto, &d.exe);
            self.autostart = Some(auto);
        }
    }

    /// Overlay en jeu : à chaque passe complète de la fenêtre principale.
    fn ingame(&mut self, ctx: &egui::Context) {
        let Some(watch) = self.desk.as_ref().and_then(|d| d.watch.as_ref()) else { return };
        let game = watch.get();
        if self.game != Some((game.found, game.rect)) {
            // le jeu démarre ou change de mode d'affichage (sa fenêtre change de taille) : on relit le fichier
            if !game.found {
                self.fs_logged = false;
            }
            self.game = Some((game.found, game.rect));
            self.mode_at = None;
        }
        if game.found && self.mode_at.is_none_or(|t| t.elapsed() >= MODE_EVERY) {
            self.mode = rl_config::window_mode(&self.documents);
            self.mode_at = Some(Instant::now());
        }
        let settings = &self.app.dashboard()["settings"];
        let ig = &settings["ingame"];
        // état caster : seulement en spectateur (en partie, freeplay compris, l'overlay affiche le compteur)
        let caster = (ig["enabled"] == Value::Bool(true) && ig["caster"] != Value::Bool(false) && game.found && spectating(self.app.public())).then(|| self.engine.with(|c| c.caster_state()));
        let input = IngameInput { state: self.app.public(), caster: caster.as_ref(), settings, game, mode: self.mode };
        let status = self.overlay.show(ctx, &input);
        if status == IngameStatus::Hidden(HiddenReason::ExclusiveFullscreen) {
            // l'overlay arrive dès le passage en « Sans bordure », sans relancer le jeu ni RL-UI
            ctx.request_repaint_after(MODE_EVERY);
        }
        *self.sig.ingame.lock().unwrap_or_else(PoisonError::into_inner) = status.code();
        if status == IngameStatus::Hidden(HiddenReason::ExclusiveFullscreen) && !self.fs_logged {
            self.fs_logged = true;
            self.engine.with(|c| c.log(ui::text::n("ig.logFullscreen"), "warn"));
        }
    }

    /// Fenêtre cachée ou réduite : eframe ne fait alors que des passes `logic` (sans `ui`), or l'overlay en jeu n'est
    /// recalculé que pendant une passe complète : on la demande si quelque chose a changé et que l'overlay est activé.
    fn wake_hidden(&mut self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        if self.visible && !minimized {
            return;
        }
        // overlay pas encore calé, ou jeu en plein écran exclusif : à revoir même si rien n'a changé
        let fullscreen = self.overlay.status() == IngameStatus::Hidden(HiddenReason::ExclusiveFullscreen);
        let again = self.overlay.is_pending() || (fullscreen && self.mode_at.is_none_or(|t| t.elapsed() >= MODE_EVERY));
        if !self.sig.wake.swap(false, Ordering::AcqRel) && !again {
            return;
        }
        let has_watch = self.desk.as_ref().is_some_and(|d| d.watch.is_some());
        if has_watch && self.app.dashboard()["settings"]["ingame"]["enabled"] == Value::Bool(true) {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }
    }

    /// Fermer = cacher dans la zone de notification (réglage), sinon quitter. Traité dans `logic`, qui tourne aussi
    /// fenêtre réduite (où eframe ne fait pas de passe `ui` : la demande de fermeture y passerait sinon sans réponse).
    fn close_request(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) || self.quitting {
            return;
        }
        let to_tray = self.app.dashboard()["settings"]["app"]["minimizeToTray"] == Value::Bool(true);
        if to_tray && self.desk.as_ref().is_some_and(|d| d.tray.is_some()) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            self.visible = false;
        } else {
            self.quit(ctx);
        }
    }
}

/// Démarrage avec Windows. L'entrée d'une autre installation (la v2 sous le même nom) n'est jamais retirée :
/// seulement remplacée quand on active le démarrage.
fn apply_autostart(enabled: bool, exe: &str) {
    let a = Autostart::windows();
    match a.entry(exe) {
        Ok(Entry::Other(_) | Entry::Absent) if !enabled => {}
        Ok(_) => {
            if let Err(e) = a.set(enabled, exe) {
                eprintln!("Démarrage avec Windows : {e}");
            }
        }
        Err(e) => eprintln!("Démarrage avec Windows : {e}"),
    }
}

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.app.sync();
        self.events(ctx);
        self.sync_settings();
        self.close_request(ctx);
        self.wake_hidden(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sig.wake.store(false, Ordering::Release);
        self.frames += 1;
        if self.hide_at_start {
            if self.frames == 1 {
                ctx.request_repaint();
            } else {
                self.hide_at_start = false;
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
        }
        eframe::App::ui(&mut self.app, ui, frame);
        self.ingame(&ctx);
    }

    /// Fond transparent : eframe s'en sert pour toutes les fenêtres, dont l'overlay en jeu (la fenêtre principale
    /// peint son propre fond).
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}
