//! Fenêtre d'aperçu (portage de `ui.PreviewWindow`) : l'écran vu par l'outil, cadres compris, dans
//! une fenêtre ordinaire, donc partageable dans Discord.

use egui::{
    CentralPanel, Color32, ColorImage, Frame, Pos2, Rect, TextureHandle, TextureOptions, Vec2,
    ViewportBuilder, ViewportCommand, ViewportId,
};

use super::theme::COLORS;
use super::widgets;
use crate::msg::Rgba8;

/// Titre de la fenêtre (à choisir dans Discord).
pub const TITLE: &str = "ROB RUN Helper — aperçu";
/// Sans image.
pub const WAITING: &str = "En attente d'une image… (overlay actif ?)";

fn viewport_id() -> ViewportId {
    ViewportId::from_hash_of("rr-apercu")
}

/// Rect de taille `img` ajusté dans `area` en gardant ses proportions, centré.
pub fn fit(img: Vec2, area: Rect) -> Rect {
    if img.x <= 0.0 || img.y <= 0.0 {
        return Rect::from_center_size(area.center(), Vec2::ZERO);
    }
    let s = (area.width() / img.x).min(area.height() / img.y);
    Rect::from_center_size(area.center(), img * s)
}

#[derive(Default)]
pub(super) struct Preview {
    tex: Option<TextureHandle>,
    /// Ramener la fenêtre devant à la prochaine image.
    raise: bool,
}

impl Preview {
    pub fn has_image(&self) -> bool {
        self.tex.is_some()
    }

    pub fn raise(&mut self) {
        self.raise = true;
    }

    /// Nouvelle image (ignorée si sa taille ne correspond pas à ses données).
    pub fn set_image(&mut self, ctx: &egui::Context, img: &Rgba8) {
        let (w, h) = (img.w as usize, img.h as usize);
        if w == 0 || h == 0 || img.data.len() != w * h * 4 {
            return;
        }
        let ci = ColorImage::from_rgba_unmultiplied([w, h], &img.data);
        match &mut self.tex {
            Some(t) => t.set(ci, TextureOptions::LINEAR),
            None => self.tex = Some(ctx.load_texture("rr-apercu", ci, TextureOptions::LINEAR)),
        }
    }

    /// Affiche la fenêtre ; vrai si l'utilisateur la ferme.
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        if std::mem::take(&mut self.raise) {
            ctx.send_viewport_cmd_to(viewport_id(), ViewportCommand::Focus);
        }
        let builder = ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([960.0, 560.0])
            .with_min_inner_size([320.0, 200.0]);
        let tex = self.tex.clone();
        ctx.show_viewport_immediate(viewport_id(), builder, move |ui, _class| {
            CentralPanel::default().frame(Frame::new().fill(COLORS.bg)).show(ui, |ui| {
                let area = ui.max_rect();
                match &tex {
                    Some(t) => {
                        let r = fit(t.resolution_vec2(), area);
                        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                        ui.painter().image(t.id(), r, uv, Color32::WHITE);
                    }
                    None => widgets::centered_text(ui, area, WAITING, COLORS.muted),
                }
            });
            ui.input(|i| i.viewport().close_requested())
        })
    }
}
