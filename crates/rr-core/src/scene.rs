//! Scène de l'overlay : la liste des formes à dessiner (cadres, pastilles, panneau des sets), sans
//! rien dessiner (le rendu est fait par `rr-win`). Portage de `overlay.paintEvent`, `_paint_discard`
//! et `_paint_panel`.
//!
//! Unités : pixels physiques de l'écran. `s` est l'échelle DPI (`dpi / 96`) : le Python dessinait en
//! pixels logiques de Qt, donc toutes ses tailles (retraits, traits, pastilles, panneau, polices)
//! sont multipliées par `s` ; les rects des objets, déjà en pixels physiques, ne le sont pas.

use rr_vision::Catalog;

use crate::annotate::{fmt_money, panel_x, Shown, Tint};

/// Couleur RVBA (alpha 255 = opaque).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

/// Couleurs vives des cadres (ressortent sur les fonds de rareté) : caisse à 500 000 $…
pub const GOLD: Rgba = Rgba(0xFF, 0xD2, 0x3F, 255);
/// …à 150 000 $…
pub const BLUE: Rgba = Rgba(0x47, 0xB8, 0xFF, 255);
/// …à 50 000 $.
pub const GREEN: Rgba = Rgba(0x6D, 0xFF, 0x7E, 255);
/// Mode inverse : objets qui ne servent à aucun set.
pub const DISCARD: Rgba = Rgba(0xFF, 0x4D, 0x4D, 255);
/// Style « Cadre » : contour sombre sous le trait (`OUTLINE_ALPHA` 170)…
pub const OUTLINE: Rgba = Rgba(0, 0, 0, 170);
/// …trait coloré de 2 px presque opaque…
pub const FRAME_PX: f32 = 2.0;
pub const FRAME_ALPHA: u8 = 235;
/// …et texte de la pastille du numéro de set.
pub const BADGE_TEXT: Rgba = Rgba(20, 20, 20, 255);
/// Fond du panneau des sets (`PANEL_ALPHA` 150).
pub const PANEL_BG: Rgba = Rgba(14, 16, 20, 150);
pub const WHITE: Rgba = Rgba(255, 255, 255, 255);
/// Côté des icônes du panneau.
pub const ICON_PX: f32 = 24.0;
/// Opacité du trait du liseré fin.
pub const LISERE_ALPHA: u8 = 180;
/// Lueur intérieure du liseré : (retrait du milieu du trait de 2 px, opacité).
const LISERE_GLOW: [(f32, u8); 3] = [(4.0, 60), (6.0, 35), (8.0, 15)];
/// Halo intérieur : traits de 2 px du bord vers le centre, de plus en plus transparents.
const HALO: [(f32, u8); 7] = [(1.0, 150), (3.0, 110), (5.0, 77), (7.0, 49), (9.0, 27), (11.0, 12), (13.0, 4)];
/// Cercle sombre autour du point (lisible sur tous les fonds).
pub const POINT_RING: Rgba = Rgba(0, 0, 0, 190);
/// Rayon des angles des cadres.
const RADIUS: f32 = 6.0;

/// Façon de marquer un objet à garder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FrameStyle {
    /// Trait de 1 px semi-transparent et lueur intérieure légère.
    #[default]
    Lisere,
    /// Aucun trait : la case s'éclaire de la couleur du set depuis ses bords.
    Halo,
    /// Un point de 9 px dans le coin haut gauche.
    Point,
    /// Le marquage d'origine : cadre complet sur contour sombre, numéro du set en haut à droite.
    Cadre,
}

impl FrameStyle {
    pub const ALL: [FrameStyle; 4] = [FrameStyle::Cadre, FrameStyle::Lisere, FrameStyle::Halo, FrameStyle::Point];

    /// Nom dans `settings.json`.
    pub fn key(self) -> &'static str {
        match self {
            FrameStyle::Lisere => "lisere",
            FrameStyle::Halo => "halo",
            FrameStyle::Point => "point",
            FrameStyle::Cadre => "cadre",
        }
    }

    pub fn from_key(k: &str) -> Option<FrameStyle> {
        FrameStyle::ALL.into_iter().find(|s| s.key() == k)
    }

    /// Nom montré à l'utilisateur.
    pub fn label(self) -> &'static str {
        match self {
            FrameStyle::Lisere => "Liseré fin",
            FrameStyle::Halo => "Halo intérieur",
            FrameStyle::Point => "Point",
            FrameStyle::Cadre => "Cadre",
        }
    }

    /// Nom court (boutons de choix).
    pub fn short(self) -> &'static str {
        match self {
            FrameStyle::Lisere => "Liseré",
            FrameStyle::Halo => "Halo",
            FrameStyle::Point => "Point",
            FrameStyle::Cadre => "Cadre",
        }
    }
}

/// Ce que l'utilisateur a choisi d'afficher.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewOpts {
    /// Overlay actif (sinon : rien).
    pub enabled: bool,
    /// Panneau des sets trouvés.
    pub show_panel: bool,
    /// Mode inverse : seulement les objets à jeter, en rouge.
    pub inverse: bool,
    /// Façon de marquer les objets.
    pub style: FrameStyle,
}

/// Une forme à dessiner. Rects `[x, y, w, h]` en pixels physiques.
#[derive(Debug, Clone, PartialEq)]
pub enum Prim {
    /// Rectangle arrondi, rempli et/ou tracé (trait de `stroke.1` px centré sur le bord, comme Qt).
    RoundRect {
        rect: [f32; 4],
        radius: f32,
        fill: Option<Rgba>,
        stroke: Option<(Rgba, f32)>,
    },
    /// Texte sur une ligne (Segoe UI), de hauteur de police `px` ; `center` : centré dans `rect`,
    /// sinon aligné à gauche et centré verticalement.
    Text {
        rect: [f32; 4],
        text: String,
        px: f32,
        bold: bool,
        color: Rgba,
        center: bool,
    },
    /// Icône de l'objet, réduite pour tenir dans `rect` (proportions gardées, calée en haut à
    /// gauche comme `QPixmap.scaled(KeepAspectRatio)`), avec cette opacité.
    Icon {
        item_id: String,
        rect: [f32; 4],
        opacity: f32,
    },
}

/// Taille en pixels physiques d'une police de `pt` points.
fn pt(pt: f32, s: f32) -> f32 {
    pt * 96.0 / 72.0 * s
}

fn color_of(t: Tint) -> Rgba {
    match t {
        Tint::Gold => GOLD,
        Tint::Blue => BLUE,
        Tint::Green => GREEN,
    }
}

fn with_alpha(c: Rgba, a: u8) -> Rgba {
    Rgba(c.0, c.1, c.2, a)
}

/// Trait arrondi de `w` px centré à `inset` px à l'intérieur de `r`.
fn ring(out: &mut Vec<Prim>, r: [i32; 4], inset: f32, w: f32, col: Rgba, s: f32) {
    let i = inset * s;
    out.push(Prim::RoundRect {
        rect: [r[0] as f32 + i, r[1] as f32 + i, r[2] as f32 - 2.0 * i, r[3] as f32 - 2.0 * i],
        radius: RADIUS * s,
        fill: None,
        stroke: Some((col, w * s)),
    });
}

/// Disque de diamètre `d` px dont le coin haut gauche est à `at` px du coin de `r`.
fn disc(out: &mut Vec<Prim>, r: [i32; 4], at: f32, d: f32, col: Rgba, s: f32) {
    out.push(Prim::RoundRect {
        rect: [r[0] as f32 + at * s, r[1] as f32 + at * s, d * s, d * s],
        radius: d / 2.0 * s,
        fill: Some(col),
        stroke: None,
    });
}

/// Marque de l'objet `r` (case ou groupe de cases) dans le style choisi, toujours à l'intérieur.
fn frame(out: &mut Vec<Prim>, r: [i32; 4], col: Rgba, style: FrameStyle, s: f32) {
    match style {
        FrameStyle::Lisere => {
            ring(out, r, 2.5, 1.0, with_alpha(col, LISERE_ALPHA), s);
            for (inset, a) in LISERE_GLOW {
                ring(out, r, inset, 2.0, with_alpha(col, a), s);
            }
        }
        FrameStyle::Halo => {
            for (inset, a) in HALO {
                ring(out, r, inset, 2.0, with_alpha(col, a), s);
            }
        }
        FrameStyle::Point => {
            disc(out, r, 4.5, 12.0, POINT_RING, s);
            disc(out, r, 6.0, 9.0, col, s);
        }
        FrameStyle::Cadre => {
            // en retrait de 3 (rayon 5) : contour sombre puis couleur, visible même sur un fond de
            // la même couleur
            let rect = [
                r[0] as f32 + 3.0 * s,
                r[1] as f32 + 3.0 * s,
                r[2] as f32 - 6.0 * s,
                r[3] as f32 - 6.0 * s,
            ];
            for stroke in [(OUTLINE, (FRAME_PX + 2.0) * s), (with_alpha(col, FRAME_ALPHA), FRAME_PX * s)] {
                out.push(Prim::RoundRect { rect, radius: 5.0 * s, fill: None, stroke: Some(stroke) });
            }
        }
    }
}

/// Pastille du numéro de set (style « Cadre »), dans le coin haut droit.
fn badge(out: &mut Vec<Prim>, r: [i32; 4], set_ids: &[u32], col: Rgba, s: f32) {
    let label = set_ids.iter().map(u32::to_string).collect::<Vec<_>>().join("/");
    let bw = (6.0 + 6.0 * label.chars().count() as f32) * s;
    let rect = [(r[0] + r[2]) as f32 - bw - 5.0 * s, r[1] as f32 + 5.0 * s, bw, 12.0 * s];
    out.push(Prim::RoundRect { rect, radius: 6.0 * s, fill: Some(with_alpha(col, FRAME_ALPHA)), stroke: None });
    out.push(Prim::Text { rect, text: label, px: pt(7.0, s), bold: true, color: BADGE_TEXT, center: true });
}

/// Formes à dessiner pour `shown` sur un écran `screen` (largeur, hauteur en pixels physiques) à
/// l'échelle DPI `s`.
pub fn scene(
    shown: &Shown,
    opts: &ViewOpts,
    screen: (i32, i32),
    s: f32,
    cat: &Catalog,
) -> Vec<Prim> {
    let mut out = Vec::new();
    if !opts.enabled {
        return out;
    }
    if opts.inverse {
        for &r in &shown.discard {
            frame(&mut out, r, DISCARD, opts.style, s);
        }
        return out;
    }
    for a in &shown.annotations {
        let col = color_of(a.tint);
        frame(&mut out, a.rect, col, opts.style, s);
        if opts.style == FrameStyle::Cadre {
            badge(&mut out, a.rect, &a.set_ids, col, s);
        }
    }
    if opts.show_panel {
        panel(&mut out, shown, screen, s, cat);
    }
    out
}

/// Panneau compact (`_paint_panel`) : pour chaque set, une ligne de titre puis ses icônes en ligne
/// (pleine opacité = présent à l'écran). Mise en page calculée en pixels logiques entiers comme Qt,
/// puis multipliée par `s`.
fn panel(out: &mut Vec<Prim>, shown: &Shown, screen: (i32, i32), s: f32, cat: &Catalog) {
    if shown.panel.is_empty() {
        return;
    }
    const PAD: i32 = 10;
    const HEAD_H: i32 = 20;
    const ICON: i32 = ICON_PX as i32;
    const ICON_ROW: i32 = ICON + 16;
    const BLOCK: i32 = HEAD_H + ICON_ROW + 6;
    const STEP: i32 = ICON + 30;
    const WIDTH: i32 = 2 * PAD + if 4 * STEP > 210 { 4 * STEP } else { 210 };
    let (lw, lh) = (
        (screen.0 as f32 / s).floor() as i32,
        (screen.1 as f32 / s).floor() as i32,
    );
    let n = shown.panel.len() as i32;
    let per_col = ((lh - 40 - 2 * PAD).div_euclid(BLOCK)).max(1);
    let cols = (n + per_col - 1) / per_col;
    let total_w = cols * WIDTH;
    let left = if shown.grid_left.is_finite() {
        shown.grid_left / s
    } else {
        lw as f32
    };
    let x0 = panel_x(left, total_w, lw, shown.grids_right / s);
    let rows = per_col.min(n);
    let height = 2 * PAD + rows * BLOCK;
    let y0 = (lh - height).div_euclid(2).max(10);
    let px = |v: i32| v as f32 * s;
    out.push(Prim::RoundRect {
        rect: [px(x0), px(y0), px(total_w), px(height)],
        radius: 8.0 * s,
        fill: Some(PANEL_BG),
        stroke: None,
    });
    for (k, e) in shown.panel.iter().enumerate() {
        let k = k as i32;
        let cx = x0 + (k / per_col) * WIDTH + PAD;
        let y = y0 + PAD + (k % per_col) * BLOCK;
        out.push(Prim::Text {
            rect: [px(cx), px(y), px(WIDTH - 2 * PAD), px(HEAD_H)],
            text: format!("Set n° {} — {}", e.set_id, fmt_money(e.crate_value)),
            px: pt(9.0, s),
            bold: true,
            color: color_of(crate::annotate::tint_for(e.crate_value)),
            center: false,
        });
        let set = cat.collection(e.set_id);
        let mut ix = cx;
        for id in &e.item_ids {
            out.push(Prim::Icon {
                item_id: id.clone(),
                rect: [px(ix), px(y + HEAD_H + 2), px(ICON), px(ICON)],
                opacity: if e.found_ids.contains(id) { 1.0 } else { 0.35 },
            });
            let qty = set
                .and_then(|c| {
                    let i = c.items.iter().position(|x| x == id)?;
                    c.quantities.get(i).copied()
                })
                .unwrap_or(1);
            if qty > 1 {
                // ligne de base du Python au bas de l'icône : boîte de 16 centrée 5 px plus haut
                out.push(Prim::Text {
                    rect: [
                        px(ix + ICON + 1),
                        px(y + HEAD_H + ICON - 13),
                        px(STEP - ICON - 2),
                        px(16),
                    ],
                    text: format!("×{qty}"),
                    px: pt(8.0, s),
                    bold: true,
                    color: WHITE,
                    center: false,
                });
            }
            ix += STEP;
        }
    }
}
