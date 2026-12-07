//! Démo de l'overlay en jeu, avec un faux `state` / `caster`, pour vérifier le rendu par captures d'écran.
//!
//! Par défaut, la fenêtre de la démo sert elle-même de « faux jeu » (fond sombre et fausse jauge de boost à
//! l'endroit où le jeu dessine la sienne). `RLUI_GAME_EXE=notepad.exe` vise une autre fenêtre à la place.
//!
//! ```text
//! cargo run -p rlui-app --example ingame_demo -- [--layout boost|horizontal|vertical] [--position top-left|…]
//!     [--scale 1] [--caster] [--goal] [--ot] [--size 1280x720] [--shot capture.png]
//! ```
//! `--shot` : le faux jeu est placé hors de l'écran (rien ne s'affiche par-dessus les autres fenêtres, aucun
//! focus pris) ; l'overlay, calé sur lui, se rend en image (transparence comprise), posée sur un faux décor
//! calculé en mémoire, puis enregistrée en PNG, et la démo quitte.
//! Sans `--shot`, la démo ajoute une victoire / un but toutes les 4 s pour voir les animations.

use std::sync::OnceLock;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, ColorImage, FontId, Stroke, pos2, vec2};
use rlui_app::ingame::{self, IngameInput, Overlay, layout};
use rlui_core::rl_config::WindowMode;
use serde_json::{Value, json};

static CTX: OnceLock<egui::Context> = OnceLock::new();

struct Args {
    layout: String,
    position: String,
    scale: f64,
    caster: bool,
    goal: bool,
    ot: bool,
    size: (f32, f32),
    shot: Option<String>,
}

fn args() -> Args {
    let mut a = Args { layout: "boost".into(), position: "top-left".into(), scale: 1.0, caster: false, goal: false, ot: false, size: (1280.0, 720.0), shot: None };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--layout" => a.layout = it.next().unwrap_or_default(),
            "--position" => a.position = it.next().unwrap_or_default(),
            "--scale" => a.scale = it.next().and_then(|s| s.parse().ok()).unwrap_or(1.0),
            "--caster" => a.caster = true,
            "--goal" => a.goal = true,
            "--ot" => a.ot = true,
            "--size" => {
                if let Some((w, h)) = it.next().as_deref().and_then(|s| s.split_once('x')) {
                    a.size = (w.parse().unwrap_or(1280.0), h.parse().unwrap_or(720.0));
                }
            }
            "--shot" => a.shot = it.next(),
            _ => {}
        }
    }
    a
}

fn fake_state(wins: i64, ot: bool) -> Value {
    json!({
        "session": { "id": "demo", "wins": wins, "losses": 2, "played": wins + 2, "winRate": (wins * 100) / (wins + 2).max(1), "streak": 3,
            "otWins": 1, "otLosses": 0, "mmr": { "primary": { "current": 1175, "delta": 32, "games": 6 } } },
        "live": { "inMatch": true, "ended": false, "overtime": ot, "counted": true, "time": 47, "myTeam": 1,
            "me": { "name": "Moi", "team": 1 }, "teams": [{ "num": 0, "color": "#1873FF" }, { "num": 1, "color": "#C26418" }] },
        "status": { "paused": false }
    })
}

fn fake_caster(goals: i64) -> Value {
    let names = [["Nova", "Flick", "Kuro"], ["Blaze", "Echo", "Rift"]];
    let mut players = Vec::new();
    for (t, list) in names.iter().enumerate() {
        for (i, n) in list.iter().enumerate() {
            let k = (t * 3 + i) as i64;
            players.push(json!({ "key": format!("{t}:{n}"), "name": n, "team": t, "boost": 30 + (k * 37) % 70, "supersonic": k == 1,
                "demolished": k == 4, "score": 420 - k * 60, "goals": 2 - k % 3, "shots": 4 - k % 2, "assists": k % 2, "saves": (k + 1) % 3, "demos": k % 2 }));
        }
    }
    json!({
        "match": { "active": true, "time": 187, "overtime": false, "replay": false, "ended": false, "winner": null, "target": "0:Flick",
            "teams": [{ "num": 0, "name": "Nova Esports", "score": 2 + goals, "color": "#1873ff", "seriesWins": 2 },
                      { "num": 1, "name": "Apex Rising", "score": 1, "color": "#e2621a", "seriesWins": 1 }],
            "players": players },
        "series": { "title": "RL-UI Cup", "bestOf": 5, "need": 3, "wins": [2, 1], "game": 4 },
        "options": { "showSeries": true, "showBoosts": true, "showTarget": true, "showGoals": true, "showFeed": true, "showPostgame": true, "speedUnit": "kmh" }
    })
}

struct Demo {
    a: Args,
    watch: ingame::watch::Watch,
    overlay: Overlay,
    settings: Value,
    started: Instant,
    /// La démo est elle-même le « faux jeu »
    self_game: bool,
    wins: i64,
    goals: i64,
    last_tick: Instant,
    /// Capture demandée à l'overlay, en attente
    shot: Option<Receiver<std::sync::Arc<ColorImage>>>,
    /// Instant où le but de démonstration a été envoyé
    goal_at: Option<Instant>,
}

impl eframe::App for Demo {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.self_game {
            fake_game(ui);
        } else {
            let g = self.watch.get();
            ui.label(format!("Démo de l'overlay en jeu : cible {g:?}"));
        }
        // animations : une victoire et un but toutes les 4 s (pas pendant une capture)
        if self.a.shot.is_none() && self.last_tick.elapsed() > Duration::from_secs(4) {
            self.last_tick = Instant::now();
            self.wins += 1;
            self.goals += 1;
        }
        let mut state = fake_state(self.wins, self.a.ot);
        // HUD caster : seulement en spectateur (mon compte n'est pas parmi les joueurs)
        if self.a.caster {
            state["live"]["identityState"] = json!("spectator");
        }
        let caster = self.a.caster.then(|| fake_caster(self.goals));
        let input = IngameInput { state: &state, caster: caster.as_ref(), settings: &self.settings, game: self.watch.get(), mode: WindowMode::Borderless };
        let status = self.overlay.show(&ctx, &input);
        if self.a.goal && self.overlay.is_placed() {
            self.a.goal = false;
            self.goal_at = Some(Instant::now());
            self.overlay.caster_event(&ctx, &json!({ "kind": "goal", "team": 0, "scorer": "Nova", "assister": "Kuro", "speed": 118 }), false);
        }
        let Some(path) = self.a.shot.clone() else {
            ctx.request_repaint_after(Duration::from_millis(500));
            return;
        };
        // capture : quand l'overlay est calé depuis un moment (bandeau de but en pleine vue)
        let goal_ready = !self.a.goal && self.goal_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1));
        if self.shot.is_none() && goal_ready && status.is_shown() && self.overlay.is_placed() && self.started.elapsed() > Duration::from_secs(2) {
            let (tx, rx) = channel();
            if self.overlay.screenshot(&ctx, move |img| {
                let _ = tx.send(img);
            }) {
                self.shot = Some(rx);
            }
        }
        if let Some(img) = self.shot.as_ref().and_then(|rx| rx.try_recv().ok()) {
            match save(&img, &path) {
                Ok(()) => println!("capture : {path} ({}x{})", img.width(), img.height()),
                Err(e) => eprintln!("capture impossible : {e}"),
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.started.elapsed() > Duration::from_secs(20) {
            eprintln!("pas de capture ({})", status.code());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // le viewport de l'overlay doit être effacé en transparent (eframe utilise cette couleur pour toutes les fenêtres)
        [0.0, 0.0, 0.0, 0.0]
    }
}

const ARENA: Color32 = Color32::from_rgb(24, 38, 52);
const LINES: Color32 = Color32::from_rgb(34, 60, 74);
const GAUGE: Color32 = Color32::from_rgb(255, 127, 34);
const GAUGE_CORE: Color32 = Color32::from_rgb(20, 24, 30);

/// Faux jeu : fond d'arène et fausse jauge de boost là où le jeu dessine la sienne (repère d'alignement).
fn fake_game(ui: &mut egui::Ui) {
    let area = ui.ctx().content_rect();
    let p = ui.painter();
    p.rect_filled(area, 0.0, ARENA);
    for i in 0..12 {
        let y = area.top() + area.height() * (0.45 + i as f32 * 0.05);
        p.line_segment([pos2(area.left(), y), pos2(area.right(), y)], Stroke::new(1.0, LINES));
    }
    p.text(area.center() - vec2(0.0, area.height() * 0.2), Align2::CENTER_CENTER, "FAUX JEU (démo de l'overlay)", FontId::proportional(28.0), Color32::from_rgb(70, 100, 120));
    let k = layout::hud_scale(area);
    let c = pos2(area.right() - layout::GAUGE_RIGHT * k, area.bottom() - layout::GAUGE_BOTTOM * k);
    p.circle_filled(c, 94.0 * k, GAUGE_CORE);
    p.circle_stroke(c, 106.0 * k, Stroke::new(15.0 * k, GAUGE));
}

/// Pose l'image de l'overlay (RGBA prémultiplié) sur le même faux décor, calculé en mémoire, et l'enregistre.
fn save(img: &ColorImage, path: &str) -> Result<(), String> {
    let (w, h) = (img.width(), img.height());
    let area = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(w as f32, h as f32));
    let k = layout::hud_scale(area);
    let c = pos2(area.right() - layout::GAUGE_RIGHT * k, area.bottom() - layout::GAUGE_BOTTOM * k);
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let line = (0..12).any(|i| (y as f32 - (h as f32 * (0.45 + i as f32 * 0.05))).abs() < 0.5);
        for x in 0..w {
            let d = pos2(x as f32 + 0.5, y as f32 + 0.5).distance(c);
            let bg = if d <= 94.0 * k {
                GAUGE_CORE
            } else if (d - 106.0 * k).abs() <= 7.5 * k {
                GAUGE
            } else if line {
                LINES
            } else {
                ARENA
            };
            let s = img.pixels()[y * w + x];
            let inv = 1.0 - f32::from(s.a()) / 255.0;
            let mix = |a: u8, b: u8| (f32::from(a) + f32::from(b) * inv).round().min(255.0) as u8;
            out.extend_from_slice(&[mix(s.r(), bg.r()), mix(s.g(), bg.g()), mix(s.b(), bg.b()), 255]);
        }
    }
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut wr = enc.write_header().map_err(|e| e.to_string())?;
    wr.write_image_data(&out).map_err(|e| e.to_string())
}

fn main() -> eframe::Result {
    let a = args();
    let own = std::env::current_exe().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
    let exe = std::env::var("RLUI_GAME_EXE").unwrap_or_else(|_| own.clone());
    let self_game = exe.eq_ignore_ascii_case(&own);
    let watch = ingame::watch::start(&exe, || {
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    })
    .expect("suivi de la fenêtre du jeu");
    let mut settings = rlui_core::settings::default_settings();
    settings["ingame"] = json!({ "enabled": true, "counter": true, "caster": true, "counterLayout": a.layout, "position": a.position,
        "scale": a.scale, "onlyWhenFocused": false });
    rlui_core::i18n::set_lang("fr");
    let mut vp = egui::ViewportBuilder::default().with_title("RL-UI - démo de l'overlay (faux jeu)").with_inner_size([a.size.0, a.size.1]).with_resizable(true);
    if a.shot.is_some() {
        // capture : hors de l'écran et sans prendre le focus (l'utilisateur peut être en train de jouer)
        vp = vp.with_position([-8000.0, 0.0]).with_active(false);
    }
    let options = eframe::NativeOptions { viewport: vp, ..Default::default() };
    eframe::run_native(
        "rlui-ingame-demo",
        options,
        Box::new(move |cc| {
            let _ = CTX.set(cc.egui_ctx.clone());
            Ok(Box::new(Demo { a, watch, overlay: Overlay::new(), settings, started: Instant::now(), self_game, wins: 5, goals: 0, last_tick: Instant::now(), shot: None, goal_at: None }))
        }),
    )
}
