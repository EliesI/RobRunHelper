//! Widgets de l'interface v2 : fond lumineux, cartes vitrées, interrupteur, pastilles, boutons,
//! anneaux de progression, icônes et logo.

use egui::epaint::{Mesh, Shadow, Vertex, WHITE_UV};
use egui::text::LayoutJob;
use egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontFamily, FontId, Frame, Margin, Painter, Pos2,
    Rect, Response, Sense, Stroke, StrokeKind, TextFormat, Ui, Vec2,
};

use rr_core::scene::FrameStyle;

use super::theme::{self, ACCENT_HOVER, COLORS, PX_BODY, PX_SMALL};

/// Mélange de `a` vers `b` (`t` borné à 0..1), alpha compris.
pub fn lerp(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 0.0 };
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgba_premultiplied(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()), m(a.a(), b.a()))
}

/// `c` avec l'opacité `a` (0..255).
pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Points d'un rectangle arrondi convexe (sens horaire), `segs` segments par coin.
fn rounded_points(r: Rect, radius: f32, segs: usize) -> Vec<Pos2> {
    let rad = radius.min(r.width() / 2.0).min(r.height() / 2.0).max(0.0);
    let corners = [
        (Pos2::new(r.right() - rad, r.top() + rad), -90.0f32),
        (Pos2::new(r.right() - rad, r.bottom() - rad), 0.0),
        (Pos2::new(r.left() + rad, r.bottom() - rad), 90.0),
        (Pos2::new(r.left() + rad, r.top() + rad), 180.0),
    ];
    let mut pts = Vec::with_capacity(4 * (segs + 1));
    for (c, start) in corners {
        for i in 0..=segs {
            let a = (start + 90.0 * i as f32 / segs as f32).to_radians();
            pts.push(Pos2::new(c.x + rad * a.cos(), c.y + rad * a.sin()));
        }
    }
    pts
}

/// Rectangle arrondi en dégradé diagonal, de `a` (haut gauche) à `b` (bas droite).
pub fn gradient_rect(p: &Painter, r: Rect, radius: f32, a: Color32, b: Color32) {
    if r.width() < 0.5 || r.height() < 0.5 {
        return;
    }
    let color_at = |q: Pos2| {
        let t = ((q.x - r.left()) / r.width() + (q.y - r.top()) / r.height()) / 2.0;
        lerp(a, b, t)
    };
    let pts = rounded_points(r, radius, 8);
    let mut mesh = Mesh::default();
    let c = r.center();
    mesh.vertices.push(Vertex { pos: c, uv: WHITE_UV, color: color_at(c) });
    for q in &pts {
        mesh.vertices.push(Vertex { pos: *q, uv: WHITE_UV, color: color_at(*q) });
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    p.add(mesh);
}

/// Lueur douce : ellipse de rayons `radii` autour de `center`, couleur `c` d'opacité `a` au centre,
/// nulle au bord.
pub fn glow(p: &Painter, center: Pos2, radii: Vec2, c: Color32, a: u8) {
    const STEPS: usize = 48;
    // (rayon relatif, opacité relative) : décroissance douce
    const RINGS: [(f32, f32); 5] = [(0.0, 1.0), (0.3, 0.8), (0.55, 0.45), (0.8, 0.14), (1.0, 0.0)];
    let mut mesh = Mesh::default();
    for (k, &(rr, aa)) in RINGS.iter().enumerate() {
        let col = alpha(c, (f32::from(a) * aa).round() as u8);
        if k == 0 {
            mesh.vertices.push(Vertex { pos: center, uv: WHITE_UV, color: col });
            continue;
        }
        for i in 0..STEPS {
            let t = std::f32::consts::TAU * i as f32 / STEPS as f32;
            let pos = center + Vec2::new(radii.x * rr * t.cos(), radii.y * rr * t.sin());
            mesh.vertices.push(Vertex { pos, uv: WHITE_UV, color: col });
        }
    }
    let s = STEPS as u32;
    for i in 0..s {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % s);
    }
    for ring in 1..(RINGS.len() as u32 - 1) {
        let (a0, a1) = (1 + (ring - 1) * s, 1 + ring * s);
        for i in 0..s {
            let j = (i + 1) % s;
            mesh.add_triangle(a0 + i, a1 + i, a1 + j);
            mesh.add_triangle(a0 + i, a1 + j, a0 + j);
        }
    }
    p.add(mesh);
}

/// Fond de la fenêtre : nuit, lueur bleue en haut, lueur orange en bas à droite.
pub fn background(p: &Painter, r: Rect) {
    p.rect_filled(r, CornerRadius::ZERO, COLORS.bg);
    glow(p, Pos2::new(r.left() + r.width() * 0.7, r.top() - 60.0), Vec2::new(620.0, 460.0), Color32::from_rgb(64, 118, 255), 52);
    glow(p, r.right_bottom(), Vec2::new(560.0, 420.0), Color32::from_rgb(234, 108, 40), 58);
}

/// Carte vitrée : fond translucide, bord bleuté, rayon 20.
pub fn card() -> Frame {
    Frame::new()
        .fill(COLORS.card)
        .stroke(Stroke::new(1.0, COLORS.border))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(20))
}

/// Carte teintée et lumineuse (poste prêt : vert ; set complet : or).
pub fn card_lit(c: Color32) -> Frame {
    Frame::new()
        .fill(alpha(lerp(Color32::from_rgb(12, 16, 28), c, 0.16), 200))
        .stroke(Stroke::new(1.0, alpha(c, 120)))
        .shadow(Shadow { offset: [0, 0], blur: 30, spread: 0, color: alpha(c, 30) })
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::same(20))
}

/// Carte sombre du journal et des notes.
pub fn card_deep() -> Frame {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(10, 14, 26, 205))
        .stroke(Stroke::new(1.0, Color32::from_rgba_unmultiplied(140, 170, 255, 20)))
        .corner_radius(CornerRadius::same(20))
        .inner_margin(Margin::symmetric(20, 16))
}

/// Petit titre grisé en tête de carte.
pub fn label(ui: &mut Ui, text: &str) -> Response {
    ui.label(egui::RichText::new(text).size(PX_SMALL + 0.5).color(COLORS.muted))
}

/// Interrupteur arrondi 44x24 : dégradé bleu → violet lumineux quand il est actif. Un clic inverse
/// `on` et marque la réponse `changed`.
pub fn toggle_switch(ui: &mut Ui, on: &mut bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(44.0, 24.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if *on {
            p.add(Shadow { offset: [0, 0], blur: 14, spread: 0, color: alpha(COLORS.accent, 90) }.as_shape(rect, CornerRadius::same(12)));
            gradient_rect(p, rect, 12.0, COLORS.accent, COLORS.violet);
        } else {
            p.rect_filled(rect, CornerRadius::same(12), Color32::from_white_alpha(26));
        }
        let knob = 18.0;
        let x = if *on { rect.right() - knob - 3.0 } else { rect.left() + 3.0 };
        let c = Pos2::new(x + knob / 2.0, rect.center().y);
        p.circle_filled(c, knob / 2.0, if *on { Color32::WHITE } else { COLORS.muted });
    }
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Texte d'une pastille : « {label} ×{n} » à partir de 2 exemplaires.
pub fn chip_text(label: &str, count: u32) -> String {
    if count >= 2 {
        format!("{label} ×{count}")
    } else {
        label.to_string()
    }
}

/// Pastille d'amélioration : verte quand au moins un exemplaire est posé. Un clic rend le compte
/// suivant (0 → 1 → … → `max` → 0).
pub fn chip(ui: &mut Ui, label: &str, count: u32, max: u32) -> Option<u32> {
    let count = count.min(max);
    let on = count > 0;
    let color = if on { Color32::from_rgb(0x6e, 0xe7, 0xb7) } else { Color32::from_rgb(0xae, 0xb8, 0xcf) };
    let font = FontId::proportional(PX_SMALL);
    let galley = ui.painter().layout_no_wrap(chip_text(label, count), font.clone(), color);
    let h = ui.ctx().fonts_mut(|f| f.row_height(&font)) + 10.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 22.0, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let r = rect.shrink(0.5);
        let radius = CornerRadius::from(r.height() / 2.0);
        if on {
            p.rect_filled(r, radius, alpha(COLORS.ready, 30));
        }
        let stroke = if on { alpha(COLORS.ready, 150) } else { Color32::from_white_alpha(32) };
        p.rect_stroke(r, radius, Stroke::new(1.0, stroke), StrokeKind::Inside);
        p.galley(r.center() - galley.size() / 2.0, galley, color);
    }
    let resp = resp
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(format!("{label} : {count} / {max} — cliquer pour changer"));
    resp.clicked().then(|| (count + 1) % (max + 1))
}

/// Choix d'un style de cadre : une pastille par style avec un petit aperçu du marquage, celle
/// choisie en bleu. Rend le style cliqué.
pub fn frame_style_picker(ui: &mut Ui, current: FrameStyle) -> Option<FrameStyle> {
    let mut picked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for st in FrameStyle::ALL {
            let on = st == current;
            let font = FontId::proportional(PX_SMALL);
            let color = if on { COLORS.text } else { Color32::from_rgb(0xae, 0xb8, 0xcf) };
            let galley = ui.painter().layout_no_wrap(st.short().to_string(), font.clone(), color);
            let h = ui.ctx().fonts_mut(|f| f.row_height(&font)) + 12.0;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 44.0, h), Sense::click());
            if ui.is_rect_visible(rect) {
                let p = ui.painter();
                let r = rect.shrink(0.5);
                let radius = CornerRadius::from(r.height() / 2.0);
                if on {
                    p.rect_filled(r, radius, alpha(COLORS.accent, 40));
                }
                let stroke = if on { alpha(COLORS.accent, 170) } else { Color32::from_white_alpha(32) };
                p.rect_stroke(r, radius, Stroke::new(1.0, stroke), StrokeKind::Inside);
                // aperçu : une case de 14 px marquée dans ce style, en or
                let gold = Color32::from_rgb(0xff, 0xd2, 0x3f);
                let cell = Rect::from_center_size(Pos2::new(r.left() + 19.0, r.center().y), Vec2::splat(14.0));
                p.rect_filled(cell, CornerRadius::same(3), Color32::from_rgb(0x2a, 0x30, 0x40));
                match st {
                    FrameStyle::Lisere => {
                        p.rect_stroke(cell.shrink(1.0), CornerRadius::same(3), Stroke::new(1.0, gold), StrokeKind::Inside);
                    }
                    FrameStyle::Halo => {
                        for (k, a) in [(0.0, 150u8), (1.5, 80), (3.0, 30)] {
                            p.rect_stroke(cell.shrink(k), CornerRadius::same(3), Stroke::new(1.5, alpha(gold, a)), StrokeKind::Inside);
                        }
                    }
                    FrameStyle::Point => {
                        p.circle_filled(cell.left_top() + Vec2::splat(4.0), 2.5, gold);
                    }
                    FrameStyle::Cadre => {
                        p.rect_stroke(cell.shrink(0.5), CornerRadius::same(3), Stroke::new(1.0, Color32::from_black_alpha(200)), StrokeKind::Inside);
                        p.rect_stroke(cell.shrink(1.5), CornerRadius::same(2), Stroke::new(1.5, gold), StrokeKind::Inside);
                        p.circle_filled(cell.right_top() + Vec2::new(-4.0, 4.0), 2.0, gold);
                    }
                }
                p.galley(Pos2::new(r.left() + 32.0, r.center().y - galley.size().y / 2.0), galley, color);
            }
            if resp.on_hover_cursor(CursorIcon::PointingHand).clicked() && !on {
                picked = Some(st);
            }
        }
    });
    picked
}

/// Aspect d'un bouton.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Bleu discret (actions secondaires).
    Normal,
    /// Dégradé bleu → violet, texte blanc demi-gras.
    Primary,
    /// Neutre gris (Réinitialiser, Durées).
    Quiet,
    /// Discret : texte `muted`, rouge au survol.
    Ghost,
}

/// Bouton du thème : rayon 12, hauteur de ligne + 16 px.
pub fn button_of(ui: &mut Ui, text: &str, kind: Kind) -> Response {
    button_sized(ui, text, kind, None)
}

/// [`button_of`] de taille imposée (`None` : taille du texte).
pub fn button_sized(ui: &mut Ui, text: &str, kind: Kind, size: Option<Vec2>) -> Response {
    let family = if kind == Kind::Ghost { FontFamily::Proportional } else { theme::semibold() };
    let font = FontId::new(PX_BODY - 1.0, family);
    let galley = ui.painter().layout_no_wrap(text.to_string(), font.clone(), Color32::PLACEHOLDER);
    let h = ui.ctx().fonts_mut(|f| f.row_height(&font)) + 16.0;
    let size = size.unwrap_or(Vec2::new(galley.size().x + 30.0, h.max(ui.spacing().interact_size.y)));
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    paint_button(ui, rect, &resp, kind, |p, color| {
        p.galley(rect.center() - galley.size() / 2.0, galley, color);
    });
    resp.on_hover_cursor(CursorIcon::PointingHand)
}

/// Fond et bord d'un bouton dans `rect` ; `content` dessine le texte ou l'icône dans la couleur
/// voulue.
fn paint_button(ui: &Ui, rect: Rect, resp: &Response, kind: Kind, content: impl FnOnce(&Painter, Color32)) {
    if !ui.is_rect_visible(rect) {
        return;
    }
    let p = ui.painter();
    let hovered = resp.hovered();
    let r = rect.shrink(0.5);
    let radius = CornerRadius::same(12);
    let color = match kind {
        Kind::Primary => {
            p.add(Shadow { offset: [0, 6], blur: 20, spread: 0, color: alpha(Color32::from_rgb(90, 120, 255), 80) }.as_shape(r, radius));
            let a = if hovered { ACCENT_HOVER } else { COLORS.accent };
            gradient_rect(p, r, 12.0, a, Color32::from_rgb(0x7c, 0x6b, 0xf6));
            Color32::WHITE
        }
        Kind::Normal => {
            p.rect_filled(r, radius, alpha(COLORS.accent, if hovered { 46 } else { 26 }));
            p.rect_stroke(r, radius, Stroke::new(1.0, if hovered { alpha(COLORS.accent, 160) } else { COLORS.border2 }), StrokeKind::Inside);
            COLORS.link
        }
        Kind::Quiet => {
            p.rect_filled(r, radius, Color32::from_white_alpha(if hovered { 22 } else { 12 }));
            p.rect_stroke(r, radius, Stroke::new(1.0, Color32::from_white_alpha(if hovered { 48 } else { 26 })), StrokeKind::Inside);
            COLORS.text
        }
        Kind::Ghost => {
            p.rect_stroke(r, radius, Stroke::new(1.0, Color32::from_white_alpha(26)), StrokeKind::Inside);
            if hovered { COLORS.danger } else { COLORS.muted }
        }
    };
    content(p, color);
}

/// Bouton ordinaire.
pub fn button(ui: &mut Ui, text: &str) -> Response {
    button_of(ui, text, Kind::Normal)
}

/// Bouton carré à icône (corbeille…), `size` de côté ; `tip` sert d'infobulle et de nom.
pub fn icon_button(ui: &mut Ui, icon: Icon, size: Vec2, kind: Kind, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    paint_button(ui, rect, &resp, kind, |p, color| {
        draw_icon(p, Rect::from_center_size(rect.center(), Vec2::splat(16.0)), icon, color, 1.6);
    });
    let tip = tip.to_string();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
    resp.on_hover_text(tip.clone()).on_hover_cursor(CursorIcon::PointingHand)
}

/// Touche (F9, F8) : fond blanc à 6 %, bord à 12 %, texte gras.
pub fn keycap(ui: &mut Ui, text: &str) -> Response {
    Frame::new()
        .fill(Color32::from_white_alpha(15))
        .stroke(Stroke::new(1.0, Color32::from_white_alpha(30)))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).family(theme::bold()).size(PX_SMALL + 0.5).color(COLORS.text));
        })
        .response
}

/// Anneau de progression : piste discrète, arc fait (`frac` de 0 à 1, depuis midi, sens horaire)
/// en dégradé `from` → `to`, avec un halo.
pub fn ring(p: &Painter, center: Pos2, radius: f32, width: f32, frac: f32, from: Color32, to: Color32) {
    let frac = if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 };
    // piste opaque : un trait translucide refermé sur lui-même marque sa couture
    p.circle_stroke(center, radius, Stroke::new(width, Color32::from_rgb(28, 34, 50)));
    if frac <= 0.0 {
        return;
    }
    if frac >= 0.999 {
        p.circle_stroke(center, radius, Stroke::new(width + 8.0, alpha(to, 36)));
        p.circle_stroke(center, radius, Stroke::new(width, to));
        return;
    }
    let n = ((96.0 * frac).ceil() as usize).max(2);
    let at = |t: f32| {
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * frac * t;
        center + Vec2::new(a.cos(), a.sin()) * radius
    };
    for (w, a) in [(width + 8.0, 36u8), (width, 255u8)] {
        for i in 0..n {
            let (t0, t1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
            let c = alpha(lerp(from, to, (t0 + t1) / 2.0), a);
            p.line_segment([at(t0), at(t1)], Stroke::new(w, c));
        }
        // bouts arrondis
        p.circle_filled(at(0.0), w / 2.0, alpha(from, a));
        p.circle_filled(at(1.0), w / 2.0, alpha(to, a));
    }
}

/// Icônes dessinées (trait, grille de 24).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Overlay,
    Timer,
    Sets,
    Trash,
}

/// Dessine `icon` dans `r` (carré), trait `color` d'épaisseur `w` (en unités de la grille de 24).
pub fn draw_icon(p: &Painter, r: Rect, icon: Icon, color: Color32, w: f32) {
    let k = r.width() / 24.0;
    let q = |x: f32, y: f32| Pos2::new(r.left() + x * k, r.top() + y * k);
    let stroke = Stroke::new(w * k, color);
    let line = |pts: &[(f32, f32)]| {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| q(x, y)).collect();
        p.add(egui::Shape::line(v, stroke));
    };
    match icon {
        Icon::Overlay => {
            line(&[(4.0, 9.0), (4.0, 4.0), (9.0, 4.0)]);
            line(&[(15.0, 4.0), (20.0, 4.0), (20.0, 9.0)]);
            line(&[(20.0, 15.0), (20.0, 20.0), (15.0, 20.0)]);
            line(&[(9.0, 20.0), (4.0, 20.0), (4.0, 15.0)]);
        }
        Icon::Timer => {
            p.circle_stroke(q(12.0, 13.0), 8.0 * k, stroke);
            line(&[(12.0, 9.0), (12.0, 13.0), (15.0, 15.0)]);
            line(&[(9.0, 2.0), (15.0, 2.0)]);
        }
        Icon::Sets => {
            line(&[(12.0, 3.0), (21.0, 8.0), (12.0, 13.0), (3.0, 8.0), (12.0, 3.0)]);
            line(&[(3.0, 13.0), (12.0, 18.0), (21.0, 13.0)]);
        }
        Icon::Trash => {
            line(&[(4.0, 7.0), (20.0, 7.0)]);
            line(&[(10.0, 11.0), (10.0, 17.0)]);
            line(&[(14.0, 11.0), (14.0, 17.0)]);
            line(&[(6.0, 7.0), (7.0, 20.0), (17.0, 20.0), (18.0, 7.0)]);
            line(&[(9.0, 7.0), (9.0, 4.0), (15.0, 4.0), (15.0, 7.0)]);
        }
    }
}

/// Logo « RR » (piste B) dans le carré `r` : dégradé bleu → violet arrondi, lettres blanches,
/// point doré (seulement si `dot`, illisible en très petit).
pub fn logo(p: &Painter, r: Rect, dot: bool) {
    let s = r.width() / 64.0;
    // en très petit (barre des tâches, onglet) : carré plein, lettres plus grandes
    let small = r.width() < 40.0;
    let (inset, radius, letters) = if small { (0.0, 14.0, 34.0) } else { (2.0, 16.0, 28.0) };
    gradient_rect(p, r.shrink(inset * s), radius * s, COLORS.accent, COLORS.violet);
    let size = letters * s;
    let mut job = LayoutJob::default();
    let mut fmt = TextFormat::simple(FontId::new(size, theme::black()), Color32::WHITE);
    fmt.extra_letter_spacing = -1.5 * s;
    job.append("RR", 0.0, fmt);
    let galley = p.layout_job(job);
    let pos = Pos2::new(r.center().x - galley.size().x / 2.0, r.center().y - galley.size().y / 2.0 + 1.0 * s);
    p.galley(pos, galley, Color32::WHITE);
    if dot && !small {
        p.circle_filled(Pos2::new(r.left() + 50.0 * s, r.top() + 14.0 * s), 5.0 * s, COLORS.gold);
    }
}

/// Texte centré dans `rect` (message d'attente de l'aperçu).
pub fn centered_text(ui: &Ui, rect: Rect, text: &str, color: Color32) {
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(PX_BODY), color);
}
