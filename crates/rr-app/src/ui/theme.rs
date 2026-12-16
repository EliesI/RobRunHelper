//! Thème « nuit » de l'interface v2 : couleurs, polices et visuels egui.
//!
//! Tailles : le Python donnait des points Qt (1 pt = 4/3 px logiques à 96 ppp) ; egui compte en px
//! logiques, d'où les constantes `PT_*` ci-dessous.

use std::path::Path;
use std::sync::Arc;

use egui::epaint::text::{FontData, FontDefinitions};
use egui::style::ScrollStyle;
use egui::{Color32, CornerRadius, FontFamily, FontId, Stroke, TextStyle, Vec2};

/// Couleurs de l'interface (fond nuit, cartes vitrées, bleu et violet en accent).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colors {
    /// Fond de la fenêtre.
    pub bg: Color32,
    /// Cartes (translucides : les lueurs du fond transparaissent).
    pub card: Color32,
    /// Champs, boîtes de dialogue.
    pub raised: Color32,
    /// Bord des cartes.
    pub border: Color32,
    /// Bord des boutons et champs.
    pub border2: Color32,
    /// Bleu.
    pub accent: Color32,
    /// Violet (fin des dégradés).
    pub violet: Color32,
    /// Vert « prêt », objets trouvés.
    pub ready: Color32,
    /// Or (sets à 500 000 $).
    pub gold: Color32,
    pub text: Color32,
    /// Texte secondaire.
    pub soft: Color32,
    pub muted: Color32,
    /// Bleu clair des liens et boutons secondaires.
    pub link: Color32,
    pub danger: Color32,
}

pub const COLORS: Colors = Colors {
    bg: Color32::from_rgb(0x05, 0x07, 0x0e),
    card: Color32::from_rgba_unmultiplied_const(16, 22, 38, 184),
    raised: Color32::from_rgb(0x14, 0x1a, 0x2a),
    border: Color32::from_rgba_unmultiplied_const(140, 170, 255, 26),
    border2: Color32::from_rgba_unmultiplied_const(140, 170, 255, 64),
    accent: Color32::from_rgb(0x4c, 0x8d, 0xff),
    violet: Color32::from_rgb(0x8b, 0x5c, 0xf6),
    ready: Color32::from_rgb(0x34, 0xd3, 0x99),
    gold: Color32::from_rgb(0xf5, 0xb8, 0x3d),
    text: Color32::from_rgb(0xe8, 0xed, 0xf7),
    soft: Color32::from_rgb(0xc9, 0xd2, 0xe6),
    muted: Color32::from_rgb(0x8d, 0x98, 0xb3),
    link: Color32::from_rgb(0xc3, 0xd6, 0xff),
    danger: Color32::from_rgb(0xff, 0x6b, 0x6b),
};

/// Survol du bouton principal.
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0x6a, 0xa0, 0xff);

/// Taille de police en px logiques pour `pt` points Qt.
pub const fn pt(pt: f32) -> f32 {
    pt * 4.0 / 3.0
}

/// Texte courant (10 pt).
pub const PT_BODY: f32 = pt(10.0);
/// Titre (14 pt, gras).
pub const PT_TITLE: f32 = pt(14.0);
/// Compte à rebours et « PRÊT » (18 pt).
pub const PT_COUNTDOWN: f32 = pt(18.0);
/// Nom d'un poste (11 pt, demi-gras).
pub const PT_NAME: f32 = pt(11.0);
/// Journal et touche (9 pt).
pub const PT_SMALL: f32 = pt(9.0);
/// Pastille de couleur d'un poste (12 pt).
pub const PT_DOT: f32 = pt(12.0);

/// Texte courant de l'interface v2 (px logiques).
pub const PX_BODY: f32 = 14.0;
/// Petits textes, légendes.
pub const PX_SMALL: f32 = 12.5;
/// Titre d'un écran.
pub const PX_H1: f32 = 26.0;
/// Titre d'une carte (poste, set).
pub const PX_CARD: f32 = 15.5;
/// Chiffre mis en avant (« Dernier coffre »).
pub const PX_BIG: f32 = 44.0;
/// Temps au centre d'un anneau.
pub const PX_RING: f32 = 30.0;

/// Police très grasse (Segoe UI Black : logo), sinon grasse.
pub fn black() -> FontFamily {
    FontFamily::Name("black".into())
}

/// Police grasse (Segoe UI Bold), sinon la police courante.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

/// Police demi-grasse (Segoe UI Semibold), sinon grasse, sinon courante.
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Police fixe du journal (Consolas), sinon celle d'egui.
pub fn mono() -> FontFamily {
    FontFamily::Monospace
}

/// Charge `dir/file` sous le nom `name` ; vrai si la police existe.
fn load(defs: &mut FontDefinitions, dir: Option<&Path>, file: &str, name: &str) -> bool {
    let Some(bytes) = dir.and_then(|d| std::fs::read(d.join(file)).ok()) else { return false };
    defs.font_data.insert(name.into(), Arc::new(FontData::from_owned(bytes)));
    true
}

/// Polices : Segoe UI (et ses graisses) et Consolas si `system_fonts` les contient (Windows :
/// `C:\Windows\Fonts`), avec Segoe UI Symbol pour ✓ ✗ ● ; les polices d'egui servent de secours.
fn fonts(system_fonts: Option<&Path>) -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    let egui_prop = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let egui_mono = defs.families.get(&FontFamily::Monospace).cloned().unwrap_or_default();
    let regular = load(&mut defs, system_fonts, "segoeui.ttf", "segoe");
    let bold_ok = load(&mut defs, system_fonts, "segoeuib.ttf", "segoe-bold");
    let semi_ok = load(&mut defs, system_fonts, "seguisb.ttf", "segoe-semibold");
    let mono_ok = load(&mut defs, system_fonts, "consola.ttf", "consolas");
    let black_ok = load(&mut defs, system_fonts, "seguibl.ttf", "segoe-black");
    let symbol = load(&mut defs, system_fonts, "seguisym.ttf", "segoe-symbol");

    let chain = |first: &[(&str, bool)], tail: &[String]| -> Vec<String> {
        let mut v: Vec<String> = first.iter().filter(|(_, ok)| *ok).map(|(n, _)| n.to_string()).collect();
        if symbol {
            v.push("segoe-symbol".into());
        }
        v.extend(tail.iter().cloned());
        v
    };
    let prop = chain(&[("segoe", regular)], &egui_prop);
    defs.families.insert(FontFamily::Proportional, prop);
    defs.families.insert(bold(), chain(&[("segoe-bold", bold_ok), ("segoe", regular)], &egui_prop));
    defs.families.insert(
        black(),
        chain(&[("segoe-black", black_ok), ("segoe-bold", bold_ok), ("segoe", regular)], &egui_prop),
    );
    defs.families.insert(
        semibold(),
        chain(&[("segoe-semibold", semi_ok), ("segoe-bold", bold_ok), ("segoe", regular)], &egui_prop),
    );
    defs.families.insert(FontFamily::Monospace, chain(&[("consolas", mono_ok)], &egui_mono));
    defs
}

/// Applique le thème : polices, tailles et visuels sombres aux couleurs de [`COLORS`] (thèmes clair
/// et sombre d'egui identiques : l'appli ne suit pas le thème de Windows, comme le Python).
pub fn apply(ctx: &egui::Context, system_fonts: Option<&Path>) {
    ctx.set_fonts(fonts(system_fonts));
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(PX_SMALL)),
            (TextStyle::Body, FontId::proportional(PX_BODY)),
            (TextStyle::Button, FontId::proportional(PX_BODY)),
            (TextStyle::Heading, FontId::new(PT_TITLE, bold())),
            (TextStyle::Monospace, FontId::monospace(PT_SMALL)),
        ]
        .into();

        let c = COLORS;
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.override_text_color = Some(c.text);
        v.panel_fill = c.bg;
        v.window_fill = c.bg;
        v.window_stroke = Stroke::new(1.0, c.border2);
        v.window_shadow = egui::epaint::Shadow { offset: [0, 10], blur: 40, spread: 0, color: Color32::from_black_alpha(160) };
        v.window_corner_radius = CornerRadius::same(16);
        v.menu_corner_radius = CornerRadius::same(8);
        v.extreme_bg_color = c.raised;
        v.text_edit_bg_color = Some(c.raised);
        v.faint_bg_color = c.card;
        v.hyperlink_color = c.link;
        v.error_fg_color = c.danger;
        v.selection.bg_fill = c.accent;
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);

        let w = &mut v.widgets;
        w.noninteractive.bg_fill = c.card;
        w.noninteractive.weak_bg_fill = c.card;
        w.noninteractive.bg_stroke = Stroke::new(1.0, c.border);
        w.noninteractive.fg_stroke = Stroke::new(1.0, c.text);
        w.noninteractive.corner_radius = CornerRadius::same(20);
        for (wv, fill, stroke) in [
            (&mut w.inactive, c.raised, c.border2),
            (&mut w.hovered, c.raised, c.accent),
            (&mut w.active, c.border, c.accent),
            (&mut w.open, c.raised, c.border2),
        ] {
            wv.bg_fill = fill;
            wv.weak_bg_fill = fill;
            wv.bg_stroke = Stroke::new(1.0, stroke);
            wv.fg_stroke = Stroke::new(1.0, c.text);
            wv.corner_radius = CornerRadius::same(10);
            wv.expansion = 0.0;
        }

        let s = &mut style.spacing;
        s.item_spacing = Vec2::new(6.0, 6.0);
        s.button_padding = Vec2::new(14.0, 7.0);
        s.interact_size.y = 30.0;
        s.scroll = ScrollStyle {
            floating: false,
            bar_width: 8.0,
            bar_inner_margin: 2.0,
            bar_outer_margin: 0.0,
            ..ScrollStyle::solid()
        };
    });
}
