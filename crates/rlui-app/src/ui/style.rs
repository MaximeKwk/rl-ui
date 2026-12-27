//! Identité visuelle de l'application : verre translucide (« liquid glass ») posé sur un fond lumineux vert citron
//! et violet, police Onest, réglages des widgets egui. Toutes les couleurs sont ici ([`DARK`], [`LIGHT`]), les
//! surfaces en verre dans `glass.rs`.

use eframe::egui::epaint::Shadow;
use eframe::egui::epaint::text::{FontTweak, VariationCoords};
use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle, Theme, Visuals, vec2};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Couleurs du thème. `panel`, `line` et `line2` sont opaques (fenêtres, mélanges avec [`mix`]) ; `raised`, `raised2`
/// et `well` sont translucides, pour laisser passer le verre et le fond.
pub struct Pal {
    pub desk: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub raised2: Color32,
    pub well: Color32,
    pub stage: Color32,
    pub stage_grass: Color32,
    pub line: Color32,
    pub line2: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub accent_soft: Color32,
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
    /// Bouton principal et entrée active du menu : pastille blanche (sombre) ou noire (clair).
    pub solid: Color32,
    pub solid_hover: Color32,
    pub on_solid: Color32,
    /// Verre : remplissage en haut et en bas d'une surface, reflet et contour de son bord.
    pub glass_top: Color32,
    pub glass_bottom: Color32,
    pub rim: Color32,
    pub rim_low: Color32,
    pub shadow: Color32,
    /// Halos du fond : citron en haut à gauche, violet à droite et en bas.
    pub glow_lime: Color32,
    pub glow_violet: Color32,
}

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

/// Blanc translucide (prémultiplié).
const fn white(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(a, a, a, a)
}

/// Noir translucide.
const fn black(a: u8) -> Color32 {
    Color32::from_rgba_premultiplied(0, 0, 0, a)
}

pub const DARK: Pal = Pal {
    desk: hex(0x08070d),
    panel: hex(0x1a1822),
    raised: white(16),
    raised2: white(30),
    well: black(92),
    stage: hex(0x34406a),
    stage_grass: hex(0x24523a),
    line: hex(0x312e3c),
    line2: hex(0x4a4658),
    text: hex(0xf6f5fa),
    muted: hex(0xb3afc2),
    faint: hex(0x9591a6),
    accent: hex(0x7d4dff),
    accent_text: hex(0xc3adff),
    // rgba(125, 77, 255, 0.22), prémultiplié
    accent_soft: Color32::from_rgba_premultiplied(28, 17, 56, 56),
    violet: hex(0xb49aff),
    win: hex(0xc6f24e),
    on_win: hex(0x1a2300),
    loss: hex(0xff6f7d),
    on_loss: hex(0x33060b),
    ot: hex(0xffb454),
    blue: hex(0x6aa5ff),
    orange: hex(0xff9a4d),
    chart1: hex(0xc6f24e),
    chart2: hex(0x8f66ff),
    hover: white(13),
    solid: hex(0xffffff),
    solid_hover: hex(0xdfdbec),
    on_solid: hex(0x131119),
    glass_top: white(30),
    glass_bottom: white(15),
    rim: white(92),
    rim_low: white(20),
    shadow: black(70),
    glow_lime: hex(0x6c8a1c),
    glow_violet: hex(0x5a2ad0),
};

pub const LIGHT: Pal = Pal {
    desk: hex(0xf4f2fa),
    panel: hex(0xfdfcff),
    raised: Color32::from_rgba_premultiplied(3, 2, 7, 14),
    raised2: Color32::from_rgba_premultiplied(5, 4, 12, 26),
    well: Color32::from_rgba_premultiplied(3, 2, 7, 16),
    stage: hex(0x34406a),
    stage_grass: hex(0x24523a),
    line: hex(0xd9d5e6),
    line2: hex(0xbfb9d2),
    text: hex(0x17151f),
    muted: hex(0x565168),
    faint: hex(0x666079),
    accent: hex(0x6a35e8),
    accent_text: hex(0x5a26d4),
    accent_soft: Color32::from_rgba_premultiplied(15, 7, 32, 36),
    violet: hex(0x5a26d4),
    win: hex(0x47700a),
    on_win: hex(0xffffff),
    loss: hex(0xc52f40),
    on_loss: hex(0xffffff),
    ot: hex(0x935300),
    blue: hex(0x2563d9),
    orange: hex(0xb04a06),
    chart1: hex(0x5f8f12),
    chart2: hex(0x7a48f0),
    hover: Color32::from_rgba_premultiplied(1, 1, 2, 12),
    solid: hex(0x17151f),
    solid_hover: hex(0x353044),
    on_solid: hex(0xffffff),
    glass_top: white(205),
    glass_bottom: white(140),
    rim: white(255),
    rim_low: Color32::from_rgba_premultiplied(14, 11, 26, 38),
    shadow: Color32::from_rgba_premultiplied(9, 6, 20, 30),
    glow_lime: hex(0xdcf59a),
    glow_violet: hex(0xc6b2ff),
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
/// Titres : Onest moyen, en grand.
pub const DISPLAY: &str = "onest-500";
/// Chiffres et valeurs mises en avant.
pub const DISPLAY_BOLD: &str = "onest-600-num";

static ONEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/onest-latin-wght-normal.ttf"));
static ONEST_EXT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/onest-latin-ext-wght-normal.ttf"));

pub fn family(name: &str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// Polices variables : une face par graisse (axe `wght`), suivies des polices d'egui en secours (symboles, émojis).
pub fn install_fonts(ctx: &egui::Context) {
    let mut f = FontDefinitions::default();
    let face = |bytes: &'static [u8], w: f32| Arc::new(FontData::from_static(bytes).tweak(FontTweak { coords: VariationCoords::new([(b"wght", w)]), ..FontTweak::default() }));
    for (w, tag) in [(400.0, "400"), (500.0, "500"), (600.0, "600"), (700.0, "700")] {
        f.font_data.insert(format!("onest-{tag}"), face(ONEST, w));
        f.font_data.insert(format!("onest-ext-{tag}"), face(ONEST_EXT, w));
    }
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
    f.families.insert(family(DISPLAY), fam(&["onest-500", "onest-ext-500"]));
    f.families.insert(family(DISPLAY_BOLD), fam(&["onest-600", "onest-ext-600"]));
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
    v.window_stroke = Stroke::new(1.0, p.line2);
    v.window_corner_radius = CornerRadius::same(22);
    v.menu_corner_radius = CornerRadius::same(16);
    v.window_shadow = Shadow { offset: [0, 14], blur: 40, spread: 0, color: p.shadow };
    v.popup_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: p.shadow };
    v.extreme_bg_color = p.well;
    v.text_edit_bg_color = Some(p.well);
    v.faint_bg_color = p.raised;
    v.hyperlink_color = p.violet;
    v.warn_fg_color = p.ot;
    v.error_fg_color = p.loss;
    v.selection.bg_fill = if dark { hex(0x4a2f96) } else { hex(0xd9cbff) };
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.indent_has_left_vline = false;
    let w = &mut v.widgets;
    // pastille : la hauteur des contrôles est de 30 points
    let r = CornerRadius::same(15);
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = r;
    for (st, bg) in [(&mut w.inactive, p.raised), (&mut w.hovered, p.raised2), (&mut w.active, p.hover), (&mut w.open, p.raised2)] {
        st.bg_fill = bg;
        st.weak_bg_fill = bg;
        st.bg_stroke = Stroke::new(1.0, p.rim_low);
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
        (TextStyle::Heading, FontId::new(18.0, family(DISPLAY))),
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
