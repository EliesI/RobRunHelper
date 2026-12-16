//! Images synthétiques pour les tests et le rejeu de séquences : fondu, infobulle, défilement,
//! éclairage, coffre fermé, motif régulier (portage des aides de `tests/test_pipeline.py` et
//! `tests/test_review_fixes.py`). Rect = `[x, y, w, h]`, coupé à l'image.

use rr_vision::image::gaussian_blur;
use rr_vision::segment::Grid;
use rr_vision::{Bgr, BgrF32};

/// Mélange `wa·a + (1 − wa)·b` arrondi au plus proche (`cv2.addWeighted(a, wa, b, 1 − wa, 0)`) :
/// fondu de fermeture quand `b` est la scène fermée.
pub fn blend(a: &Bgr, b: &Bgr, wa: f32) -> Bgr {
    assert_eq!((a.w, a.h), (b.w, b.h), "images de même taille");
    let wb = 1.0 - wa;
    let data = a
        .data
        .iter()
        .zip(&b.data)
        .map(|(&x, &y)| {
            (x as f32 * wa + y as f32 * wb)
                .round_ties_even()
                .clamp(0.0, 255.0) as u8
        })
        .collect();
    Bgr::new(a.w, a.h, data)
}

/// Bornes [x0, x1) × [y0, y1) d'un rect coupé à l'image.
fn clip(img: &Bgr, rect: [i32; 4]) -> (usize, usize, usize, usize) {
    let [x, y, w, h] = rect;
    let cx = |v: i32| v.clamp(0, img.w as i32) as usize;
    let cy = |v: i32| v.clamp(0, img.h as i32) as usize;
    (
        cx(x),
        cy(y),
        cx(x.saturating_add(w)),
        cy(y.saturating_add(h)),
    )
}

/// Rect rempli d'une couleur B, G, R (infobulle posée sur le coffre, case vidée…).
pub fn tooltip(img: &Bgr, rect: [i32; 4], bgr: [u8; 3]) -> Bgr {
    let mut out = img.clone();
    let (x0, y0, x1, y1) = clip(img, rect);
    let w = img.w as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let i = (y * w + x) * 3;
            out.data[i..i + 3].copy_from_slice(&bgr);
        }
    }
    out
}

/// Contenu de la grille `g` glissé de `dy` px dans sa fenêtre visible (portage de `_scrolled_px`) :
/// `dy` > 0 remonte le contenu (défilement vers le bas), la dernière ligne est répétée en bas ;
/// `dy` < 0 le descend, la première ligne est répétée en haut. Colonnes `⌊x⌋ − 2 .. ⌊x + cols·cell⌋ + 2`.
pub fn scroll_px(img: &Bgr, g: &Grid, dy: i32) -> Bgr {
    let mut out = img.clone();
    let x0 = (g.x.trunc() as i64 - 2).clamp(0, img.w as i64) as usize;
    let x1 = ((g.x + g.cols as f64 * g.cell).trunc() as i64 + 2).clamp(0, img.w as i64) as usize;
    let vt = g.visible_top.clamp(0, img.h as i32);
    let vb = g.visible_bottom.clamp(0, img.h as i32);
    if x1 <= x0 || vb <= vt {
        return out;
    }
    let w = img.w as usize;
    for y in vt..vb {
        let src = (y + dy).clamp(vt, vb - 1) as usize;
        let (d, s) = ((y as usize * w + x0) * 3, (src * w + x0) * 3);
        let n = (x1 - x0) * 3;
        out.data[d..d + n].copy_from_slice(&img.data[s..s + n]);
    }
    out
}

/// Chaque valeur augmentée de `k`, bornée à 0..255 (éclairage qui change).
pub fn brighten(img: &Bgr, k: i16) -> Bgr {
    img.map(|v| (v as i16 + k).clamp(0, 255) as u8)
}

/// Générateur xorshift64 (déterministe, sans dépendance).
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

/// Coffre fermé (portage de `_closed_scene`) : à la place des grilles, lignes 200..880 et colonnes
/// 340..1180, le décor du jeu imité par un bruit 40..199 flouté (σ = 12), sans grille. Même graine,
/// même image (générateur xorshift, pas celui de numpy).
pub fn closed_scene(img: &Bgr, seed: u64) -> Bgr {
    const SIGMA: f32 = 12.0;
    const MARGIN: i32 = 48; // rayon du noyau de rr-vision (8σ + 1 points) : bord du flou hors zone
    let mut out = img.clone();
    let (x0, y0, x1, y1) = clip(img, [340, 200, 1180 - 340, 880 - 200]);
    if x1 <= x0 || y1 <= y0 {
        return out;
    }
    let (bx0, by0, bx1, by1) = clip(
        img,
        [
            x0 as i32 - MARGIN,
            y0 as i32 - MARGIN,
            (x1 - x0) as i32 + 2 * MARGIN,
            (y1 - y0) as i32 + 2 * MARGIN,
        ],
    );
    let (bw, bh) = (bx1 - bx0, by1 - by0);
    let mut rng = XorShift((seed ^ 0x9E37_79B9_7F4A_7C15) | 1);
    let noise: Vec<f32> = (0..bw * bh * 3)
        .map(|_| (40 + rng.next() % 160) as f32)
        .collect();
    let world = gaussian_blur(&BgrF32::new(bw as u32, bh as u32, noise), SIGMA);
    let w = img.w as usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let s = ((y - by0) * bw + (x - bx0)) * 3;
            let d = (y * w + x) * 3;
            for c in 0..3 {
                out.data[d + c] = world.data[s + c].round_ties_even().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// Motif régulier sans inventaire (portage de `tiling` de `test_review_fixes.py`) : fond 40, une
/// ligne et une colonne à 70 tous les `cell` px.
pub fn tiling(h: u32, w: u32, cell: u32) -> Bgr {
    let cell = cell.max(1);
    let mut data = Vec::with_capacity(w as usize * h as usize * 3);
    for y in 0..h {
        for x in 0..w {
            let v = if y % cell == 0 || x % cell == 0 {
                70
            } else {
                40
            };
            data.extend_from_slice(&[v; 3]);
        }
    }
    Bgr::new(w, h, data)
}
