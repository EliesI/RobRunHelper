//! Aperçu à partager (Discord…) : l'overlay est exclu des captures et doit le rester ; la fenêtre
//! d'aperçu montre à la place l'écran tel que l'outil le voit, cadres dessinés dessus (portage de
//! `preview.py`).

use rr_vision::image::resize_area;
use rr_vision::Bgr;

use crate::annotate::{Annotation, Tint};
use crate::consts::PREVIEW_W;
use crate::scene::{Rgba, BLUE, GOLD, GREEN};

/// Image RVBA 8 bits (alpha 255), lignes de haut en bas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba8 {
    pub w: u32,
    pub h: u32,
    pub data: Vec<u8>,
}

impl Rgba8 {
    /// Pixels `[x0, x1] × [y0, y1]` (bornes incluses, coupées à l'image) peints de `c`.
    fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, c: [u8; 4]) {
        let (x0, y0) = (x0.max(0), y0.max(0));
        let (x1, y1) = (x1.min(self.w as i32 - 1), y1.min(self.h as i32 - 1));
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = ((y as u32 * self.w + x as u32) * 4) as usize;
                self.data[i..i + 4].copy_from_slice(&c);
            }
        }
    }

    /// Contour du rectangle de coins `p0`, `p1` (inclus), trait de `t` px centré sur le bord comme
    /// `cv2.rectangle` (sans anticrénelage).
    fn outline(&mut self, p0: (i32, i32), p1: (i32, i32), t: i32, c: [u8; 4]) {
        let (lo, hi) = (t / 2, t - 1 - t / 2);
        let (x0, y0, x1, y1) = (p0.0, p0.1, p1.0, p1.1);
        self.fill(x0 - lo, y0 - lo, x1 + hi, y0 + hi, c); // haut
        self.fill(x0 - lo, y1 - lo, x1 + hi, y1 + hi, c); // bas
        self.fill(x0 - lo, y0 - lo, x0 + hi, y1 + hi, c); // gauche
        self.fill(x1 - lo, y0 - lo, x1 + hi, y1 + hi, c); // droite
    }
}

/// Couleur du set dans l'aperçu (celle des cadres de l'overlay).
fn color(t: Tint) -> [u8; 4] {
    let Rgba(r, g, b, _) = match t {
        Tint::Gold => GOLD,
        Tint::Blue => BLUE,
        Tint::Green => GREEN,
    };
    [r, g, b, 255]
}

/// Capture réduite (« area ») à `width` px de large, hauteur à l'échelle arrondie, cadres des objets
/// à garder dessinés dessus (`preview.render`) : de (x+2, y+2) à (x+w−3, y+h−3) à l'échelle, trait
/// noir de 4 px puis couleur du set de 2 px.
pub fn render_preview(img: &Bgr, anns: &[Annotation], width: u32) -> Rgba8 {
    let width = width.max(1);
    let s = width as f64 / img.w as f64;
    let h = ((img.h as f64 * s).round_ties_even() as u32).max(1);
    let small = resize_area(img, width, h);
    let mut data = Vec::with_capacity((width * h * 4) as usize);
    for p in small.data.as_chunks::<3>().0 {
        data.extend_from_slice(&[p[2], p[1], p[0], 255]);
    }
    let mut out = Rgba8 { w: width, h, data };
    for a in anns {
        let r = |v: i32| (v as f64 * s).round_ties_even() as i32;
        let [x, y, w, h] = a.rect.map(r);
        let (p0, p1) = ((x + 2, y + 2), (x + w - 3, y + h - 3));
        out.outline(p0, p1, 4, [0, 0, 0, 255]);
        out.outline(p0, p1, 2, color(a.tint));
    }
    out
}

/// Côté analyse : produit au plus une image d'aperçu par période, seulement quand la fenêtre
/// d'aperçu est ouverte (`wanted`).
#[derive(Debug, Clone)]
pub struct PreviewTap {
    /// Fenêtre d'aperçu ouverte.
    pub wanted: bool,
    every_s: f64,
    width: u32,
    last: f64,
}

impl PreviewTap {
    /// Aperçu de [`PREVIEW_W`] px de large, au plus une image par `every_s` secondes.
    pub fn new(every_s: f64) -> PreviewTap {
        PreviewTap {
            wanted: false,
            every_s,
            width: PREVIEW_W,
            last: f64::NEG_INFINITY,
        }
    }

    /// Image d'aperçu de `img` avec les cadres `anns` à l'instant `t` (s), ou rien si la fenêtre est
    /// fermée ou si la dernière image date de moins de `every_s` (sauf `force` : nouveau résultat).
    pub fn offer(&mut self, img: &Bgr, anns: &[Annotation], t: f64, force: bool) -> Option<Rgba8> {
        if !self.wanted || (!force && t - self.last < self.every_s) {
            return None;
        }
        self.last = t;
        Some(render_preview(img, anns, self.width))
    }
}
