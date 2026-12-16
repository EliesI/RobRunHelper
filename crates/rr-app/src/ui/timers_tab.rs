//! Écran Timers : une carte par poste, en grille de trois, avec nom modifiable, anneau de
//! progression, temps restant et pastilles d'améliorations.

use egui::{
    Align, Color32, CornerRadius, FontId, Frame, Id, Layout, Margin, Pos2, RichText, ScrollArea,
    Stroke, TextEdit, Ui, Vec2,
};
use rr_core::timers::{card_view, Station};

use super::overlay_tab::sized;
use super::theme::{self, COLORS, PX_CARD, PX_RING, PX_SMALL};
use super::widgets::{self, Icon, Kind};
use super::{screen_header, HelperApp, GAP};

/// Hauteur d'une carte de poste.
const CARD_H: f32 = 372.0;

enum Action {
    Rename(String),
    Upgrade(String, u32),
    Start,
    Reset,
    Remove,
}

pub(super) fn show(app: &mut HelperApp, ui: &mut Ui) {
    screen_header(ui, "Bip à la fin · continuent même appli fermée", "Timers", |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if widgets::button_of(ui, "Durées…", Kind::Quiet).clicked() {
            app.open_durations();
        }
        if widgets::button(ui, "+ Établi contrebande").clicked() {
            app.add_station("contraband");
        }
        if widgets::button(ui, "+ Table weed").clicked() {
            app.add_station("weed");
        }
    });
    let now = (app.wall)();
    let stations: Vec<Station> = app.board.stations.clone();
    if stations.is_empty() {
        widgets::card_deep().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Ajoute une table de weed ou un établi de contrebande pour suivre ses timers.").color(COLORS.soft));
        });
        return;
    }
    ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        let col = ((ui.available_width() - 2.0 * GAP) / 3.0).floor();
        for row in stations.chunks(3) {
            ui.horizontal_top(|ui| {
                for st in row {
                    if let Some(a) = card(app, ui, st, now, col) {
                        match a {
                            Action::Rename(name) => app.rename_station(&st.id, &name),
                            Action::Upgrade(key, n) => app.set_upgrade_count(&st.id, &key, n),
                            Action::Start => app.start_station(&st.id),
                            Action::Reset => app.reset_station(&st.id),
                            Action::Remove => app.remove_station(&st.id),
                        }
                    }
                }
            });
        }
    });
}

/// Une carte de largeur `w` ; rend l'action demandée par l'utilisateur.
fn card(app: &mut HelperApp, ui: &mut Ui, st: &Station, now: f64, w: f32) -> Option<Action> {
    let view = card_view(&app.board, &st.id, now);
    let upgrades = app.board.kinds.get(&st.kind).map(|k| k.upgrades.clone()).unwrap_or_default();
    let running = !view.ready && view.status != "—";
    let mut action = None;
    let frame = if view.ready { widgets::card_lit(COLORS.ready) } else { widgets::card() };
    sized(ui, frame, Vec2::new(w, CARD_H), |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        let inner_w = ui.available_width();
        ui.horizontal(|ui| {
            let dur = format!("sur {}", view.duration);
            let g = ui.painter().layout_no_wrap(dur.clone(), FontId::proportional(PX_SMALL), COLORS.muted);
            if let Some(name) = name_edit(app, ui, st, inner_w - g.size().x - 12.0) {
                action = Some(Action::Rename(name));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new(dur).size(PX_SMALL).color(COLORS.muted));
            });
        });

        // anneau et temps
        let (rect, _) = ui.allocate_exact_size(Vec2::new(inner_w, 160.0), egui::Sense::hover());
        let c = rect.center();
        let p = ui.painter();
        let (big, small, color) = if view.ready {
            widgets::ring(p, c, 66.0, 10.0, 1.0, COLORS.ready, COLORS.ready);
            ("PRÊT".to_string(), "à récupérer", COLORS.ready)
        } else if running {
            widgets::ring(p, c, 66.0, 10.0, view.progress, COLORS.ready, COLORS.accent);
            (view.status.clone(), "en cours", COLORS.text)
        } else {
            widgets::ring(p, c, 66.0, 10.0, 0.0, COLORS.ready, COLORS.accent);
            (view.duration.clone(), "à l'arrêt", COLORS.muted)
        };
        let family = if view.ready { theme::black() } else { theme::bold() };
        let gb = p.layout_no_wrap(big, FontId::new(PX_RING, family), color);
        let gs = p.layout_no_wrap(small.to_string(), FontId::proportional(PX_SMALL), COLORS.muted);
        let top = c.y - (gb.size().y + gs.size().y) / 2.0;
        p.galley(Pos2::new(c.x - gb.size().x / 2.0, top), gb.clone(), color);
        p.galley(Pos2::new(c.x - gs.size().x / 2.0, top + gb.size().y), gs, COLORS.muted);

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for u in &upgrades {
                let n = st.upgrades.get(&u.key).copied().unwrap_or(0);
                if let Some(next) = widgets::chip(ui, &u.name, n, u.max) {
                    action = Some(Action::Upgrade(u.key.clone(), next));
                }
            }
        });

        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let h = 38.0;
                let main_w = inner_w - h - 8.0;
                let (text, kind, act) = if running {
                    ("Réinitialiser", Kind::Quiet, Action::Reset)
                } else {
                    ("Démarrer", Kind::Primary, Action::Start)
                };
                if widgets::button_sized(ui, text, kind, Some(Vec2::new(main_w, h))).clicked() {
                    action = Some(act);
                }
                let tip = format!("Supprimer {}", st.name);
                if widgets::icon_button(ui, Icon::Trash, Vec2::splat(h), Kind::Ghost, &tip).clicked() {
                    action = Some(Action::Remove);
                }
            });
        });
    });
    action
}

/// Nom du poste (`QLineEdit` du thème : sans cadre, bord au survol, fond et bord violet en
/// saisie). Rend le nom saisi quand la saisie se termine (Entrée ou clic ailleurs).
fn name_edit(app: &mut HelperApp, ui: &mut Ui, st: &Station, width: f32) -> Option<String> {
    let id = Id::unique(("rr-nom", st.id.as_str()));
    let focused = ui.memory(|m| m.has_focus(id));
    let hovered = ui.ctx().read_response(id).is_some_and(|r| r.hovered());
    let buf = app.names.entry(st.id.clone()).or_insert_with(|| st.name.clone());
    if !focused {
        buf.clone_from(&st.name);
    }
    let (fill, stroke) = if focused {
        (COLORS.raised, COLORS.accent)
    } else if hovered {
        (Color32::TRANSPARENT, COLORS.border2)
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT)
    };
    let resp = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(4, 2))
        .show(ui, |ui| {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    TextEdit::singleline(buf)
                        .id(id)
                        .frame(Frame::NONE)
                        .font(FontId::new(PX_CARD, theme::semibold()))
                        .text_color(COLORS.text)
                        .desired_width(width - 8.0),
                )
            })
            .inner
        })
        .inner;
    resp.lost_focus().then(|| buf.clone())
}
