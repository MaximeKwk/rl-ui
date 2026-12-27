//! Captures d'écran de chaque page (développement) : `RLUI_SHOTS=<dossier>` fait défiler les pages, enregistre
//! une image BMP par page puis ferme l'application. Jamais utilisé par la version publiée.
//! `RLUI_SHOTS_DEBUG=1` en plus (build de développement seulement) : egui encadre en rouge les éléments plus larges
//! que la place restante (débordements de mise en page ; les retours à la ligne voulus sont aussi encadrés).

use super::{App, Page, overlays, settings, stats, stream};
use eframe::egui::{self, ColorImage};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Shots {
    dir: PathBuf,
    idx: usize,
    /// Images à laisser passer avant la capture (mise en page, polices).
    wait: u32,
    busy: bool,
    /// Page prête à capturer (choisie, dessinée).
    ready: Option<&'static str>,
}

impl Shots {
    pub fn from_env() -> Option<Shots> {
        let dir = std::env::var_os("RLUI_SHOTS").filter(|v| !v.is_empty()).map(PathBuf::from)?;
        std::fs::create_dir_all(&dir).ok()?;
        Some(Shots { dir, idx: 0, wait: 8, busy: false, ready: None })
    }
}

/// Prépare la capture `i` (page, onglet) ; `None` : terminé.
fn setup(app: &mut App, i: usize) -> Option<&'static str> {
    Some(match i {
        0 => {
            app.page = Page::Home;
            "01-accueil"
        }
        1 => {
            app.page = Page::Overlays;
            app.ov.tab = overlays::Tab::Counter;
            "02-overlays-compteur"
        }
        2 => {
            app.ov.tab = overlays::Tab::Alerts;
            "03-overlays-alertes"
        }
        3 => {
            app.ov.tab = overlays::Tab::More;
            "04-overlays-autres"
        }
        4 => {
            app.ov.tab = overlays::Tab::Themes;
            "05-overlays-themes"
        }
        5 => {
            app.page = Page::InGame;
            "06-en-jeu"
        }
        6 => {
            app.page = Page::Stream;
            app.stream.tab = stream::Tab::Obs;
            "07-stream-obs"
        }
        7 => {
            app.stream.tab = stream::Tab::Twitch;
            "08-stream-twitch"
        }
        8 => {
            app.page = Page::Caster;
            "09-caster"
        }
        9 => {
            app.page = Page::Stats;
            app.stats.tab = stats::Tab::Overview;
            "10-stats"
        }
        10 => {
            app.stats.tab = stats::Tab::Sessions;
            "11-stats-sessions"
        }
        11 => {
            app.stats.tab = stats::Tab::Matches;
            "12-stats-parties"
        }
        12 => {
            app.page = Page::Diag;
            "13-diagnostic"
        }
        13 => {
            app.page = Page::Settings;
            app.settings.tab = settings::Tab::General;
            "14-reglages"
        }
        14 => {
            app.settings.tab = settings::Tab::Tracking;
            "15-reglages-suivi"
        }
        15 => {
            app.settings.tab = settings::Tab::Links;
            "16-reglages-liens"
        }
        16 => {
            app.page = Page::Help;
            "17-aide"
        }
        _ => return None,
    })
}

impl App {
    pub(super) fn shots_step(&mut self, ctx: &egui::Context) {
        let Some(s) = &mut self.shots else { return };
        // `Style::debug` n'existe que dans les builds de développement d'egui
        #[cfg(debug_assertions)]
        if std::env::var_os("RLUI_SHOTS_DEBUG").is_some() {
            ctx.all_styles_mut(|st| st.debug.show_expand_width = true);
        }
        if s.busy {
            return;
        }
        if s.wait > 0 {
            s.wait -= 1;
            ctx.request_repaint();
            return;
        }
        let (idx, ready) = (s.idx, s.ready.take());
        let Some(name) = ready else {
            // choisit la page ; capturée quelques images plus tard, une fois dessinée
            let next = setup(self, idx);
            if let Some(s) = &mut self.shots {
                s.ready = next;
                s.wait = 24; // le temps que les animations finissent
            }
            if next.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint();
            return;
        };
        s.busy = true;
        let path = s.dir.join(format!("{name}.bmp"));
        let inbox = self.inbox.clone();
        let ctx2 = ctx.clone();
        ctx.request_screenshot(move |img: Arc<ColorImage>| {
            if let Err(e) = save_bmp(&path, &img) {
                eprintln!("capture {} : {e}", path.display());
            }
            inbox.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(Box::new(|app: &mut App| {
                if let Some(s) = &mut app.shots {
                    s.busy = false;
                    s.idx += 1;
                    s.wait = 1;
                }
            }));
            ctx2.request_repaint();
        });
        ctx.request_repaint();
    }
}

/// Image BMP 32 bits, de haut en bas.
fn save_bmp(path: &Path, img: &ColorImage) -> std::io::Result<()> {
    let [w, h] = img.resolution();
    let data = w * h * 4;
    let mut out = Vec::with_capacity(54 + data);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&((54 + data) as u32).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(data as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    for px in img.pixels() {
        out.extend_from_slice(&[px.b(), px.g(), px.r(), 255]);
    }
    std::fs::write(path, out)
}
