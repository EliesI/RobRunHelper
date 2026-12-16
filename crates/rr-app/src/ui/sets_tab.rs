//! Onglet Sets (portage de `ui.sets_html` et `HelperWindow._sets_tab`) : sets du dernier coffre non
//! vide, les plus complets en premier, objets vus (✓) et manquants (✗) avec le lieu où les trouver.

use egui::{Color32, FontId, RichText, ScrollArea, Stroke, Ui, Vec2};
use rr_core::annotate::{fmt_money, Tint};
use rr_core::scene::{BLUE, GOLD, GREEN};
use rr_core::sets::SetCard;

use super::theme::{self, COLORS, PX_BODY, PX_SMALL};
use super::widgets;
use super::{color_of, screen_header, HelperApp, GAP};

/// Avant le premier coffre.
pub const HINT_EMPTY: &str = "Ouvre un coffre ou ton sac : les sets concernés s'affichent ici, \
     avec ce qui manque et où le trouver.";
/// Après un coffre avec des sets.
pub const HINT_RESULT: &str = "Dernier coffre analysé : sets les plus complets en premier.";

/// Fin du titre d'un set : « — 500 000 $ » puis, en grisé, « · 3/5 dans ce coffre ».
pub fn head_parts(c: &SetCard) -> (String, String) {
    (
        format!(" — {}", fmt_money(c.crate_value)),
        format!(" · {}/{} dans ce coffre", c.found, c.total),
    )
}

/// [`head_parts`] mis bout à bout.
pub fn head_rest(c: &SetCard) -> String {
    let (a, b) = head_parts(c);
    a + &b
}

fn tint_color(t: Tint) -> egui::Color32 {
    color_of(match t {
        Tint::Gold => GOLD,
        Tint::Blue => BLUE,
        Tint::Green => GREEN,
    })
}

pub(super) fn show(app: &HelperApp, ui: &mut Ui) {
    let cards = app.set_cards();
    let subtitle = if cards.is_empty() { "Aucun coffre analysé pour l'instant" } else { "Dernier coffre analysé · les plus complets en premier" };
    screen_header(ui, subtitle, "Sets", |_| {});
    if cards.is_empty() {
        widgets::card_deep().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(app.sets_hint()).color(COLORS.soft)).wrap());
        });
        return;
    }
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        let col = ((ui.available_width() - 2.0 * GAP) / 3.0).floor();
        for row in cards.chunks(3) {
            ui.horizontal_top(|ui| {
                for c in row {
                    card(ui, c, col);
                }
            });
        }
        widgets::card_deep().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Où trouver les pièces manquantes : achat, fouille, lieux, d'après metaforge.app.")
                    .size(PX_SMALL)
                    .color(COLORS.soft),
            );
        });
    });
}

/// Carte d'un set, de largeur `w` : anneau trouvés/total à sa couleur, objets cochés, lieu de ceux
/// qui manquent ; dorée et lumineuse quand le set est complet.
fn card(ui: &mut Ui, c: &SetCard, w: f32) {
    let tint = tint_color(c.tint);
    let frame = if c.complete { widgets::card_lit(tint) } else { widgets::card() };
    let inner = w - frame.inner_margin.sum().x - 2.0;
    frame.show(ui, |ui| {
        ui.set_width(inner);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| card_body(ui, c, tint));
    });
}

fn card_body(ui: &mut Ui, c: &SetCard, tint: Color32) {
    {
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), egui::Sense::hover());
            let frac = c.found as f32 / c.total.max(1) as f32;
            widgets::ring(ui.painter(), r.center(), 26.0, 6.0, frac, tint, tint);
            ui.painter().text(
                r.center(),
                egui::Align2::CENTER_CENTER,
                format!("{}/{}", c.found, c.total),
                FontId::new(PX_BODY + 1.0, theme::bold()),
                COLORS.text,
            );
            ui.vertical(|ui| {
                ui.add_space(12.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(RichText::new(format!("Set {}", c.set_id)).font(FontId::new(17.0, theme::bold())).color(COLORS.text));
                ui.label(RichText::new(fmt_money(c.crate_value)).family(theme::semibold()).size(PX_SMALL + 0.5).color(tint));
            });
        });
        if c.complete {
            ui.label(RichText::new("Set complet dans ce coffre !").family(theme::semibold()).size(PX_SMALL + 0.5).color(tint));
        }
        for l in &c.lines {
            let q = if l.qty > 1 { format!(" ×{}", l.qty) } else { String::new() };
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                let p = ui.painter();
                if l.found {
                    p.circle_filled(r.center(), 10.0, COLORS.ready);
                    let k = r.center();
                    p.add(egui::Shape::line(
                        vec![k + Vec2::new(-4.5, 0.0), k + Vec2::new(-1.2, 3.4), k + Vec2::new(4.8, -3.6)],
                        Stroke::new(2.2, COLORS.bg),
                    ));
                } else {
                    p.circle_stroke(r.center(), 9.0, Stroke::new(1.0, Color32::from_white_alpha(64)));
                }
                let text_w = ui.available_width();
                ui.vertical(|ui| {
                    ui.set_max_width(text_w);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(RichText::new(format!("{}{q}", l.name)).size(PX_BODY)).wrap());
                    if !l.found {
                        if let Some(o) = &l.origin {
                            ui.add(egui::Label::new(RichText::new(o).size(PX_SMALL).color(Color32::from_rgb(0x8f, 0xb4, 0xff))).wrap());
                        }
                    }
                });
            });
        }
    }
}
