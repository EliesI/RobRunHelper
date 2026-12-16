//! Suivi du défilement (portage de `pipeline.track_band`) : glissement vertical du contenu d'une
//! fenêtre de grille entre deux images en gris, sans rechercher la grille.

use crate::image::Gray;

/// Corrélation minimale pour suivre un défilement sans rechercher la grille.
pub const TRACK_MIN: f64 = 0.85;

/// Glissement vertical (px) du contenu d'une fenêtre de grille entre deux images en gris découpées à
/// la fenêtre (~1 ms), ou `None` si incertain. Une bande du milieu de l'ancienne image (`ref_`) est
/// retrouvée dans la nouvelle (`cur`) ; à égalité (rangées vides identiques, à 0,01 près), le plus
/// proche de `expect` l'emporte. Avec `radius`, on cherche d'abord à ±`radius` px de `expect` (bien
/// plus rapide), puis partout si le pic n'est pas net dans cette zone. Positif : le contenu descend.
///
/// Bande uniforme (écart type < 2) : `Some(0.0)`. Tailles différentes, bande plus basse que trois
/// cases utiles ou plus étroite qu'une case : `None`.
///
/// La corrélation (`TM_CCOEFF_NORMED` d'OpenCV) est calculée exactement en entiers ; une fenêtre
/// uniforme vaut 0, comme dans OpenCV.
pub fn track_band(
    ref_: &Gray,
    cur: &Gray,
    cell: f32,
    expect: f32,
    radius: Option<f32>,
) -> Option<f32> {
    let (cell, expect) = (cell as f64, expect as f64);
    let h = ref_.h.min(cur.h) as usize;
    // int() du Python : troncature (valeurs positives)
    let m = (0.4 * h as f64).min(3.0 * cell) as usize;
    if ((h - 2 * m) as f64) < cell
        || (ref_.w as f64) < cell
        || ref_.w != cur.w
        || ref_.h != cur.h
    {
        return None;
    }
    let w = ref_.w as usize;
    let th = h - 2 * m;
    let tpl = Template::new(&ref_.data[m * w..(h - m) * w], w, th);
    if tpl.flat() {
        return Some(0.0);
    }
    let mut lo = 0usize;
    let mut res: Option<Vec<f32>> = None;
    if let Some(radius) = radius {
        let r = radius as f64;
        let lo_n = ((m as f64 + expect - r).trunc() as i64).max(0);
        let hi_n = ((m as f64 + expect + r).trunc() as i64 + 1).min(2 * m as i64);
        if hi_n - lo_n >= 3 {
            let (lo_n, hi_n) = (lo_n as usize, hi_n as usize);
            let narrow = tpl.correlate(cur, lo_n, hi_n + th);
            let (best, at) = argmax(&narrow);
            // pic hors de la zone : recherche complète
            if best as f64 >= TRACK_MIN && at != 0 && at != narrow.len() - 1 {
                lo = lo_n;
                res = Some(narrow);
            }
        }
    }
    let res = res.unwrap_or_else(|| tpl.correlate(cur, 0, h));
    let (best, _) = argmax(&res);
    if (best as f64) < TRACK_MIN {
        return None;
    }
    // comparaison de numpy : tableau float32 contre un scalaire Python, faite en float32
    let floor = (best as f64 - 0.01) as f32;
    let dist = |i: usize| ((i + lo) as f64 - m as f64 - expect).abs();
    let i = (0..res.len())
        .filter(|&i| res[i] >= floor)
        .fold(None::<usize>, |acc, i| match acc {
            Some(j) if dist(j) <= dist(i) => Some(j),
            _ => Some(i),
        })
        .expect("le maximum est dans la liste");
    // précision sous-pixel (parabole sur le pic) : le défilement du jeu n'est pas toujours entier
    let mut frac = 0.0f32;
    if 0 < i && i < res.len() - 1 {
        let (a, b, c) = (res[i - 1], res[i], res[i + 1]);
        let den = a - 2.0 * b + c;
        if den < 0.0 {
            frac = (0.5 * (a - c) / den).clamp(-0.5, 0.5);
        }
    }
    Some(((i + lo) as f64 + frac as f64 - m as f64) as f32)
}

/// Premier maximum (valeur, indice), comme `argmax` de numpy.
fn argmax(v: &[f32]) -> (f32, usize) {
    let mut best = (v[0], 0);
    for (i, &x) in v.iter().enumerate().skip(1) {
        if x > best.0 {
            best = (x, i);
        }
    }
    best
}

/// Gabarit (bande du milieu de l'image de référence) et ses sommes.
struct Template<'a> {
    data: &'a [u8],
    w: usize,
    h: usize,
    sum: i128,
    /// N·Σt² − (Σt)², N = w·h
    var_n: i128,
}

impl<'a> Template<'a> {
    fn new(data: &'a [u8], w: usize, h: usize) -> Self {
        let (s, s2) = sums(data);
        let n = (w * h) as i128;
        Template {
            data,
            w,
            h,
            sum: s,
            var_n: n * s2 - s * s,
        }
    }

    /// Écart type < 2 (`tpl.std() < 2`, écart type de population) : N·Σt² − (Σt)² < 4·N².
    fn flat(&self) -> bool {
        let n = (self.w * self.h) as i128;
        self.var_n < 4 * n * n
    }

    /// Corrélation normée centrée du gabarit avec chaque fenêtre de `cur` dont les lignes sont dans
    /// [y0, y1) : `y1 − y0 − h + 1` valeurs, en float32 comme `cv2.matchTemplate`.
    fn correlate(&self, cur: &Gray, y0: usize, y1: usize) -> Vec<f32> {
        let (w, th) = (self.w, self.h);
        let rows: Vec<&[u8]> = (y0..y1).map(|y| &cur.data[y * w..(y + 1) * w]).collect();
        let row_sums: Vec<(i128, i128)> = rows.iter().map(|r| sums(r)).collect();
        let n = (w * th) as i128;
        let tpl_rows: Vec<&[u8]> = self.data.chunks_exact(w).collect();
        let count = rows.len() + 1 - th;
        let (mut sw, mut sw2) = row_sums[..th]
            .iter()
            .fold((0i128, 0i128), |a, s| (a.0 + s.0, a.1 + s.1));
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            if k > 0 {
                sw += row_sums[k + th - 1].0 - row_sums[k - 1].0;
                sw2 += row_sums[k + th - 1].1 - row_sums[k - 1].1;
            }
            let var_w = n * sw2 - sw * sw;
            if var_w <= 0 {
                out.push(0.0);
                continue;
            }
            let cross: u64 = rows[k..k + th]
                .iter()
                .zip(&tpl_rows)
                .map(|(a, b)| dot(a, b) as u64)
                .sum();
            let num = n * cross as i128 - sw * self.sum;
            let den = (var_w as f64).sqrt() * (self.var_n as f64).sqrt();
            out.push((num as f64 / den) as f32);
        }
        out
    }
}

/// (Σx, Σx²) d'une suite d'octets.
fn sums(v: &[u8]) -> (i128, i128) {
    let (s, s2) = v.iter().fold((0u64, 0u64), |a, &x| {
        let x = x as u64;
        (a.0 + x, a.1 + x * x)
    });
    (s as i128, s2 as i128)
}

/// Produit scalaire de deux lignes (≤ 66 000 px par ligne sans débordement).
fn dot(a: &[u8], b: &[u8]) -> u32 {
    a.iter().zip(b).map(|(&x, &y)| x as u32 * y as u32).sum()
}
