//! Images en mémoire et opérations de base, équivalentes à celles d'OpenCV utilisées par le Python :
//! `cvtColor(BGR2GRAY)`, `resize(INTER_AREA)` et `GaussianBlur` (noyau de `getGaussianKernel`,
//! bord `BORDER_REFLECT_101`). Écarts mesurés contre OpenCV dans `tests/golden.rs`.

use std::path::Path;

use crate::Result;

/// Image `w`×`h` à `C` canaux entrelacés, ligne par ligne.
#[derive(Debug, Clone, PartialEq)]
pub struct Img<T, const C: usize> {
    pub w: u32,
    pub h: u32,
    pub data: Vec<T>,
}

/// Image couleur dans l'ordre d'OpenCV : B, G, R.
pub type Bgr = Img<u8, 3>;
/// Niveaux de gris sur 8 bits.
pub type Gray = Img<u8, 1>;
/// Niveaux de gris en flottant.
pub type GrayF32 = Img<f32, 1>;
/// Couleur B, G, R en flottant (vues du matcher).
pub type BgrF32 = Img<f32, 3>;

impl<T: Copy, const C: usize> Img<T, C> {
    /// Image à partir de ses données entrelacées (`w × h × C` valeurs).
    pub fn new(w: u32, h: u32, data: Vec<T>) -> Self {
        assert_eq!(
            data.len(),
            w as usize * h as usize * C,
            "taille des données"
        );
        Img { w, h, data }
    }

    /// Valeurs des `C` canaux du pixel (x, y).
    pub fn pixel(&self, x: u32, y: u32) -> &[T] {
        let i = (y as usize * self.w as usize + x as usize) * C;
        &self.data[i..i + C]
    }

    /// Une ligne entière (`w × C` valeurs).
    pub fn row(&self, y: u32) -> &[T] {
        let n = self.w as usize * C;
        &self.data[y as usize * n..(y as usize + 1) * n]
    }

    /// Zone [x, x+w) × [y, y+h), coupée aux bords de l'image comme un découpage numpy.
    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Self {
        let (x0, y0) = (x.min(self.w), y.min(self.h));
        let (x1, y1) = (
            x.saturating_add(w).min(self.w),
            y.saturating_add(h).min(self.h),
        );
        let mut data = Vec::with_capacity(((x1 - x0) * (y1 - y0)) as usize * C);
        for yy in y0..y1 {
            let r = self.row(yy);
            data.extend_from_slice(&r[x0 as usize * C..x1 as usize * C]);
        }
        Img {
            w: x1 - x0,
            h: y1 - y0,
            data,
        }
    }

    /// Conversion de chaque valeur (par exemple u8 → f32).
    pub fn map<U: Copy>(&self, f: impl Fn(T) -> U) -> Img<U, C> {
        Img {
            w: self.w,
            h: self.h,
            data: self.data.iter().map(|&v| f(v)).collect(),
        }
    }
}

impl<const C: usize> Img<u8, C> {
    /// Copie en flottant.
    pub fn to_f32(&self) -> Img<f32, C> {
        self.map(f32::from)
    }
}

impl Bgr {
    /// Charge une image (PNG, JPEG, WebP) ; l'alpha éventuel est ignoré, comme `cv2.imread`.
    pub fn load(path: impl AsRef<Path>) -> Result<Bgr> {
        let rgb = ::image::open(path)?.into_rgb8();
        let (w, h) = rgb.dimensions();
        let mut data = rgb.into_raw();
        for p in data.as_chunks_mut::<3>().0 {
            p.swap(0, 2);
        }
        Ok(Img { w, h, data })
    }

    /// Niveaux de gris d'OpenCV 5 (`COLOR_BGR2GRAY` sur 8 bits) : 0,299 R + 0,587 G + 0,114 B en
    /// virgule fixe sur 15 bits, arrondi au plus proche (identique à OpenCV 5.1 sur 300 000 couleurs ;
    /// OpenCV 4 utilisait 14 bits et diffère d'un niveau sur ~0,2 % des couleurs).
    pub fn to_gray(&self) -> Gray {
        const SHIFT: u32 = 15;
        const B: u32 = 3735;
        const G: u32 = 19235;
        const R: u32 = 9798;
        let data = self
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| {
                ((p[0] as u32 * B + p[1] as u32 * G + p[2] as u32 * R + (1 << (SHIFT - 1)))
                    >> SHIFT) as u8
            })
            .collect();
        Img {
            w: self.w,
            h: self.h,
            data,
        }
    }
}

/// Type de valeur d'une image redimensionnable : u8 (résultat arrondi) ou f32.
pub trait Sample: Copy + Default {
    /// Calculs en virgule fixe sur 11 bits dans l'interpolation linéaire d'OpenCV (8 bits seulement).
    const FIXED: bool;
    fn to_f64(self) -> f64;
    fn from_f64(v: f64) -> Self;
}

impl Sample for u8 {
    const FIXED: bool = true;
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64(v: f64) -> Self {
        v.round_ties_even().clamp(0.0, 255.0) as u8
    }
}

impl Sample for f32 {
    const FIXED: bool = false;
    fn to_f64(self) -> f64 {
        self as f64
    }
    fn from_f64(v: f64) -> Self {
        v as f32
    }
}

/// Équivalent de `cv2.resize(src, (w, h), interpolation=cv2.INTER_AREA)`.
///
/// Réduction sur les deux axes : moyenne pondérée par la surface recouverte (table de
/// `computeResizeAreaTab`). Agrandissement sur au moins un axe : OpenCV passe à une interpolation
/// linéaire « par aires » (deux points par axe), reproduite ici, en virgule fixe pour u8.
pub fn resize_area<T: Sample, const C: usize>(src: &Img<T, C>, w: u32, h: u32) -> Img<T, C> {
    assert!(src.w > 0 && src.h > 0 && w > 0 && h > 0, "image vide");
    // comme OpenCV : facteur = 1 / (dst / src), pas src / dst (l'arrondi décide de floor(d × facteur))
    let (sx, sy) = (
        1.0 / (w as f64 / src.w as f64),
        1.0 / (h as f64 / src.h as f64),
    );
    if sx >= 1.0 && sy >= 1.0 {
        resize_true_area(src, w, h, sx, sy)
    } else {
        resize_linear_area(src, w, h, sx, sy)
    }
}

/// `cv2.resize(INTER_AREA)` passe en vraie moyenne par aires seulement si les deux axes sont
/// réduits (ou gardés) ; sinon, interpolation linéaire « par aires » sur les deux axes.
pub(crate) fn area_mode(sw: u32, sh: u32, w: u32, h: u32) -> bool {
    1.0 / (w as f64 / sw as f64) >= 1.0 && 1.0 / (h as f64 / sh as f64) >= 1.0
}

/// Poids d'un axe de `resize_area` en flottant : (destination, source, poids), destinations
/// croissantes. `area` : mode choisi par `area_mode` pour l'image entière.
pub(crate) fn axis_taps(ssize: u32, dsize: u32, area: bool) -> Vec<(usize, usize, f32)> {
    let scale = 1.0 / (dsize as f64 / ssize as f64);
    if area {
        area_tab(ssize as usize, dsize as usize, scale)
            .into_iter()
            .map(|t| (t.d, t.s, t.a as f32))
            .collect()
    } else {
        linear_area_taps(ssize as usize, dsize as usize, scale)
            .into_iter()
            .enumerate()
            .flat_map(|(d, (s, f))| [(d, s, 1.0 - f), (d, (s + 1).min(ssize as usize - 1), f)])
            .collect()
    }
}

/// Une contribution : pixel destination `d`, pixel source `s`, poids `a`.
struct Tap {
    d: usize,
    s: usize,
    a: f64,
}

/// Table de `computeResizeAreaTab` (OpenCV) pour un axe.
fn area_tab(ssize: usize, dsize: usize, scale: f64) -> Vec<Tap> {
    let mut tab = Vec::with_capacity(ssize * 2);
    for d in 0..dsize {
        let fs1 = d as f64 * scale;
        let fs2 = fs1 + scale;
        let cell = scale.min(ssize as f64 - fs1);
        let mut s2 = fs2.floor() as i64;
        s2 = s2.min(ssize as i64 - 1);
        let s1 = (fs1.ceil() as i64).min(s2);
        if s1 as f64 - fs1 > 1e-3 {
            tab.push(Tap {
                d,
                s: (s1 - 1) as usize,
                a: (s1 as f64 - fs1) / cell,
            });
        }
        for s in s1..s2 {
            tab.push(Tap {
                d,
                s: s as usize,
                a: 1.0 / cell,
            });
        }
        if fs2 - s2 as f64 > 1e-3 {
            tab.push(Tap {
                d,
                s: s2 as usize,
                a: (fs2 - s2 as f64).min(1.0).min(cell) / cell,
            });
        }
    }
    tab
}

fn resize_true_area<T: Sample, const C: usize>(
    src: &Img<T, C>,
    w: u32,
    h: u32,
    sx: f64,
    sy: f64,
) -> Img<T, C> {
    let (dw, dh) = (w as usize, h as usize);
    let xtab = area_tab(src.w as usize, dw, sx);
    let ytab = area_tab(src.h as usize, dh, sy);
    let mut acc = vec![0f64; dw * dh * C];
    let mut line = vec![0f64; dw * C];
    let mut last_row = usize::MAX;
    for t in &ytab {
        if t.s != last_row {
            line.iter_mut().for_each(|v| *v = 0.0);
            let row = src.row(t.s as u32);
            for xt in &xtab {
                for c in 0..C {
                    line[xt.d * C + c] += row[xt.s * C + c].to_f64() * xt.a;
                }
            }
            last_row = t.s;
        }
        let out = &mut acc[t.d * dw * C..(t.d + 1) * dw * C];
        for (o, v) in out.iter_mut().zip(&line) {
            *o += v * t.a;
        }
    }
    Img {
        w,
        h,
        data: acc.into_iter().map(T::from_f64).collect(),
    }
}

/// Indices et poids (s, 1 − f, f) de l'interpolation linéaire « par aires » d'OpenCV pour un axe.
fn linear_area_taps(ssize: usize, dsize: usize, scale: f64) -> Vec<(usize, f32)> {
    let inv = dsize as f64 / ssize as f64;
    (0..dsize)
        .map(|d| {
            let mut s = (d as f64 * scale).floor() as i64;
            let f = ((d + 1) as f64 - (s + 1) as f64 * inv) as f32;
            let mut f = if f <= 0.0 { 0.0 } else { f - f.floor() };
            if s < 0 {
                s = 0;
                f = 0.0;
            }
            if s >= ssize as i64 - 1 {
                s = ssize as i64 - 1;
                f = 0.0;
            }
            (s as usize, f)
        })
        .collect()
}

fn resize_linear_area<T: Sample, const C: usize>(
    src: &Img<T, C>,
    w: u32,
    h: u32,
    sx: f64,
    sy: f64,
) -> Img<T, C> {
    let xt = linear_area_taps(src.w as usize, w as usize, sx);
    let yt = linear_area_taps(src.h as usize, h as usize, sy);
    resize_with_taps(src, w, h, &xt, &yt)
}

/// Indices et poids (s, f) de `INTER_LINEAR` d'OpenCV pour un axe : centres de pixels alignés,
/// `fx = (d + 0,5) × scale − 0,5` en float32, bords répétés.
fn linear_taps(ssize: usize, dsize: usize) -> Vec<(usize, f32)> {
    let scale = 1.0 / (dsize as f64 / ssize as f64);
    (0..dsize)
        .map(|d| {
            let fx = ((d as f64 + 0.5) * scale - 0.5) as f32;
            let mut s = fx.floor() as i64;
            let mut f = fx - s as f32;
            if s < 0 {
                s = 0;
                f = 0.0;
            }
            if s >= ssize as i64 - 1 {
                s = ssize as i64 - 1;
                f = 0.0;
            }
            (s as usize, f)
        })
        .collect()
}

/// Équivalent de `cv2.resize(src, (w, h), interpolation=cv2.INTER_LINEAR)` (sert à agrandir les
/// petits écrans jusqu'à la hauteur de travail). Virgule fixe sur 11 bits pour u8, comme OpenCV ;
/// écart ≤ 1 niveau mesuré contre OpenCV 5.1 (`tests/core_needs.rs`).
pub fn resize_linear<T: Sample, const C: usize>(src: &Img<T, C>, w: u32, h: u32) -> Img<T, C> {
    assert!(src.w > 0 && src.h > 0 && w > 0 && h > 0, "image vide");
    let xt = linear_taps(src.w as usize, w as usize);
    let yt = linear_taps(src.h as usize, h as usize);
    resize_with_taps(src, w, h, &xt, &yt)
}

/// Interpolation linéaire séparable à deux points par axe (`(s, f)` : pixels s et s + 1, poids
/// 1 − f et f), passe horizontale puis verticale comme `resizeGeneric_` d'OpenCV.
fn resize_with_taps<T: Sample, const C: usize>(
    src: &Img<T, C>,
    w: u32,
    h: u32,
    xt: &[(usize, f32)],
    yt: &[(usize, f32)],
) -> Img<T, C> {
    let (sw, sh, dw) = (src.w as usize, src.h as usize, w as usize);
    let mut data = Vec::with_capacity(dw * h as usize * C);
    if T::FIXED {
        // virgule fixe d'OpenCV : poids × 2048, passe horizontale entière, puis passe verticale comme
        // sa version vectorielle (`VResizeLinearVec_32s8u`), exacte sur les goldens
        const ONE: f32 = 2048.0;
        let hrow = |y: usize| -> Vec<i64> {
            let row = src.row(y as u32);
            let mut out = vec![0i64; dw * C];
            for (d, &(s, f)) in xt.iter().enumerate() {
                let (a0, a1) = (
                    ((1.0 - f) * ONE).round_ties_even() as i64,
                    (f * ONE).round_ties_even() as i64,
                );
                let s1 = (s + 1).min(sw - 1);
                for c in 0..C {
                    out[d * C + c] =
                        row[s * C + c].to_f64() as i64 * a0 + row[s1 * C + c].to_f64() as i64 * a1;
                }
            }
            out
        };
        for &(s, f) in yt {
            let (b0, b1) = (
                ((1.0 - f) * ONE).round_ties_even() as i64,
                (f * ONE).round_ties_even() as i64,
            );
            let (r0, r1) = (hrow(s), hrow((s + 1).min(sh - 1)));
            data.extend(r0.iter().zip(&r1).map(|(a, b)| {
                T::from_f64((((((a >> 4) * b0) >> 16) + (((b >> 4) * b1) >> 16) + 2) >> 2) as f64)
            }));
        }
    } else {
        let hrow = |y: usize| -> Vec<f32> {
            let row = src.row(y as u32);
            let mut out = vec![0f32; dw * C];
            for (d, &(s, f)) in xt.iter().enumerate() {
                let s1 = (s + 1).min(sw - 1);
                for c in 0..C {
                    out[d * C + c] = row[s * C + c].to_f64() as f32 * (1.0 - f)
                        + row[s1 * C + c].to_f64() as f32 * f;
                }
            }
            out
        };
        for &(s, f) in yt {
            let (r0, r1) = (hrow(s), hrow((s + 1).min(sh - 1)));
            data.extend(
                r0.iter()
                    .zip(&r1)
                    .map(|(a, b)| T::from_f64((a * (1.0 - f) + b * f) as f64)),
            );
        }
    }
    Img { w, h, data }
}

/// Pixel source de chaque pixel destination pour `INTER_NEAREST` sur un axe.
pub(crate) fn nearest_taps(ssize: u32, dsize: u32) -> Vec<usize> {
    let f = 1.0 / (dsize as f64 / ssize as f64);
    (0..dsize)
        .map(|i| ((i as f64 * f).floor() as usize).min(ssize as usize - 1))
        .collect()
}

/// Équivalent de `cv2.resize(src, (w, h), interpolation=cv2.INTER_NEAREST)` : pixel source
/// `min(floor(d × src / dst), src − 1)` sur chaque axe (formule historique d'OpenCV, vérifiée sous 5.1).
pub fn resize_nearest<T: Copy, const C: usize>(src: &Img<T, C>, w: u32, h: u32) -> Img<T, C> {
    assert!(src.w > 0 && src.h > 0, "image vide");
    let (xs, ys) = (nearest_taps(src.w, w), nearest_taps(src.h, h));
    let mut data = Vec::with_capacity(w as usize * h as usize * C);
    for &sy in &ys {
        let row = src.row(sy as u32);
        for &sx in &xs {
            data.extend_from_slice(&row[sx * C..sx * C + C]);
        }
    }
    Img { w, h, data }
}

/// Noyau gaussien d'OpenCV pour une image flottante : taille `round(8σ + 1) | 1`
/// (`createGaussianKernels` : 3σ de chaque côté pour 8 bits, 4σ sinon), valeurs de
/// `getGaussianKernel` normalisées à 1.
pub fn gaussian_kernel(sigma: f32) -> Vec<f32> {
    let n = ((sigma as f64 * 8.0 + 1.0).round_ties_even() as usize) | 1;
    let s2 = -0.5 / (sigma as f64 * sigma as f64);
    let half = (n - 1) as f64 * 0.5;
    let raw: Vec<f32> = (0..n)
        .map(|i| ((i as f64 - half).powi(2) * s2).exp() as f32)
        .collect();
    let sum: f64 = raw.iter().map(|&v| v as f64).sum();
    raw.into_iter().map(|v| (v as f64 / sum) as f32).collect()
}

/// Indice replié par `BORDER_REFLECT_101` (… 2 1 | 0 1 2 … n−1 | n−2 …).
pub(crate) fn reflect101(i: i64, n: i64) -> usize {
    if n == 1 {
        return 0;
    }
    let mut i = i;
    while i < 0 || i >= n {
        i = if i < 0 { -i } else { 2 * n - 2 - i };
    }
    i as usize
}

/// Équivalent de `cv2.GaussianBlur(src, (0, 0), sigma)` sur une image flottante : filtre séparable
/// (lignes puis colonnes), bord `BORDER_REFLECT_101`.
pub fn gaussian_blur<const C: usize>(src: &Img<f32, C>, sigma: f32) -> Img<f32, C> {
    if sigma <= 0.0 {
        return src.clone();
    }
    let k = gaussian_kernel(sigma);
    let r = (k.len() / 2) as i64;
    let (w, h) = (src.w as i64, src.h as i64);
    // passe horizontale sur une ligne bordée (table de repli calculée une fois) : chaque sortie
    // somme ses termes dans l'ordre du noyau, comme une boucle directe
    let stride = w as usize * C;
    let fold: Vec<usize> = (-r..w + r).map(|i| reflect101(i, w)).collect();
    let mut padded = vec![0f32; fold.len() * C];
    let mut tmp = vec![0f32; src.data.len()];
    for y in 0..h as usize {
        let row = src.row(y as u32);
        for (p, &sx) in padded.as_chunks_mut::<C>().0.iter_mut().zip(&fold) {
            p.copy_from_slice(&row[sx * C..sx * C + C]);
        }
        let t = &mut tmp[y * stride..(y + 1) * stride];
        for (j, &kv) in k.iter().enumerate() {
            for (tv, pv) in t.iter_mut().zip(&padded[j * C..j * C + stride]) {
                *tv += kv * pv;
            }
        }
    }
    let mut out = vec![0f32; src.data.len()];
    for y in 0..h {
        for (j, &kv) in k.iter().enumerate() {
            let sy = reflect101(y + j as i64 - r, h);
            let (o, t) = (
                &mut out[y as usize * stride..(y as usize + 1) * stride],
                &tmp[sy * stride..(sy + 1) * stride],
            );
            for (ov, tv) in o.iter_mut().zip(t) {
                *ov += kv * tv;
            }
        }
    }
    Img {
        w: src.w,
        h: src.h,
        data: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_sizes_like_opencv() {
        assert_eq!(gaussian_kernel(1.0).len(), 9);
        assert_eq!(gaussian_kernel(0.6).len(), 7);
        assert!((gaussian_kernel(1.0).iter().sum::<f32>() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn reflect101_folds() {
        assert_eq!(
            [-2, -1, 0, 4, 5, 6].map(|i| reflect101(i, 5)),
            [2, 1, 0, 4, 3, 2]
        );
    }

    #[test]
    fn crop_clamps() {
        let g = Gray::new(3, 2, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(g.crop(1, 1, 5, 5), Gray::new(2, 1, vec![5, 6]));
    }

    #[test]
    fn resize_nearest_like_opencv() {
        // valeurs relevées sous OpenCV 5.1 : 17 → 40 et 63 → 40 colonnes
        let g = GrayF32::new(17, 1, (0..17).map(|v| v as f32).collect());
        let out = resize_nearest(&g, 40, 1).data;
        assert_eq!(&out[..10], &[0., 0., 0., 1., 1., 2., 2., 2., 3., 3.]);
        assert_eq!(out[39], 16.0);
        let g = GrayF32::new(63, 1, (0..63).map(|v| v as f32).collect());
        let out = resize_nearest(&g, 40, 1).data;
        assert_eq!(&out[..8], &[0., 1., 3., 4., 6., 7., 9., 11.]);
        assert_eq!(out[39], 61.0);
    }

    #[test]
    fn resize_area_exact_halving() {
        let g = GrayF32::new(4, 2, vec![0., 2., 4., 6., 2., 4., 6., 8.]);
        assert_eq!(resize_area(&g, 2, 1).data, vec![2.0, 6.0]);
    }
}
