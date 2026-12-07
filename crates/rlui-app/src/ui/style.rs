//! Identité visuelle de la v2 : couleurs du tableau de bord (clair / sombre), polices Onest et Unbounded,
//! réglages des widgets egui.

use eframe::egui::epaint::text::{FontTweak, VariationCoords};
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, Theme, Visuals, vec2,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Couleurs du thème (mêmes valeurs que `web/dashboard/style.css`).
pub struct Pal {
    pub desk: Color32,
    pub rail: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub raised2: Color32,
    pub well: Color32,
    pub stage: Color32,
    pub line: Color32,
    pub line2: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
    pub on_accent: Color32,
    pub violet: Color32,
    pub win: Color32,
    pub on_win: Color32,
    pub loss: Color32,
    pub on_loss: Color32,
    pub ot: Color32,
    pub blue: Color32,
    pub orange: Color32,
    pub chart1: Color32,
    pub chart2: Color32,
    pub hover: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub const DARK: Pal = Pal {
    desk: hex(0x12181b),
    rail: hex(0x0e1316),
    panel: hex(0x1a2226),
    raised: hex(0x243035),
    raised2: hex(0x2c3a40),
    well: hex(0x10171a),
    stage: hex(0x0a0f11),
    line: hex(0x2a353a),
    line2: hex(0x3a474d),
    text: hex(0xe8eeef),
    muted: hex(0x97a6aa),
    faint: hex(0x7e8f94),
    accent: hex(0x2fd2c6),
    accent_hover: hex(0x55ddd3),
    accent_text: hex(0x4fddd2),
    // rgba(47, 210, 198, 0.14), prémultiplié
    accent_soft: Color32::from_rgba_premultiplied(7, 29, 28, 36),
    on_accent: hex(0x06201e),
    violet: hex(0xa996ff),
    win: hex(0x8bd95a),
    on_win: hex(0x0f2406),
    loss: hex(0xf2685f),
    on_loss: hex(0x2a0b09),
    ot: hex(0xe8a33d),
    blue: hex(0x5b9bff),
    orange: hex(0xf08a3c),
    chart1: hex(0x1aa89e),
    chart2: hex(0x9480ee),
    hover: Color32::from_rgba_premultiplied(13, 13, 13, 13),
};

pub const LIGHT: Pal = Pal {
    desk: hex(0xf2f6f6),
    rail: hex(0xe7eeee),
    panel: hex(0xffffff),
    raised: hex(0xeef3f3),
    raised2: hex(0xe1eaea),
    well: hex(0xf1f5f5),
    stage: hex(0x1b2428),
    line: hex(0xd3dedf),
    line2: hex(0xbccbcd),
    text: hex(0x152023),
    muted: hex(0x55666a),
    faint: hex(0x64757a),
    accent: hex(0x0b7f7a),
    accent_hover: hex(0x0a6e6a),
    accent_text: hex(0x0b6f6b),
    accent_soft: hex(0xd6f0ee),
    on_accent: hex(0xffffff),
    violet: hex(0x6a4be8),
    win: hex(0x357f18),
    on_win: hex(0xffffff),
    loss: hex(0xcf3a32),
    on_loss: hex(0xffffff),
    ot: hex(0x9a5b00),
    blue: hex(0x2563d9),
    orange: hex(0xb84f08),
    chart1: hex(0x0a9189),
    chart2: hex(0x6a4be8),
    hover: Color32::from_rgba_premultiplied(1, 2, 2, 13),
};

static IS_DARK: AtomicBool = AtomicBool::new(true);

/// Couleurs du thème affiché.
pub fn pal() -> &'static Pal {
    if is_dark() { &DARK } else { &LIGHT }
}

pub fn is_dark() -> bool {
    IS_DARK.load(Ordering::Relaxed)
}

// ---------------------------------------------------------------- polices

/// Onest demi-gras (libellés, boutons).
pub const SEMI: &str = "onest-600";
/// Onest gras.
pub const BOLD: &str = "onest-700";
/// Unbounded (titres, chiffres).
pub const DISPLAY: &str = "unbounded-600";
pub const DISPLAY_BOLD: &str = "unbounded-700";

static ONEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/onest-latin-wght-normal.ttf"));
static ONEST_EXT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/onest-latin-ext-wght-normal.ttf"));
static UNBOUNDED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/unbounded-latin-wght-normal.ttf"));

pub fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// Polices variables : une face par graisse (axe `wght`), suivies des polices d'egui en secours (symboles, émojis).
pub fn install_fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let face = |bytes: &'static [u8], w: f32| {
        Arc::new(FontData::from_static(bytes).tweak(FontTweak { coords: VariationCoords::new([(b"wght", w)]), ..FontTweak::default() }))
    };
    for (w, tag) in [(400.0, "400"), (600.0, "600"), (700.0, "700")] {
        f.font_data.insert(format!("onest-{tag}"), face(ONEST, w));
        f.font_data.insert(format!("onest-ext-{tag}"), face(ONEST_EXT, w));
    }
    f.font_data.insert("unb-600".into(), face(UNBOUNDED, 600.0));
    f.font_data.insert("unb-700".into(), face(UNBOUNDED, 700.0));
    // secours : Segoe UI de Windows (flèches, coches, alphabets des pseudos), puis les polices d'egui (émojis)
    let mut fallback: Vec<String> = Vec::new();
    for (name, file) in [("segoe", "segoeui.ttf"), ("segoe-sym", "seguisym.ttf")] {
        let path = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts").join(file);
        if let Ok(bytes) = std::fs::read(path) {
            f.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
            fallback.push(name.into());
        }
    }
    fallback.extend(f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    let fam = |names: &[&str]| names.iter().map(|s| (*s).to_owned()).chain(fallback.iter().cloned()).collect::<Vec<_>>();
    f.families.insert(FontFamily::Proportional, fam(&["onest-400", "onest-ext-400"]));
    f.families.insert(family(SEMI), fam(&["onest-600", "onest-ext-600"]));
    f.families.insert(family(BOLD), fam(&["onest-700", "onest-ext-700"]));
    f.families.insert(family(DISPLAY), fam(&["unb-600", "onest-600", "onest-ext-600"]));
    f.families.insert(family(DISPLAY_BOLD), fam(&["unb-700", "onest-700", "onest-ext-700"]));
    ctx.set_fonts(f);
}

// ---------------------------------------------------------------- thème egui

/// Applique le thème clair ou sombre (le même style pour les deux thèmes d'egui : c'est l'application qui choisit).
pub fn apply(ctx: &egui::Context, dark: bool) {
    IS_DARK.store(dark, Ordering::Relaxed);
    let p = pal();
    let mut v = if dark { Visuals::dark() } else { Visuals::light() };
    v.dark_mode = dark;
    v.override_text_color = Some(p.text);
    v.panel_fill = p.desk;
    v.window_fill = p.panel;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = p.well;
    v.text_edit_bg_color = Some(p.well);
    v.faint_bg_color = p.raised;
    v.hyperlink_color = p.violet;
    v.warn_fg_color = p.ot;
    v.error_fg_color = p.loss;
    v.selection.bg_fill = if dark { hex(0x1d4a47) } else { p.accent_soft };
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.indent_has_left_vline = false;
    let w = &mut v.widgets;
    let r = CornerRadius::same(10);
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;
    for (st, bg) in [(&mut w.inactive, p.raised), (&mut w.hovered, p.raised2), (&mut w.active, p.well), (&mut w.open, p.raised2)] {
        st.bg_fill = bg;
        st.weak_bg_fill = bg;
        st.bg_stroke = Stroke::new(1.0, p.line2);
        st.fg_stroke = Stroke::new(1.0, p.text);
        st.corner_radius = r;
        st.expansion = 0.0;
    }
    w.hovered.fg_stroke = Stroke::new(1.5, p.text);

    let mut style = (*ctx.style_of(if dark { Theme::Dark } else { Theme::Light })).clone();
    style.visuals = v;
    style.text_styles = [
        (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.0, family(SEMI))),
        (TextStyle::Heading, FontId::new(17.0, family(DISPLAY))),
        (TextStyle::Monospace, FontId::new(12.5, FontFamily::Monospace)),
    ]
    .into();
    let s = &mut style.spacing;
    s.item_spacing = vec2(8.0, 8.0);
    s.button_padding = vec2(14.0, 7.0);
    s.interact_size = vec2(36.0, 30.0);
    s.window_margin = Margin::same(18);
    s.menu_margin = Margin::same(8);
    s.combo_width = 180.0;
    s.text_edit_width = 260.0;
    s.slider_width = 200.0;
    s.scroll.bar_width = 8.0;
    s.scroll.floating = true;
    style.interaction.selectable_labels = false;
    style.animation_time = 0.12;
    ctx.set_style_of(Theme::Dark, style.clone());
    ctx.set_style_of(Theme::Light, style);
}

/// Mélange de deux couleurs (`t` = part de `b`).
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

/// Couleur `#rrggbb` (réglages des overlays) ; invalide : `None`.
pub fn parse_hex(s: &str) -> Option<Color32> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(h, 16).ok().map(hex)
}

pub fn to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}
