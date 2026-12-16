//! Écran Overlay : interrupteur, dernier coffre, touches, options, partage d'écran, journal.

use egui::{Color32, CornerRadius, FontId, Frame, Margin, Pos2, RichText, ScrollArea, Stroke, StrokeKind, Ui, Vec2};

use super::theme::{self, COLORS, PX_BIG, PX_BODY, PX_SMALL};
use super::widgets::{self, Kind};
use super::{screen_header, HelperApp, GAP};

/// Infobulle du bouton d'aperçu.
pub const PREVIEW_TIP: &str = "Les cadres sont invisibles dans OBS et Discord. Cette fenêtre montre \
     l'écran avec\nles cadres : la partager comme application dans Discord.";

/// Hauteur des cartes des deux rangées.
const ROW_H: f32 = 212.0;

pub(super) fn show(app: &mut HelperApp, ui: &mut Ui) {
    screen_header(ui, "ROB RUN Helper", "Overlay", |ui| enabled_pill(app, ui));
    let w = ui.available_width();
    let col = (w - GAP) / 2.0;
    ui.horizontal_top(|ui| {
        sized(ui, widgets::card(), Vec2::new(col, ROW_H), |ui| last_chest(app, ui));
        sized(ui, widgets::card(), Vec2::new(col, ROW_H), |ui| keys(app, ui));
    });
    ui.horizontal_top(|ui| {
        sized(ui, widgets::card(), Vec2::new(col, ROW_H), |ui| options(app, ui));
        sized(ui, widgets::card(), Vec2::new(col, ROW_H), |ui| share(app, ui));
    });
    let h = ui.available_height().max(120.0);
    sized(ui, widgets::card_deep(), Vec2::new(w, h), |ui| log_view(app, ui));
}

/// Carte `frame` de taille extérieure `size` (bord et marges compris).
pub(super) fn sized(ui: &mut Ui, frame: Frame, size: Vec2, add: impl FnOnce(&mut Ui)) {
    let inner = size - frame.inner_margin.sum() - Vec2::splat(2.0 * frame.stroke.width);
    frame.show(ui, |ui| {
        ui.set_width(inner.x);
        ui.set_min_height(inner.y);
        ui.set_max_height(inner.y);
        ui.with_layout(egui::Layout::top_down(egui::Align::Min), add);
    });
}

/// « Overlay actif » + interrupteur, dans une pilule bleutée quand il est actif.
fn enabled_pill(app: &mut HelperApp, ui: &mut Ui) {
    let on = app.enabled();
    let (fill, stroke) = if on {
        (widgets::alpha(COLORS.accent, 26), widgets::alpha(COLORS.accent, 90))
    } else {
        (Color32::from_white_alpha(10), Color32::from_white_alpha(26))
    };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin { left: 16, right: 8, top: 6, bottom: 6 })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let text = if on { "Overlay actif" } else { "Overlay en pause" };
                ui.label(RichText::new(text).family(theme::semibold()).size(PX_BODY).color(COLORS.text));
                let mut v = on;
                if widgets::toggle_switch(ui, &mut v).changed() {
                    app.set_enabled_clicked(v);
                }
            });
        });
}

fn last_chest(app: &HelperApp, ui: &mut Ui) {
    widgets::label(ui, "Dernier coffre");
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        match app.last_chest() {
            Some((n, sets)) => {
                ui.label(RichText::new(n.to_string()).font(FontId::new(PX_BIG, theme::black())).color(COLORS.text));
                let objets = if n > 1 { "objets à garder" } else { "objet à garder" };
                let s = if sets > 1 { format!("{sets} sets concernés") } else { format!("{sets} set concerné") };
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(10.0);
                    ui.label(RichText::new(objets).size(PX_BODY + 1.0).color(COLORS.soft));
                    ui.label(RichText::new(s).size(PX_SMALL).color(COLORS.muted));
                });
            }
            None => {
                ui.vertical(|ui| {
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Ouvre un coffre ou ton sac : le nombre d'objets à garder s'affichera ici.")
                                .size(PX_BODY)
                                .color(COLORS.soft),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                });
            }
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        for (c, text) in [(COLORS.gold, "500 000 $"), (COLORS.accent, "150 000 $"), (COLORS.ready, "50 000 $")] {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (r, _) = ui.allocate_exact_size(Vec2::splat(11.0), egui::Sense::hover());
                ui.painter().rect_stroke(r, CornerRadius::same(3), Stroke::new(2.0, c), StrokeKind::Inside);
                ui.label(RichText::new(text).size(PX_SMALL).color(COLORS.soft));
            });
        }
    });
    wave(ui);
}

/// Onde décorative en bas de la carte (bleu → violet).
fn wave(ui: &Ui) {
    let r = ui.max_rect();
    let p = ui.painter();
    let (left, right) = (r.left() - 20.0, r.right() + 20.0);
    let base = r.bottom() + 16.0;
    let n = 80;
    let at = |t: f32| {
        let x = left + (right - left) * t;
        let y = base - 8.0 - 5.0 * (t * 9.0).sin() - 3.0 * (t * 4.0 + 1.0).cos() - 4.0 * t;
        Pos2::new(x, y)
    };
    for i in 0..n {
        let (t0, t1) = (i as f32 / n as f32, (i + 1) as f32 / n as f32);
        let t = (t0 + t1) / 2.0;
        let c = if t < 0.5 {
            widgets::alpha(COLORS.accent, (t * 2.0 * 230.0) as u8)
        } else {
            widgets::lerp(COLORS.accent, COLORS.violet, (t - 0.5) * 2.0)
        };
        p.line_segment([at(t0), at(t1)], Stroke::new(2.2, c));
    }
    for t in [0.33f32, 0.66] {
        p.circle_filled(at(t), 6.0, widgets::alpha(COLORS.accent, 50));
        p.circle_filled(at(t), 3.0, Color32::from_rgb(0x8f, 0xb4, 0xff));
    }
}

fn keys(app: &mut HelperApp, ui: &mut Ui) {
    widgets::label(ui, "Touches depuis le jeu");
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 12.0;
    let key = app.settings.toggle_key.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        widgets::keycap(ui, &key);
        ui.label(RichText::new("Activer / mettre en pause").size(PX_BODY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::button(ui, "Changer").clicked() {
                app.open_key_dialog();
            }
        });
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        widgets::keycap(ui, "F8");
        ui.label(RichText::new("Signaler un objet raté").size(PX_BODY));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new("capture enregistrée").size(PX_SMALL).color(COLORS.muted))
                .on_hover_text("L'écran est enregistré dans le dossier captures.");
        });
    });
}

fn options(app: &mut HelperApp, ui: &mut Ui) {
    widgets::label(ui, "Options");
    ui.add_space(4.0);
    ui.spacing_mut().item_spacing.y = 14.0;
    if let Some(st) = widgets::frame_style_picker(ui, app.settings.frame_style) {
        app.set_frame_style(st);
    }
    let mut panel = app.settings.show_panel;
    if option(ui, &mut panel, "Panneau des sets", "à côté du coffre, en plus des cadres") {
        app.set_panel(panel);
    }
    let mut inverse = app.settings.inverse;
    if option(ui, &mut inverse, "Mode inverse", "encadre en rouge ce qui ne sert à aucun set") {
        app.set_inverse(inverse);
    }
}

/// Interrupteur avec son titre et sa ligne d'explication ; vrai s'il a changé.
fn option(ui: &mut Ui, on: &mut bool, title: &str, help: &str) -> bool {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        let changed = widgets::toggle_switch(ui, on).changed();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(RichText::new(title).family(theme::semibold()).size(PX_BODY));
            ui.label(RichText::new(help).size(PX_SMALL).color(COLORS.muted));
        });
        changed
    })
    .inner
}

fn share(app: &mut HelperApp, ui: &mut Ui) {
    widgets::label(ui, "Partage d'écran");
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(
            RichText::new("Les cadres sont invisibles dans OBS et Discord. Pour les montrer, partage la fenêtre d'aperçu.")
                .size(PX_BODY)
                .color(COLORS.soft),
        )
        .wrap(),
    );
    ui.add_space(4.0);
    if widgets::button_of(ui, "Ouvrir l'aperçu", Kind::Primary).on_hover_text(PREVIEW_TIP).clicked() {
        app.open_preview();
    }
}

/// Journal : police fixe, horodatage plus sombre, collé en bas.
fn log_view(app: &HelperApp, ui: &mut Ui) {
    ui.horizontal(|ui| {
        widgets::label(ui, "Journal");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (text, c) = if app.excluded() {
                ("invisible dans OBS", COLORS.ready)
            } else {
                ("visible dans les captures !", COLORS.danger)
            };
            ui.label(RichText::new(text).size(PX_SMALL).color(COLORS.muted));
            let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
            ui.painter().circle_filled(r.center(), 6.0, widgets::alpha(c, 50));
            ui.painter().circle_filled(r.center(), 3.5, c);
        });
    });
    ScrollArea::vertical()
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let font = FontId::new(PX_SMALL, theme::mono());
            for line in &app.log {
                let (time, rest) = line.split_once("  ").unwrap_or(("", line.as_str()));
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = ui.available_width();
                job.append(time, 0.0, egui::TextFormat::simple(font.clone(), Color32::from_rgb(0x5f, 0x6b, 0x86)));
                job.append(&format!("  {rest}"), 0.0, egui::TextFormat::simple(font.clone(), Color32::from_rgb(0xae, 0xb8, 0xcf)));
                ui.add(egui::Label::new(job).selectable(true));
            }
        });
}
