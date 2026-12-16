//! Mesures rapides sur l'image (~1 ms), sans rechercher les grilles : fermeture du coffre (écart des
//! miniatures, structure de la grille, verdict) et changement du contenu des grilles (blocs de 8).
//! Portage de `pipeline.Scanner` (`_work`, `_thumb`, `_regions`, `_diff`, `_structure`, `_judge`) et
//! de `change.FrameGate`. Tout est en pixels de travail (image ramenée à [`WORK_HEIGHT`]).

use std::sync::Arc;
use rr_vision::image::{resize_area, resize_linear};
use rr_vision::segment::Grid;
use rr_vision::{Bgr, Gray, Kind};

use crate::consts::{BLOCK, CHANGE_THRESHOLD, CLOSE_DIFF, STRUCTURE_MIN, WORK_HEIGHT};

/// Image de travail : ramenée à [`WORK_HEIGHT`] px de haut (réglages calibrés en 1080p), son gris,
/// et le facteur appliqué (`scale` = hauteur de travail / hauteur d'origine).
#[derive(Debug, Clone, PartialEq)]
pub struct Work {
    pub img: Arc<Bgr>,
    pub gray: Arc<Gray>,
    pub scale: f32,
}

/// Image de travail (portage de `Scanner._work`) : à 1 % près de [`WORK_HEIGHT`], l'image telle
/// quelle et `scale` = 1 ; plus grande, réduite par aires ; plus petite, agrandie (`resize_linear`,
/// `cv2.INTER_LINEAR`).
pub fn to_work(img: &Bgr) -> Work {
    match work_size(img) {
        None => Work {
            gray: Arc::new(img.to_gray()),
            img: Arc::new(img.clone()),
            scale: 1.0,
        },
        Some(s) => resized(img, s),
    }
}

/// [`to_work`] d'une image dont le gris est déjà fait (image entière du fil de capture) : à la
/// bonne hauteur, l'image et son gris sont partagés, sans copie ni conversion.
pub fn to_work_shared(img: &Arc<Bgr>, gray: &Arc<Gray>) -> Work {
    match work_size(img) {
        None => Work {
            img: img.clone(),
            gray: gray.clone(),
            scale: 1.0,
        },
        Some(s) => resized(img, s),
    }
}

/// Taille et échelle de l'image de travail, `None` si l'image est déjà à 1 % de [`WORK_HEIGHT`].
fn work_size(img: &Bgr) -> Option<(u32, u32, f64)> {
    let scale = WORK_HEIGHT as f64 / img.h as f64;
    if (scale - 1.0).abs() <= 0.01 {
        return None;
    }
    // taille de cv2.resize(fx=fy=scale) : arrondi au plus proche
    Some((
        (img.w as f64 * scale).round_ties_even().max(1.0) as u32,
        (img.h as f64 * scale).round_ties_even().max(1.0) as u32,
        scale,
    ))
}

fn resized(img: &Bgr, (w, h, scale): (u32, u32, f64)) -> Work {
    let img = if scale < 1.0 {
        resize_area(img, w, h)
    } else {
        resize_linear(img, w, h)
    };
    Work {
        gray: Arc::new(img.to_gray()),
        img: Arc::new(img),
        scale: scale as f32,
    }
}

/// Miniature 24x36 (largeur × hauteur) en gris d'une zone de grilles, en flottant.
pub type Thumb = Vec<f32>;

/// Zone des grilles affichées et sa miniature au moment de l'analyse.
#[derive(Debug, Clone, PartialEq)]
pub struct Region {
    /// x0, y0, x1, y1 (bornes exclues à droite et en bas)
    pub rect: [i32; 4],
    pub thumb: Thumb,
}

/// Miniature 24x36 de la zone `rect` (x0, y0, x1, y1) : gris réduit par aires (`Scanner._thumb`).
fn thumb(g: &Gray, rect: [i32; 4]) -> Thumb {
    let [x0, y0, x1, y1] = rect;
    let crop = g.crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
    resize_area(&crop, 24, 36)
        .data
        .into_iter()
        .map(f32::from)
        .collect()
}

/// Zones des grilles (portage de `Scanner._regions`) : rect `(max(0, ⌊x⌋), max(0, haut visible),
/// min(w, ⌊x + cols·cell⌋), min(h, bas visible))`, gardé si ses deux côtés dépassent 8 px.
pub fn regions(g: &Gray, grids: &[Grid]) -> Vec<Region> {
    let (w, h) = (g.w as i32, g.h as i32);
    grids
        .iter()
        .filter_map(|gr| {
            let rect = [
                (gr.x.trunc() as i32).max(0),
                gr.visible_top.max(0),
                ((gr.x + gr.cols as f64 * gr.cell).trunc() as i32).min(w),
                gr.visible_bottom.min(h),
            ];
            (rect[2] - rect[0] > 8 && rect[3] - rect[1] > 8).then(|| Region {
                rect,
                thumb: thumb(g, rect),
            })
        })
        .collect()
}

/// Miniatures des mêmes zones dans une autre image (même taille que celle des zones).
pub fn thumbs_of(g: &Gray, regs: &[Region]) -> Vec<Thumb> {
    regs.iter().map(|r| thumb(g, r.rect)).collect()
}

/// Écart entre deux jeux de miniatures (portage de `Scanner._diff`) : moyenne, sur les zones, de
/// l'écart absolu moyen ; 0 sans zone. Une infobulle ne change qu'un coin (≈ 1), un coffre fermé ≈ 60.
pub fn diff(a: &[Thumb], b: &[Thumb]) -> f32 {
    let per: Vec<f64> = a
        .iter()
        .zip(b)
        .map(|(x, y)| {
            let s: f64 = x.iter().zip(y).map(|(p, q)| (p - q).abs() as f64).sum();
            s / x.len().max(1) as f64
        })
        .collect();
    if per.is_empty() {
        return 0.0;
    }
    (per.iter().sum::<f64>() / per.len() as f64) as f32
}

/// Part des rangées de pixels où les lignes verticales entre colonnes sont visibles (portage exact de
/// `Scanner._structure`, ~1 ms). Elles restent quand on fait défiler le coffre ou qu'on prend un
/// objet ; elles disparaissent quand il se ferme. 0 si aucune grille n'est mesurable.
pub fn structure(g: &Gray, grids: &[Grid]) -> f32 {
    let (w, h) = (g.w as i32, g.h as i32);
    let mut covs: Vec<f64> = Vec::new();
    for gr in grids {
        let (y0, y1) = ((gr.visible_top + 4).max(0), (gr.visible_bottom - 4).min(h));
        if y1 - y0 < 10 {
            continue;
        }
        for k in 1..gr.cols {
            let xi = (gr.x + k as f64 * gr.cell).round_ties_even() as i32;
            if xi - 6 < 0 || xi + 7 > w {
                continue;
            }
            let mut hits = 0usize;
            for y in y0..y1 {
                let row = g.row(y as u32);
                // bande de 13 px centrée sur le séparateur (colonne 6)
                let px = |c: i32| row[(xi - 6 + c) as usize] as i16;
                let line = [5, 6, 7].iter().any(|&c| {
                    [2, 3].iter().any(|&d| {
                        let (a, l, r) = (px(c), px(c - d), px(c + d));
                        (2 * a - l - r).abs() > 12
                            && (a - l).signum() == (a - r).signum()
                            && (l - r).abs() < 12
                    })
                });
                hits += line as usize;
            }
            covs.push(hits as f64 / (y1 - y0) as f64);
        }
    }
    if covs.is_empty() {
        return 0.0;
    }
    (covs.iter().sum::<f64>() / covs.len() as f64) as f32
}

/// Verdict sur une image, coffre affiché.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Coffre fermé : tout effacer.
    Closed,
    /// Toujours ouvert. `refresh` : les miniatures de l'image deviennent la nouvelle référence ;
    /// `force` : contenu changé sous une grille intacte (défilement, objet pris), analyse suivante
    /// forcée ; `suspect` : écart au-delà du seuil, une seconde image pareille fermera.
    Keep {
        refresh: bool,
        force: bool,
        suspect: bool,
    },
}

/// Coffre fermé ? (portage de `Scanner._judge`). `diff` : écart des miniatures à la référence ;
/// `structure` : structure de l'image courante ; `cov_ref` : structure au moment de l'analyse ;
/// `suspect` : verdict `suspect` de l'image précédente.
///
/// Structure assez visible (`cov_ref` ≥ [`STRUCTURE_MIN`]) et gros écart : fermé si la grille a
/// disparu (`structure` < `cov_ref` / 2), sinon défilement ou contenu modifié. Sinon il faut deux
/// images de suite au-delà de [`CLOSE_DIFF`] (un vrai fondu continue, quelqu'un qui passe derrière le
/// panneau non), sauf écart énorme (> 2·[`CLOSE_DIFF`]) ; les petits écarts (≤ [`CLOSE_DIFF`] / 2,
/// éclairage, décor) deviennent la nouvelle référence.
pub fn judge(diff: f32, structure: f32, cov_ref: f32, suspect: bool) -> Verdict {
    if diff > CLOSE_DIFF && cov_ref >= STRUCTURE_MIN {
        let intact = structure >= 0.5 * cov_ref;
        if !intact {
            return Verdict::Closed; // la grille a disparu : fermé
        }
        // gros changement mais grille intacte : défilement ou contenu modifié, pas une fermeture
        return Verdict::Keep {
            refresh: true,
            force: true,
            suspect: false,
        };
    }
    if diff > 2.0 * CLOSE_DIFF || (diff > CLOSE_DIFF && suspect) {
        return Verdict::Closed;
    }
    Verdict::Keep {
        refresh: diff <= CLOSE_DIFF / 2.0,
        force: false,
        suspect: diff > CLOSE_DIFF,
    }
}

/// Miniature des grilles pour détecter un changement de contenu (`FrameGate`) : disposition
/// `(type, x, y, case arrondis, cols, rows)` de chaque grille, et zones 48x72 en couleur collées en
/// largeur (1x1 noir sans grille).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateThumb {
    layout: Vec<(Kind, i32, i32, i32, u32, u32)>,
    w: u32,
    h: u32,
    px: Vec<i16>,
}

/// Miniature de changement des grilles (première moitié de `FrameGate.changed`). Une zone vide
/// (grille hors de l'image) donne une part noire.
pub fn gate_thumb(img: &Bgr, grids: &[Grid]) -> GateThumb {
    const PW: usize = 48;
    const PH: usize = 72;
    let rnd = |v: f64| v.round_ties_even() as i32;
    let layout = grids
        .iter()
        .map(|g| (g.kind, rnd(g.x), rnd(g.y), rnd(g.cell), g.cols, g.rows))
        .collect();
    if grids.is_empty() {
        return GateThumb {
            layout,
            w: 1,
            h: 1,
            px: vec![0; 3],
        };
    }
    let n = grids.len();
    let mut px = vec![0i16; PH * PW * n * 3];
    for (i, g) in grids.iter().enumerate() {
        // découpage numpy : bornes tronquées, coupées à l'image
        let x0 = (g.x.max(0.0) as i64).min(img.w as i64);
        let y0 = (g.visible_top.max(0) as i64).min(img.h as i64);
        let x1 = ((g.x + g.cols as f64 * g.cell) as i64).clamp(0, img.w as i64);
        let y1 = (g.visible_bottom as i64).clamp(0, img.h as i64);
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let crop = img.crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
        let part = resize_area(&crop, PW as u32, PH as u32);
        for y in 0..PH {
            let dst = (y * PW * n + i * PW) * 3;
            let src = y * PW * 3;
            for (d, &s) in px[dst..dst + PW * 3]
                .iter_mut()
                .zip(&part.data[src..src + PW * 3])
            {
                *d = s as i16;
            }
        }
    }
    GateThumb {
        layout,
        w: (PW * n) as u32,
        h: PH as u32,
        px,
    }
}

/// Le contenu des grilles a-t-il changé depuis `prev` ? (seconde moitié de `FrameGate.changed`).
/// Première image, autre disposition ou autre taille : oui. Toujours aucune grille (`grids_empty`) :
/// non. Sinon, par blocs de [`BLOCK`] px (≈ une case) : un seul objet pris ou déplacé suffit, au-delà
/// de [`CHANGE_THRESHOLD`] d'écart moyen.
pub fn gate_changed(prev: Option<&GateThumb>, cur: &GateThumb, grids_empty: bool) -> bool {
    let Some(prev) = prev else { return true };
    if prev.layout != cur.layout || prev.w != cur.w || prev.h != cur.h {
        return true;
    }
    if grids_empty {
        return false; // toujours aucun inventaire ouvert
    }
    let (w, h, b) = (cur.w as usize, cur.h as usize, BLOCK as usize);
    let (bw, bh) = (w / b, h / b);
    let mut sums = vec![0u64; bw * bh];
    for y in 0..bh * b {
        for x in 0..bw * b {
            let i = (y * w + x) * 3;
            let d: u64 = (0..3)
                .map(|c| (prev.px[i + c] - cur.px[i + c]).unsigned_abs() as u64)
                .sum();
            sums[(y / b) * bw + x / b] += d;
        }
    }
    let per_block = (b * b * 3) as f64;
    sums.iter()
        .any(|&s| s as f64 / per_block > CHANGE_THRESHOLD as f64)
}
