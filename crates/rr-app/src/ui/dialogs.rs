//! Boîtes de dialogue (portage de `ui.KeyDialog` et `ui.DurationsDialog`) : touche de l'overlay et
//! durées des postes. Ce sont des fenêtres modales dans la fenêtre principale.

use egui::{
    Align, CornerRadius, DragValue, FontId, Frame, Grid, Id, Layout, Margin, Modal, RichText,
    Stroke, Ui,
};
use indexmap::IndexMap;
use rr_core::keys::KeyCapture;
use rr_core::timers::KindSpec;

use super::theme::{self, COLORS, PT_BODY};
use super::{muted, widgets, HelperApp};

/// Texte de la boîte « Touche de l'overlay ».
pub const KEY_PROMPT: &str = "Appuie sur la touche voulue (Échap pour annuler).\n\
     F1–F12 (sauf F8), chiffres, lettres, Inser, Suppr, Début, Fin, Pause.";
/// Après un appui sur F8.
pub const KEY_REFUSED: &str =
    "Touche non disponible (F8 sert au signalement). Essaie une autre touche, ou Échap.";

/// Boîte « Touche de l'overlay » ouverte.
pub(super) struct KeyDialog {
    pub capture: KeyCapture,
    pub text: &'static str,
    /// Dernière lecture des touches.
    pub last_poll: Option<std::time::Instant>,
}

/// Valeurs saisies dans la boîte « Durées ».
#[derive(Debug, Clone, PartialEq)]
pub struct DurationsForm {
    /// Type → durée de base (minutes).
    pub base: IndexMap<String, f64>,
    /// (type, amélioration) → réduction (%).
    pub pct: IndexMap<(String, String), f64>,
}

/// Arrondi à une décimale, comme un `QDoubleSpinBox(decimals=1)`.
fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

impl DurationsForm {
    /// Valeurs affichées pour ces types de postes.
    pub fn from_kinds(kinds: &IndexMap<String, KindSpec>) -> DurationsForm {
        let mut base = IndexMap::new();
        let mut pct = IndexMap::new();
        for (key, spec) in kinds {
            base.insert(key.clone(), round1(spec.base_s / 60.0));
            for u in &spec.upgrades {
                pct.insert((key.clone(), u.key.clone()), round1(u.pct));
            }
        }
        DurationsForm { base, pct }
    }
}

/// Titre d'une boîte (la barre de titre du Python).
fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(FontId::new(PT_BODY, theme::bold())));
    ui.add_space(4.0);
}

/// Boîte « Touche de l'overlay » : la lecture des touches est faite par `HelperApp::ui`.
pub(super) fn show_key(app: &mut HelperApp, ctx: &egui::Context) {
    let Some(d) = &app.key_dialog else { return };
    let text = d.text;
    let r = Modal::new(Id::unique("rr-touche")).show(ctx, |ui| {
        title(ui, "Touche de l'overlay");
        ui.label(text);
    });
    if r.should_close() {
        app.key_dialog = None;
    }
}

enum DurAction {
    Reset,
    Ok,
    Cancel,
}

/// Boîte « Durées » : par type, durée de base et réduction de chaque amélioration.
pub(super) fn show_durations(app: &mut HelperApp, ctx: &egui::Context) {
    let kinds = app.default_kinds.clone();
    let Some(form) = &mut app.durations else { return };
    let mut action = None;
    let r = Modal::new(Id::unique("rr-durees")).show(ctx, |ui| {
        title(ui, "Durées");
        for (key, spec) in &kinds {
            ui.label(muted(spec.label.clone()));
            Frame::new()
                .stroke(Stroke::new(1.0, COLORS.border))
                .corner_radius(CornerRadius::same(10))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| {
                    ui.set_min_width(300.0);
                    Grid::new(("rr-durees", key.as_str())).num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                        ui.label("Durée de base");
                        let v = form.base.entry(key.clone()).or_insert(spec.base_s / 60.0);
                        ui.add(DragValue::new(v).range(0.1..=1440.0).fixed_decimals(1).speed(0.1).suffix(" min"));
                        ui.end_row();
                        for u in &spec.upgrades {
                            ui.label(format!("{} (réduction)", u.name));
                            let v = form.pct.entry((key.clone(), u.key.clone())).or_insert(u.pct);
                            ui.add(DragValue::new(v).range(0.0..=99.0).fixed_decimals(1).speed(0.1).suffix(" %"));
                            ui.end_row();
                        }
                    });
                });
            ui.add_space(4.0);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if widgets::button(ui, "Valeurs par défaut").clicked() {
                action = Some(DurAction::Reset);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if widgets::button(ui, "Annuler").clicked() {
                    action = Some(DurAction::Cancel);
                }
                if widgets::button(ui, "OK").clicked() {
                    action = Some(DurAction::Ok);
                }
            });
        });
    });
    if r.should_close() && action.is_none() {
        action = Some(DurAction::Cancel);
    }
    match action {
        Some(DurAction::Reset) => app.durations_reset(),
        Some(DurAction::Ok) => app.durations_ok(),
        Some(DurAction::Cancel) => app.durations_cancel(),
        None => {}
    }
}
