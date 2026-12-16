//! Reconnaissance d'un objet à partir de son icône, comparée aux sprites MetaForge (portage de
//! `matcher.py`).
//!
//! 1. On repère la zone occupée par l'icône dans la boîte (écart au fond en dégradé). Le jeu dessine
//!    les icônes avec une marge variable : le sprite (recadré sur son alpha) est mis à la taille de
//!    cette zone en largeur et en hauteur séparément : le jeu étire les icônes pour remplir la case.
//! 2. Le canal alpha sert de masque, privé des coins bas (loupe, quantité) : le fond de rareté
//!    n'intervient pas.
//! 3. Pré-tri sur des miniatures 24×24, puis affinage des meilleurs candidats : on fait varier les
//!    4 bords de la zone (deux tours) et on compare toutes les variantes à tous les candidats
//!    (corrélation de Pearson masquée), puis finition au pixel près.

use std::collections::{BTreeSet, HashMap};

use crate::catalog::Catalog;
use crate::consts::*;
use crate::image::{
    area_mode, axis_taps, gaussian_blur, gaussian_kernel, nearest_taps, reflect101, resize_area,
    Bgr, BgrF32, GrayF32, Img,
};
use crate::types::ItemBox;
use crate::Result;

/// Meilleure correspondance et la suivante (`None` : aucun objet).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Match {
    pub item_id: Option<String>,
    pub score: f32,
    pub second_id: Option<String>,
    pub second_score: f32,
}

impl Match {
    fn none() -> Match {
        Match {
            item_id: None,
            score: 0.0,
            second_id: None,
            second_score: 0.0,
        }
    }

    /// Avance sur le second, calculée en double comme le Python.
    fn margin(&self) -> f64 {
        self.score as f64 - self.second_score as f64
    }
}

/// Zone `(x, y, w, h)`.
type Rect = (i32, i32, i32, i32);
/// Zone `(x0, y0, x1, y1)`, bornes hautes exclues.
type Zone = (i32, i32, i32, i32);
/// Poids d'un axe de `resize_area` : (destination, source, poids).
type Taps = Vec<(usize, usize, f32)>;

/// Déplacements d'un pixel : chaque bord seul, ou toute la zone (ordre de `_PIXEL_MOVES`).
const PIXEL_MOVES: [Zone; 12] = [
    (1, 0, 0, 0),
    (-1, 0, 0, 0),
    (0, 1, 0, 0),
    (0, -1, 0, 0),
    (0, 0, 1, 0),
    (0, 0, -1, 0),
    (0, 0, 0, 1),
    (0, 0, 0, -1),
    (1, 0, 1, 0),
    (-1, 0, -1, 0),
    (0, 1, 0, 1),
    (0, -1, 0, -1),
];

// --- zone de l'icône ----------------------------------------------------------------------------

/// Rectangle `(x, y, w, h)` occupé par l'icône dans la boîte : écart au fond, estimé ligne par ligne
/// sur les bords gauche et droit (le fond de rareté est un dégradé vertical).
///
/// Coins bas : loupe et quantité. Par défaut on les gomme. Avec `keep_linked`, on ne retire que les
/// taches isolées dans un coin : une partie de l'icône qui y déborde (pendentif…) reste.
pub fn foreground_bbox(crop: &Bgr, keep_linked: bool) -> Option<Rect> {
    let (w, h) = (crop.w as usize, crop.h as usize);
    if h < 12 || w < 12 {
        return None;
    }
    // médiane, ligne par ligne, des colonnes 3..6 et W−6..W−3
    let cols = [3, 4, 5, w - 6, w - 5, w - 4];
    let edge: Vec<[f64; 3]> = (0..h)
        .map(|y| {
            let row = crop.row(y as u32);
            std::array::from_fn(|c| {
                let mut v = cols.map(|x| row[x * 3 + c]);
                v.sort_unstable();
                (v[2] as f64 + v[3] as f64) / 2.0
            })
        })
        .collect();
    // le fond est un dégradé vertical : droite ajustée sur le haut de la case (les coins bas
    // contiennent la loupe et la quantité), prolongée vers le bas
    let end = 6.max((h as f64 * (1.0 - CORNER_H)) as usize);
    let rows = 3..end;
    let n = rows.len() as f64;
    let xm = rows.clone().map(|r| r as f64).sum::<f64>() / n;
    let sxx: f64 = rows.clone().map(|r| (r as f64 - xm).powi(2)).sum();
    let coef: [(f64, f64); 3] = std::array::from_fn(|c| {
        let ym = rows.clone().map(|r| edge[r][c]).sum::<f64>() / n;
        let sxy: f64 = rows
            .clone()
            .map(|r| (r as f64 - xm) * (edge[r][c] - ym))
            .sum();
        let slope = sxy / sxx;
        (slope, ym - slope * xm)
    });
    let mut fg = vec![0u8; w * h];
    for y in 3..h - 3 {
        let bg: [i16; 3] = std::array::from_fn(|c| (y as f64 * coef[c].0 + coef[c].1) as i16);
        let row = crop.row(y as u32);
        for x in 3..w - 3 {
            let d = (0..3)
                .map(|c| (row[x * 3 + c] as i16 - bg[c]).abs())
                .max()
                .unwrap();
            fg[y * w + x] = (d > FG_DIFF) as u8;
        }
    }
    let mut fg = open_2x2(&fg, w, h);
    let (cw, ch) = (
        (w as f64 * CORNER_W) as usize,
        (h as f64 * CORNER_H) as usize,
    );
    let corner = |i: usize| {
        let (x, y) = (i % w, i / w);
        y >= h - ch && (x < cw || x >= w - cw)
    };
    let (mut labels, count) = components8(&fg, w, h);
    if count > 1 {
        // une tache surtout dans un coin (chiffre d'une quantité à 2-3 chiffres qui en déborde) :
        // retirée en entier
        let (mut total, mut inside) = (vec![0usize; count], vec![0usize; count]);
        for (i, &l) in labels.iter().enumerate() {
            total[l as usize] += 1;
            if corner(i) {
                inside[l as usize] += 1;
            }
        }
        let drop: Vec<bool> = (0..count)
            .map(|l| l > 0 && inside[l] as f64 >= CORNER_MAJORITY * total[l].max(1) as f64)
            .collect();
        for (f, l) in fg.iter_mut().zip(labels.iter_mut()) {
            if drop[*l as usize] {
                *f = 0;
                *l = 0;
            }
        }
    }
    if keep_linked {
        let mut outside = vec![false; count.max(1)];
        for (i, (&f, &l)) in fg.iter().zip(&labels).enumerate() {
            if f > 0 && !corner(i) {
                outside[l as usize] = true;
            }
        }
        outside[0] = false;
        for (f, &l) in fg.iter_mut().zip(&labels) {
            *f = outside[l as usize] as u8;
        }
    } else {
        for (i, f) in fg.iter_mut().enumerate() {
            if corner(i) {
                *f = 0;
            }
        }
    }
    let (mut xs, mut ys) = (Vec::new(), Vec::new());
    for (i, &f) in fg.iter().enumerate() {
        if f > 0 {
            xs.push((i % w) as i64);
            ys.push((i / w) as i64);
        }
    }
    if xs.len() < 20 {
        return None;
    }
    xs.sort_unstable();
    let (x0, x1) = (percentile(&xs, 0.5), percentile(&xs, 99.5));
    let (y0, y1) = (percentile(&ys, 0.5), percentile(&ys, 99.5));
    Some((
        x0 as i32,
        y0 as i32,
        (x1 - x0 + 1.0) as i32,
        (y1 - y0 + 1.0) as i32,
    ))
}

/// `np.percentile(v, q)` (interpolation linéaire) sur des valeurs triées.
fn percentile(sorted: &[i64], q: f64) -> f64 {
    let n = sorted.len();
    let vi = (n - 1) as f64 * (q / 100.0);
    let prev = vi.floor();
    let gamma = vi - prev;
    let i = (prev as usize).min(n - 1);
    let (a, b) = (sorted[i] as f64, sorted[(i + 1).min(n - 1)] as f64);
    let d = b - a;
    if gamma >= 0.5 {
        b - d * (1.0 - gamma)
    } else {
        a + d * gamma
    }
}

/// `cv2.morphologyEx(MORPH_OPEN, ones((2, 2)))` : ancre (1, 1), l'érosion **et** la dilatation
/// lisent les décalages {−1, 0} (relevé sous OpenCV 5.1 : l'ouverture décale d'un pixel vers le bas
/// à droite) ; hors de l'image, les points sont ignorés.
fn open_2x2(src: &[u8], w: usize, h: usize) -> Vec<u8> {
    let pass = |s: &[u8], erode: bool| -> Vec<u8> {
        let mut out = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut v = s[y * w + x];
                for (dx, dy) in [(1, 0), (0, 1), (1, 1)] {
                    if x >= dx && y >= dy {
                        let u = s[(y - dy) * w + x - dx];
                        v = if erode { v.min(u) } else { v.max(u) };
                    }
                }
                out[y * w + x] = v;
            }
        }
        out
    };
    pass(&pass(src, true), false)
}

/// Composantes connexes (8-connexité) des points non nuls : étiquettes (0 = fond) et nombre
/// d'étiquettes, fond compris (comme `cv2.connectedComponents`).
fn components8(fg: &[u8], w: usize, h: usize) -> (Vec<u32>, usize) {
    let mut labels = vec![0u32; w * h];
    let mut next = 1u32;
    let mut stack = Vec::new();
    for start in 0..w * h {
        if fg[start] == 0 || labels[start] != 0 {
            continue;
        }
        labels[start] = next;
        stack.push(start);
        while let Some(i) = stack.pop() {
            let (x, y) = ((i % w) as i64, (i / w) as i64);
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    if fg[j] != 0 && labels[j] == 0 {
                        labels[j] = next;
                        stack.push(j);
                    }
                }
            }
        }
        next += 1;
    }
    (labels, next as usize)
}

// --- tampons recyclés -----------------------------------------------------------------------------

thread_local! {
    /// Tampons rendus par les vues, rangés par taille : un objet en demande ~6 Mo, et reprendre des
    /// pages neuves au système à chaque objet coûte plus cher que les calculs (défauts de page).
    static POOL: std::cell::RefCell<HashMap<usize, Vec<Vec<f32>>>> =
        std::cell::RefCell::new(HashMap::new());
}

/// Tampon de `n` zéros, recyclé si possible.
fn take(n: usize) -> Vec<f32> {
    let mut v = POOL
        .with(|p| p.borrow_mut().get_mut(&n).and_then(Vec::pop))
        .unwrap_or_default();
    v.clear();
    v.resize(n, 0.0);
    v
}

/// Rend un tampon à la réserve, bornée à 512 tampons par taille (un objet en garde ~400 à la fois).
fn give(v: Vec<f32>) {
    POOL.with(|p| {
        let mut p = p.borrow_mut();
        let slot = p.entry(v.len()).or_default();
        if slot.len() < 512 {
            slot.push(v);
        }
    });
}

// --- corrélation --------------------------------------------------------------------------------

/// `$name` : `$generic` compilée aussi pour AVX2, choisie à l'exécution si le processeur l'a. Les
/// résultats sont identiques bit à bit (accumulateurs explicites, aucune fusion multiplication-addition) :
/// seule la largeur des registres change.
macro_rules! simd {
    ($(#[$doc:meta])* fn $name:ident = $generic:ident ($($arg:ident : $ty:ty),*) -> $ret:ty) => {
        $(#[$doc])*
        fn $name($($arg: $ty),*) -> $ret {
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2")]
                fn avx2($($arg: $ty),*) -> $ret {
                    $generic($($arg),*)
                }
                if std::arch::is_x86_feature_detected!("avx2") {
                    // SAFETY : AVX2 vient d'être détecté sur ce processeur.
                    return unsafe { avx2($($arg),*) };
                }
            }
            $generic($($arg),*)
        }
    };
}

/// Partie de la corrélation propre à un sprite (`_sprite_side`) : masque, Σ canaux × masque,
/// Σ canaux² × masque, sprite × masque (3 valeurs par point), et les totaux des trois premiers.
struct Side {
    m: Vec<f32>,
    mbs: Vec<f32>,
    mbss: Vec<f32>,
    mb3: Vec<f32>,
    sum_m: f64,
    sum_mbs: f64,
    sum_mbss: f64,
}

/// Partie propre à une vue (`_view_stats`) : Σ canaux, Σ canaux², vue pondérée. Le poids
/// `iv = 1 − ignoré` vaut 0 ou 1 : on garde seulement la liste des points ignorés.
struct Stats {
    ignored: Vec<usize>,
    ias: Vec<f32>,
    iaa: Vec<f32>,
    ia3: Vec<f32>,
}

/// Léger flou avant comparaison (`_soft`) : un décalage d'un pixel de la zone d'icône (icônes fines,
/// objet doré sur fond doré) ne fait plus chuter la corrélation.
fn soft(img: &BgrF32) -> BgrF32 {
    let sigma = BLUR * img.h as f64 / REFINE_THUMB as f64;
    gaussian_blur(img, sigma as f32)
}

fn sprite_side(bgr: &BgrF32, alpha_mask: &[f32]) -> Side {
    let mut s = Side {
        m: alpha_mask.to_vec(),
        mbs: Vec::with_capacity(alpha_mask.len()),
        mbss: Vec::with_capacity(alpha_mask.len()),
        mb3: Vec::with_capacity(bgr.data.len()),
        sum_m: 0.0,
        sum_mbs: 0.0,
        sum_mbss: 0.0,
    };
    for (p, &m) in bgr.data.as_chunks::<3>().0.iter().zip(alpha_mask) {
        s.mbs.push(m * (p[0] + p[1] + p[2]));
        s.mbss.push(m * (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]));
        s.mb3.extend(p.iter().map(|v| v * m));
    }
    let total = |v: &[f32]| v.iter().map(|&x| x as f64).sum::<f64>();
    (s.sum_m, s.sum_mbs, s.sum_mbss) = (total(&s.m), total(&s.mbs), total(&s.mbss));
    s
}

simd! {
    /// `ignore` : 1 sur les points ignorés (coins bas), 0 ailleurs.
    fn view_stats = view_stats_generic(view: BgrF32, ignore: &[f32]) -> Stats
}

#[inline(always)]
fn view_stats_generic(view: BgrF32, ignore: &[f32]) -> Stats {
    // iv vaut 0 ou 1 : multiplier par iv revient à garder la valeur ou à la mettre à 0 (exact)
    let px = view.data.as_chunks::<3>().0;
    let (mut ias, mut iaa) = (take(px.len()), take(px.len()));
    for ((p, a), aa) in px.iter().zip(&mut ias).zip(&mut iaa) {
        *a = p[0] + p[1] + p[2];
        *aa = p[0] * p[0] + p[1] * p[1] + p[2] * p[2];
    }
    let mut s = Stats {
        ignored: (0..ignore.len()).filter(|&i| ignore[i] != 0.0).collect(),
        ias,
        iaa,
        ia3: view.data,
    };
    for &i in &s.ignored {
        s.ias[i] = 0.0;
        s.iaa[i] = 0.0;
        s.ia3[i * 3..i * 3 + 3].fill(0.0);
    }
    s
}

/// Produit scalaire en float32 sur 32 voies indépendantes (4 registres AVX : les additions ne
/// s'attendent pas les unes les autres), vectorisé par le compilateur.
#[inline(always)]
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let (ca, ra) = a.as_chunks::<32>();
    let (cb, rb) = b.as_chunks::<32>();
    let mut acc = [0f32; 32];
    for (x, y) in ca.iter().zip(cb) {
        for k in 0..32 {
            acc[k] += x[k] * y[k];
        }
    }
    acc.iter().sum::<f32>() + ra.iter().zip(rb).map(|(x, y)| x * y).sum::<f32>()
}

/// Fin de la corrélation de Pearson masquée (`_pearson_stats`) à partir des trois sommes croisées
/// `sa = Σ iv·m·Σa`, `saa = Σ iv·m·Σa²`, `sab = Σ iv·m·a·b` : le poids d'un point est
/// masque_sprite × (1 − ignoré_vue), le même sur ses 3 canaux. Calcul en float32 comme numpy.
#[inline(always)]
fn finish_pearson(v: &Stats, s: &Side, sa: f32, saa: f32, sab: f32) -> f32 {
    // Σ iv × (m, mbs, mbss) = totaux du sprite moins les points ignorés de la vue
    let (mut cm, mut cbs, mut cbss) = (0f64, 0f64, 0f64);
    for &i in &v.ignored {
        cm += s.m[i] as f64;
        cbs += s.mbs[i] as f64;
        cbss += s.mbss[i] as f64;
    }
    let tot = 3.0 * (s.sum_m - cm) as f32 + 1e-6;
    let sb = (s.sum_mbs - cbs) as f32;
    let sbb = (s.sum_mbss - cbss) as f32;
    let cov = sab - sa * sb / tot;
    let va = (saa - sa * sa / tot).max(1e-6);
    let vb = (sbb - sb * sb / tot).max(1e-6);
    cov / (va * vb).sqrt()
}

#[inline(always)]
fn pearson_generic(v: &Stats, s: &Side) -> f32 {
    finish_pearson(
        v,
        s,
        dot(&v.ias, &s.m),
        dot(&v.iaa, &s.m),
        dot(&v.ia3, &s.mb3),
    )
}

/// Scores d'une vue contre plusieurs sprites.
fn scores(v: &Stats, sides: &[&Side]) -> Vec<f32> {
    sides.iter().map(|s| pearson(v, s)).collect()
}

simd! {
    /// Corrélation de Pearson masquée d'une vue et d'un sprite.
    fn pearson = pearson_generic(v: &Stats, s: &Side) -> f32
}

// --- matcher ------------------------------------------------------------------------------------

/// Ce que le matcher garde d'un objet du catalogue.
struct Entry {
    id: String,
    footprints: Vec<(u8, u8)>,
    in_collection: bool,
    /// log(L/H) du sprite recadré.
    aspect: f64,
    /// Sprite en miniature 24×24 (pré-tri) et 40×40 (affinage).
    thumb: Side,
    refine: Side,
    /// Sprite pour les objets coupés (R3).
    clip: ClipSprite,
}

/// Reconnaissance des icônes : sprites du catalogue préparés une fois (`_scaled_sprite`, `_sides`).
pub struct Matcher {
    entries: Vec<Entry>,
    cache: Cache,
    /// Reconnaissances calculées par `match_many` (hors réponses du cache).
    computed: u64,
}

/// Sprite recadré mis à `size`×`size` comme `_scaled_sprite` : couleur réduite en u8 (INTER_AREA)
/// puis floutée en flottant, alpha réduit en u8 puis seuillé à > 160.
fn scaled_side(bgr: &Bgr, alpha: &crate::image::Gray, size: u32) -> Side {
    let sb = soft(&resize_area(bgr, size, size).to_f32());
    let sa: Vec<f32> = resize_area(alpha, size, size)
        .data
        .iter()
        .map(|&a| (a > 160) as u8 as f32)
        .collect();
    sprite_side(&sb, &sa)
}

/// Bord répliqué de `pad` points (`copyMakeBorder(BORDER_REPLICATE)`), en flottant.
fn pad_replicate(src: &Bgr, pad: u32) -> BgrF32 {
    let (w, h) = (src.w + 2 * pad, src.h + 2 * pad);
    let mut data = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        let sy = (y as i64 - pad as i64).clamp(0, src.h as i64 - 1) as u32;
        let row = src.row(sy);
        for x in 0..w {
            let sx = (x as i64 - pad as i64).clamp(0, src.w as i64 - 1) as usize;
            data.extend(row[sx * 3..sx * 3 + 3].iter().map(|&v| v as f32));
        }
    }
    Img { w, h, data }
}

/// Zones voisines pour le pré-tri : la zone et ses 4 décalages d'un cran (`_pre_variants`).
fn pre_variants(b: Rect, step: f64, shape: (i32, i32)) -> Vec<Zone> {
    let (x, y, w, h) = b;
    let dx = 1.max((w as f64 * step).round_ties_even() as i32);
    let dy = 1.max((h as f64 * step).round_ties_even() as i32);
    let (hh, ww) = shape;
    [
        (x, y, x + w, y + h),
        (x - dx, y, x + w - dx, y + h),
        (x + dx, y, x + w + dx, y + h),
        (x, y - dy, x + w, y + h - dy),
        (x, y + dy, x + w, y + h + dy),
    ]
    .into_iter()
    .map(|(x0, y0, x1, y1)| (x0.max(0), y0.max(0), x1.min(ww), y1.min(hh)))
    .filter(|&(x0, y0, x1, y1)| x1 - x0 >= 6 && y1 - y0 >= 6)
    .collect()
}

/// Les 4 bords variés de −d, 0, +d (`_variants`), triés.
fn variants(b: Rect, step: f64, shape: (i32, i32)) -> Vec<Zone> {
    let (x, y, w, h) = b;
    let dx = 1.max((w as f64 * step).round_ties_even() as i32);
    let dy = 1.max((h as f64 * step).round_ties_even() as i32);
    let (hh, ww) = shape;
    let mut out = BTreeSet::new();
    for a in [-dx, 0, dx] {
        for bb in [-dx, 0, dx] {
            for c in [-dy, 0, dy] {
                for d in [-dy, 0, dy] {
                    let (x0, x1) = ((x + a).max(0), (x + w + bb).min(ww));
                    let (y0, y1) = ((y + c).max(0), (y + h + d).min(hh));
                    if x1 - x0 >= 6 && y1 - y0 >= 6 {
                        out.insert((x0, y0, x1, y1));
                    }
                }
            }
        }
    }
    out.into_iter().collect()
}

/// Indices triés par valeur décroissante (tri stable : à égalité, l'ordre d'origine).
fn order_desc(v: &[f64]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..v.len()).collect();
    idx.sort_by(|&a, &b| v[b].total_cmp(&v[a]));
    idx
}

/// Indice du premier maximum (`np.argmax`).
fn argmax(v: &[f32]) -> usize {
    let mut k = 0;
    for (i, &x) in v.iter().enumerate() {
        if x > v[k] {
            k = i;
        }
    }
    k
}

/// `out = Σ poids × ligne` sur des lignes de `out.len()` valeurs, termes sommés dans l'ordre donné.
/// Lignes de 120 ou 72 valeurs (vues 40×40 ou 24×24 en BGR) : accumulateurs de taille fixe, gardés
/// en registres.
#[inline(always)]
fn combine<'s>(out: &mut [f32], terms: impl Iterator<Item = (&'s [f32], f32)>) {
    #[inline(always)]
    fn fixed<'s, const NC: usize>(out: &mut [f32], terms: impl Iterator<Item = (&'s [f32], f32)>) {
        let mut acc = [[0f32; 8]; NC];
        for (src, w) in terms {
            let src: &[[f32; 8]; NC] = src.as_chunks::<8>().0.try_into().unwrap();
            for c in 0..NC {
                for k in 0..8 {
                    acc[c][k] += src[c][k] * w;
                }
            }
        }
        out.copy_from_slice(acc.as_flattened());
    }
    match out.len() {
        120 => fixed::<15>(out, terms),
        72 => fixed::<9>(out, terms),
        n => {
            out.fill(0.0);
            for (src, w) in terms {
                for (o, x) in out.iter_mut().zip(&src[..n]) {
                    *o += x * w;
                }
            }
        }
    }
}

simd! {
    /// Passe horizontale de toutes les lignes de la région, colonnes [x0, x1) : réduction (poids
    /// `taps`) puis flou des lignes (noyau `kernel`, plis `fold`).
    fn hpass = hpass_generic(region: &BgrF32, x0: usize, x1: usize, taps: &[(usize, usize, f32)], kernel: &[f32], fold: &[usize]) -> Vec<f32>
}

#[inline(always)]
fn hpass_generic(
    region: &BgrF32,
    x0: usize,
    x1: usize,
    taps: &[(usize, usize, f32)],
    kernel: &[f32],
    fold: &[usize],
) -> Vec<f32> {
    let n = (fold.len() - kernel.len() + 1) * 3;
    let mut out = take(region.h as usize * n);
    let mut line = vec![0f32; n];
    let mut padded = vec![0f32; fold.len() * 3];
    for (y, o) in out.chunks_exact_mut(n).enumerate() {
        line.fill(0.0);
        let row = &region.row(y as u32)[x0 * 3..x1 * 3];
        for &(d, s, a) in taps {
            for c in 0..3 {
                line[d * 3 + c] += row[s * 3 + c] * a;
            }
        }
        for (p, &sx) in padded.as_chunks_mut::<3>().0.iter_mut().zip(fold) {
            p.copy_from_slice(&line[sx * 3..sx * 3 + 3]);
        }
        let padded = &padded;
        combine(
            o,
            kernel
                .iter()
                .enumerate()
                .map(|(j, &kv)| (&padded[j * 3..j * 3 + n], kv)),
        );
    }
    out
}

simd! {
    /// Passe verticale d'une vue à partir des lignes de `hpass` : réduction des lignes y0 + s
    /// (poids `taps`) puis flou des colonnes.
    fn vpass = vpass_generic(hr: &[f32], y0: usize, taps: &[(usize, usize, f32)], kernel: &[f32], fold: &[usize]) -> Vec<f32>
}

#[inline(always)]
fn vpass_generic(
    hr: &[f32],
    y0: usize,
    taps: &[(usize, usize, f32)],
    kernel: &[f32],
    fold: &[usize],
) -> Vec<f32> {
    let size = fold.len() - kernel.len() + 1;
    let n = size * 3;
    let mut v = take(size * n);
    let mut t = 0;
    while t < taps.len() {
        let d = taps[t].0;
        let end = t + taps[t..].iter().take_while(|x| x.0 == d).count();
        combine(
            &mut v[d * n..(d + 1) * n],
            taps[t..end]
                .iter()
                .map(|&(_, s, a)| (&hr[(y0 + s) * n..(y0 + s + 1) * n], a)),
        );
        t = end;
    }
    let mut out = take(size * n);
    for (y, o) in out.chunks_exact_mut(n).enumerate() {
        let v = &v;
        combine(
            o,
            kernel.iter().enumerate().map(|(j, &kv)| {
                let sy = fold[y + j];
                (&v[sy * n..(sy + 1) * n], kv)
            }),
        );
    }
    give(v);
    out
}

/// Vues de la zone d'icône (région bordée et masque des coins), calculées une fois par zone.
///
/// Une vue est `_soft(resize(region[y0:y1, x0:x1], INTER_AREA))`. Réduction et flou sont linéaires et
/// séparables : la passe horizontale (réduction puis flou des lignes) ne dépend que de (x0, x1) et du
/// mode de `resize_area` ; elle est gardée pour toutes les lignes de la région, et chaque vue ne paie
/// que la passe verticale. Seul l'ordre des opérations change (écart ~1e-6 sur les valeurs).
struct Views<'a> {
    region: &'a BgrF32,
    ignore: &'a GrayF32,
    size: u32,
    kernel: Vec<f32>,
    /// Plis `BORDER_REFLECT_101` pour une ligne de `size` points, bordée du rayon du noyau.
    fold: Vec<usize>,
    rows: HashMap<(i32, i32, bool), Vec<f32>>,
    vtaps: HashMap<(u32, bool), Taps>,
    /// Points sources d'INTER_NEAREST par taille de découpe (masque des coins).
    near: HashMap<u32, Vec<usize>>,
    index: HashMap<Zone, usize>,
    stats: Vec<Stats>,
}

impl Drop for Views<'_> {
    fn drop(&mut self) {
        for st in self.stats.drain(..) {
            give(st.ias);
            give(st.iaa);
            give(st.ia3);
        }
        for (_, r) in self.rows.drain() {
            give(r);
        }
    }
}

impl<'a> Views<'a> {
    fn new(region: &'a BgrF32, ignore: &'a GrayF32, size: u32) -> Self {
        let kernel = gaussian_kernel((BLUR * size as f64 / REFINE_THUMB as f64) as f32);
        let r = (kernel.len() / 2) as i64;
        Views {
            region,
            ignore,
            size,
            fold: (-r..size as i64 + r)
                .map(|i| reflect101(i, size as i64))
                .collect(),
            kernel,
            rows: HashMap::new(),
            vtaps: HashMap::new(),
            near: HashMap::new(),
            index: HashMap::new(),
            stats: Vec::new(),
        }
    }

    fn get(&mut self, z: Zone) -> usize {
        if let Some(&i) = self.index.get(&z) {
            return i;
        }
        let (x0, y0, x1, y1) = z;
        let (cw, ch) = ((x1 - x0) as u32, (y1 - y0) as u32);
        let size = self.size;
        let area = area_mode(cw, ch, size, size);
        if !self.rows.contains_key(&(x0, x1, area)) {
            let taps = axis_taps((x1 - x0) as u32, size, area);
            let h = hpass(
                self.region,
                x0 as usize,
                x1 as usize,
                &taps,
                &self.kernel,
                &self.fold,
            );
            self.rows.insert((x0, x1, area), h);
        }
        let hr = &self.rows[&(x0, x1, area)];
        // passe verticale : réduction, puis flou
        let taps = self
            .vtaps
            .entry((ch, area))
            .or_insert_with(|| axis_taps(ch, size, area));
        let out = vpass(hr, y0 as usize, taps, &self.kernel, &self.fold);
        let view = BgrF32::new(size, size, out);
        // masque des coins : INTER_NEAREST de la découpe, lu directement dans le masque de la région
        for d in [cw, ch] {
            self.near.entry(d).or_insert_with(|| nearest_taps(d, size));
        }
        let (nx, ny) = (&self.near[&cw], &self.near[&ch]);
        let (rw, mask) = (self.ignore.w as usize, &self.ignore.data);
        let mut ig = take(nx.len() * ny.len());
        for (o, &sy) in ig.chunks_exact_mut(nx.len()).zip(ny) {
            let row = &mask[(y0 as usize + sy) * rw + x0 as usize..];
            for (v, &sx) in o.iter_mut().zip(nx) {
                *v = row[sx];
            }
        }
        self.stats.push(view_stats(view, &ig));
        give(ig);
        self.index.insert(z, self.stats.len() - 1);
        self.stats.len() - 1
    }
}

impl Matcher {
    /// Prépare les sprites de tous les objets du catalogue (miniatures 24×24 et 40×40).
    pub fn new(catalog: &Catalog) -> Result<Matcher> {
        use rayon::prelude::*;
        let entries = catalog
            .items()
            .par_iter()
            .map(|it| {
                let t = catalog.sprite(it)?.trim(40).sprite;
                Ok(Entry {
                    id: it.id.clone(),
                    footprints: it.footprints.clone(),
                    in_collection: !catalog.collections_of(&it.id).is_empty(),
                    aspect: (t.bgr.w as f64 / t.bgr.h as f64).ln(),
                    thumb: scaled_side(&t.bgr, &t.alpha, THUMB),
                    refine: scaled_side(&t.bgr, &t.alpha, REFINE_THUMB),
                    clip: ClipSprite::new(&t.bgr, &t.alpha),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Matcher {
            entries,
            cache: Cache::default(),
            computed: 0,
        })
    }

    /// Reconnaît l'objet de la boîte `b` dans l'image (sans cache, comme `IconMatcher._match`).
    /// `cell` (taille d'une case) ne sert pas encore : réservé aux objets coupés.
    pub fn match_box(&self, frame: &Bgr, b: &ItemBox, _cell: f32) -> Match {
        let [x, y, w, h] = b.rect;
        let (x0, y0) = (x.max(0), y.max(0));
        let (x1, y1) = ((x + w).min(frame.w as i32), (y + h).min(frame.h as i32));
        if x1 <= x0 || y1 <= y0 {
            return Match::none();
        }
        let crop = frame.crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
        self.match_crop(&crop, b)
    }

    /// Meilleure correspondance sur deux zones d'icône : coins gommés, ou coins gardés quand
    /// l'icône y déborde (la quantité qui touche une icône fausse la seconde, d'où les deux).
    fn match_crop(&self, crop: &Bgr, b: &ItemBox) -> Match {
        let mut best = Match::none();
        let mut tried = Vec::new();
        for keep in [false, true] {
            let Some(fb) = foreground_bbox(crop, keep) else {
                continue;
            };
            if tried.contains(&fb) {
                continue;
            }
            tried.push(fb);
            let m = self.match_bbox(crop, b, fb);
            if m.score > best.score {
                best = m;
            }
            if best.score as f64 >= CONFIDENT && best.margin() >= MIN_MARGIN {
                break; // résultat net dès la première zone : la seconde n'apporterait rien
            }
        }
        best
    }

    fn match_bbox(&self, crop: &Bgr, b: &ItemBox, fb: Rect) -> Match {
        let (fx, fy, fw, fh) = fb;
        if fw < 8 || fh < 8 {
            return Match::none(); // trait ou point : pas une icône
        }
        let (cw, ch) = (crop.w as i32, crop.h as i32);
        let pad = SHIFT as i32;
        let region = pad_replicate(crop, SHIFT);
        let (rw, rh) = (region.w as i32, region.h as i32);
        let mut ignore = GrayF32::new(region.w, region.h, vec![0.0; (rw * rh) as usize]);
        let (kh, kw) = ((ch as f64 * CORNER_H) as i32, (cw as f64 * CORNER_W) as i32);
        for yy in pad + ch - kh..pad + ch {
            for xx in (pad..pad + kw).chain(pad + cw - kw..pad + cw) {
                ignore.data[(yy * rw + xx) as usize] = 1.0;
            }
        }
        let aspect = (fw as f64 / fh as f64).ln();
        let items: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| {
                e.footprints.contains(&(b.w, b.h)) && (e.aspect - aspect).abs() <= MAX_ASPECT_LOG
            })
            .collect();
        if items.is_empty() {
            return Match::none();
        }
        let shape = (rh, rw);
        // 1. pré-tri : miniatures de la zone de l'icône contre miniatures des sprites, sur quelques
        //    zones voisines : la zone d'icône peut être décalée d'un ou deux pixels
        let mut thumbs = Views::new(&region, &ignore, THUMB);
        let pre_views: Vec<usize> = pre_variants((fx + pad, fy + pad, fw, fh), PRE_STEP, shape)
            .into_iter()
            .map(|z| thumbs.get(z))
            .collect();
        if pre_views.is_empty() {
            return Match::none();
        }
        let thumb: Vec<&Side> = items.iter().map(|e| &e.thumb).collect();
        let mut pre = vec![f32::NEG_INFINITY; items.len()];
        for &v in &pre_views {
            for (p, sc) in pre.iter_mut().zip(scores(&thumbs.stats[v], &thumb)) {
                *p = p.max(sc);
            }
        }
        let pre: Vec<f64> = pre.into_iter().map(f64::from).collect();
        let cand: Vec<&Entry> = order_desc(&pre)
            .into_iter()
            .take(PREFILTER)
            .map(|i| items[i])
            .collect();
        // 2. affinage : on fait varier les 4 bords de la zone et on garde le meilleur score par
        //    candidat
        let n = cand.len();
        let refine: Vec<&Side> = cand.iter().map(|e| &e.refine).collect();
        let mut views = Views::new(&region, &ignore, REFINE_THUMB);
        let mut best = vec![-1.0f64; n];
        let mut best_box = vec![(fx + pad, fy + pad, fx + pad + fw, fy + pad + fh); n];
        let mut cur: Rect = (fx + pad, fy + pad, fw, fh);
        for step in [REFINE_STEP, REFINE_STEP / 2.0] {
            let boxes = variants(cur, step, shape);
            if boxes.is_empty() {
                break;
            }
            // sc[v][j], chaque vue comparée dès sa construction (encore en cache)
            let sc: Vec<Vec<f32>> = boxes
                .iter()
                .map(|&z| {
                    let v = views.get(z);
                    scores(&views.stats[v], &refine)
                })
                .collect();
            for j in 0..n {
                let col: Vec<f32> = sc.iter().map(|r| r[j]).collect();
                let k = argmax(&col);
                if col[k] as f64 > best[j] {
                    // chaque candidat garde sa propre meilleure zone
                    best_box[j] = boxes[k];
                    best[j] = col[k] as f64;
                }
            }
            // chemin commun : suit le meilleur du moment
            let rows: Vec<f32> = sc
                .iter()
                .map(|r| r.iter().copied().fold(f32::NEG_INFINITY, f32::max))
                .collect();
            let (x0, y0, x1, y1) = boxes[argmax(&rows)];
            cur = (x0, y0, x1 - x0, y1 - y0);
        }
        // 3. finition au pixel près, propre à chacun des meilleurs candidats : sur une icône fine,
        //    un pixel compte, et le chemin commun a pu suivre un autre candidat
        let mut finish: Vec<usize> = order_desc(&best).into_iter().take(PER_CAND).collect();
        let top = best.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let second = if n > 1 {
            let mut s = best.clone();
            s.sort_by(f64::total_cmp);
            s[n - 2]
        } else {
            0.0
        };
        if top >= CLEAR_WIN && top - second >= SKIP_FINISH_GAP {
            finish.clear(); // gagnant déjà très net : la finition ne changerait pas le classement
        }
        if top < CONFIDENT {
            // on ne cherche que les objets de collection : inutile d'affiner les autres
            let extra: Vec<usize> = (0..n)
                .filter(|j| !finish.contains(j) && cand[*j].in_collection)
                .collect();
            finish.extend(extra);
        }
        for j in finish {
            let mut cur = best_box[j];
            for _ in 0..PIXEL_ITERS {
                let (x0, y0, x1, y1) = cur;
                let mut nb: Vec<Zone> = Vec::with_capacity(PIXEL_MOVES.len());
                for (a, bb, c, d) in PIXEL_MOVES {
                    let z = (x0 + a, y0 + bb, x1 + c, y1 + d);
                    if z.0 >= 0
                        && z.1 >= 0
                        && z.2 <= rw
                        && z.3 <= rh
                        && z.2 - z.0 >= 6
                        && z.3 - z.1 >= 6
                        && !nb.contains(&z)
                    {
                        nb.push(z);
                    }
                }
                if nb.is_empty() {
                    break;
                }
                let sc: Vec<f32> = nb
                    .iter()
                    .map(|&z| {
                        let v = views.get(z);
                        pearson(&views.stats[v], &cand[j].refine)
                    })
                    .collect();
                let k = argmax(&sc);
                if sc[k] as f64 <= best[j] {
                    break;
                }
                best[j] = sc[k] as f64;
                cur = nb[k];
            }
        }
        // classement : score décroissant, puis identifiant décroissant (tri de tuples Python)
        let mut ranked: Vec<(f64, &str)> = best
            .iter()
            .zip(&cand)
            .map(|(&s, e)| (s, e.id.as_str()))
            .collect();
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(a.1)));
        let (s2, i2) = ranked
            .get(1)
            .map_or((0.0, None), |&(s, i)| (s, Some(i.to_string())));
        Match {
            item_id: Some(ranked[0].1.to_string()),
            score: ranked[0].0 as f32,
            second_id: i2,
            second_score: s2 as f32,
        }
    }
}

// --- objets coupés (R3) -------------------------------------------------------------------------

/// Largeur des vues d'un objet coupé (`KW` du prototype `clip_proto.py`).
pub const CLIP_KW: u32 = 40;
/// Largeur des vues du pré-tri d'un objet coupé.
pub const CLIP_PRE_KW: u32 = 16;
/// Facteurs essayés sur la hauteur complète de l'icône, déduite de sa largeur et des proportions du
/// sprite (le jeu étire un peu les icônes).
pub const CLIP_SCALES: [f64; 5] = [0.85, 0.93, 1.0, 1.08, 1.18];
/// Facteurs essayés sur la hauteur d'icône déduite de la boîte (marges égales en haut et en bas).
pub const CLIP_GEO: [f64; 3] = [0.95, 1.0, 1.05];
/// Hauteur complète d'icône admise, en part de la hauteur de la boîte.
pub const CLIP_MAX_H: f64 = 1.15;
/// Partie visible minimale d'une icône coupée, en pixels.
pub const CLIP_MIN_VIS: i32 = 8;

/// Sprite préparé pour les objets coupés : réduit à la largeur des vues, sur deux fois sa hauteur
/// naturelle (la hauteur complète vraie, déduite à chaque fois, est obtenue par réduction).
struct ClipSprite {
    /// Rapport L/H du sprite recadré.
    aspect: f64,
    full: (BgrF32, GrayF32),
    pre: (BgrF32, GrayF32),
}

impl ClipSprite {
    fn new(bgr: &Bgr, alpha: &crate::image::Gray) -> ClipSprite {
        let aspect = bgr.w as f64 / bgr.h as f64;
        let at = |kw: u32| {
            let h = ((2.0 * kw as f64 / aspect).round() as u32).clamp(kw, 10 * kw);
            (
                resize_area(bgr, kw, h).to_f32(),
                resize_area(&alpha.to_f32(), kw, h),
            )
        };
        ClipSprite {
            aspect,
            full: at(CLIP_KW),
            pre: at(CLIP_PRE_KW),
        }
    }
}

/// Lignes [r0, r1) d'une image.
fn rows_of<const C: usize>(img: &Img<f32, C>, r0: u32, r1: u32) -> Img<f32, C> {
    let n = img.w as usize * C;
    Img::new(
        img.w,
        r1 - r0,
        img.data[r0 as usize * n..r1 as usize * n].to_vec(),
    )
}

/// Corrélation de Pearson masquée (formule de `_pearson_stats`), en double : poids d'un point =
/// masque du sprite × (1 − ignoré).
fn masked_pearson(view: &BgrF32, ignore: &[f32], spr: &BgrF32, mask: &[bool]) -> f64 {
    let (mut tot, mut sa, mut saa, mut sb, mut sbb, mut sab) = (0f64, 0f64, 0f64, 0f64, 0f64, 0f64);
    for (i, ((a, b), &m)) in view
        .data
        .as_chunks::<3>()
        .0
        .iter()
        .zip(spr.data.as_chunks::<3>().0)
        .zip(mask)
        .enumerate()
    {
        if !m || ignore[i] != 0.0 {
            continue;
        }
        for c in 0..3 {
            let (x, y) = (a[c] as f64, b[c] as f64);
            sa += x;
            saa += x * x;
            sb += y;
            sbb += y * y;
            sab += x * y;
        }
        tot += 3.0;
    }
    let tot = tot + 1e-6;
    let cov = sab - sa * sb / tot;
    let va = (saa - sa * sa / tot).max(1e-6);
    let vb = (sbb - sb * sb / tot).max(1e-6);
    cov / (va * vb).sqrt()
}

/// Vue d'objet coupé : partie visible de l'icône, sa largeur, et le côté coupé.
struct ClipView {
    view: BgrF32,
    pre: BgrF32,
    ignore: Vec<f32>,
    ignore_pre: Vec<f32>,
    /// Largeur de l'icône en pixels de l'image.
    fw: i32,
    /// Hauteur complète de l'icône déduite de la boîte (marge du côté visible reportée de l'autre
    /// côté), en pixels.
    geo_h: f64,
    /// Haut coupé (on voit le bas de l'icône), sinon bas coupé.
    top_cut: bool,
}

/// Score d'un sprite préparé contre une vue d'objet coupé, pour une hauteur complète `khf` (en
/// lignes de vue) : on garde du sprite la partie qui correspond à ce qu'on voit.
fn clip_score(
    view: &BgrF32,
    ignore: &[f32],
    spr: &(BgrF32, GrayF32),
    khf: u32,
    top_cut: bool,
    blur: bool,
) -> f64 {
    let kw = view.w;
    let kh = view.h;
    let (sb, sa) = (resize_area(&spr.0, kw, khf), resize_area(&spr.1, kw, khf));
    let (r0, r1) = if top_cut { (khf - kh, khf) } else { (0, kh) };
    let mut sb = rows_of(&sb, r0, r1);
    if blur {
        sb = soft(&sb);
    }
    let mask: Vec<bool> = rows_of(&sa, r0, r1)
        .data
        .iter()
        .map(|&a| a > 160.0)
        .collect();
    masked_pearson(view, ignore, &sb, &mask)
}

/// Objet à reconnaître : la boîte (rect de l'objet entier, qui peut sortir de la fenêtre) et les
/// lignes de l'image où il est visible, [y0, y1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Job {
    pub b: ItemBox,
    pub vis: (i32, i32),
}

impl Job {
    /// Lignes visibles de la boîte, en coordonnées de la boîte : [v0, v1).
    fn visible_rows(&self) -> (i32, i32) {
        let [_, y, _, h] = self.b.rect;
        ((self.vis.0 - y).clamp(0, h), (self.vis.1 - y).clamp(0, h))
    }

    /// Part masquée de l'objet (0 : entier).
    pub fn hidden(&self) -> f64 {
        let (v0, v1) = self.visible_rows();
        1.0 - (v1 - v0) as f64 / self.b.rect[3].max(1) as f64
    }
}

// --- cache --------------------------------------------------------------------------------------

/// Images déjà reconnues (`IconMatcher._cache` et `_seen`) : clé exacte sur une miniature 16×16 de la
/// partie visible, puis ressemblance (`NEAR_DIFF` au même emplacement, `NEAR_MOVED` ailleurs).
/// Une réponse sûre (score ≥ `CONFIDENT`, avance ≥ `MIN_MARGIN_SEEN`) est resservie partout ; une
/// réponse incertaine seulement à la même case, pour une image presque identique (écart au spec §6,
/// décidé pour la vitesse en jeu : le fond qui bouge derrière le panneau changeait chaque image).
///
/// À part, `memo` retient toute réponse, sûre ou non, sous une clé faite de la boîte et de tous les
/// pixels que la reconnaissance lit (largeur de la boîte × lignes visibles) : c'est la mémoire d'une
/// fonction pure, resservie seulement pour un contenu identique (réanalyse d'une image inchangée).
struct Cache {
    exact: HashMap<u64, Match>,
    order: std::collections::VecDeque<u64>,
    memo: HashMap<u64, Match>,
    memo_order: std::collections::VecDeque<u64>,
    /// Par forme (w, h, lignes visibles relatives) : (miniature, emplacement, réponse).
    seen: HashMap<(u8, u8, i32, i32), std::collections::VecDeque<SeenEntry>>,
    /// Entrées exactes gardées au plus (`CACHE_SIZE`), et images par forme au plus (avec
    /// `SEEN_PER_SHAPE`).
    cap: usize,
}

impl Default for Cache {
    fn default() -> Self {
        Cache::with_cap(CACHE_SIZE)
    }
}

/// Emplacement d'un objet : panneau, colonne, rangée.
type Spot = (crate::types::Kind, u32, u32);

struct SeenEntry {
    thumb: Vec<i16>,
    spot: Spot,
    m: Match,
    /// Réponse sûre : resservie aussi ailleurs (`NEAR_MOVED`) ; incertaine : seulement à la même
    /// case (`NEAR_DIFF`).
    sure: bool,
}

/// Miniature 16×16 (INTER_AREA) de la partie visible de la boîte, ou `None` si rien n'est visible.
fn thumb16(frame: &Bgr, job: &Job) -> Option<Vec<i16>> {
    let [x, _, w, _] = job.b.rect;
    let (x0, x1) = (x.max(0), (x + w).min(frame.w as i32));
    let (y0, y1) = (job.vis.0.max(0), job.vis.1.min(frame.h as i32));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let crop = frame.crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
    Some(
        resize_area(&crop, 16, 16)
            .data
            .iter()
            .map(|&v| v as i16)
            .collect(),
    )
}

/// Clé de `memo` : la géométrie de la boîte **relative à son coin** (emprise, taille, coupure,
/// zone lue) et tous les pixels que lit la reconnaissance (colonnes de la boîte × lignes visibles,
/// dans l'image), mêlés par un hachage 64 bits rapide. La reconnaissance ne dépend que de ces
/// pixels et de cette géométrie, jamais de la position absolue ni de la case : un contenu identique
/// déplacé par le défilement est resservi.
fn content_key(frame: &Bgr, job: &Job) -> u64 {
    use std::hash::{Hash, Hasher};
    let [x, y, w, h] = job.b.rect;
    let (x0, x1) = (x.max(0), (x + w).min(frame.w as i32));
    let (y0, y1) = (job.vis.0.max(0), job.vis.1.min(frame.h as i32));
    let mut d = std::collections::hash_map::DefaultHasher::new();
    (job.b.w, job.b.h, job.b.clipped, w, h).hash(&mut d);
    (x0 - x, x1 - x, y0 - y, y1 - y, job.vis.0 - y, job.vis.1 - y).hash(&mut d);
    let mut h = d.finish();
    let mix = |h: u64, v: u64| (h.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    if x1 <= x0 || y1 <= y0 {
        return h;
    }
    for yy in y0..y1 {
        let row = &frame.row(yy as u32)[x0 as usize * 3..x1 as usize * 3];
        let (words, rest) = row.as_chunks::<8>();
        for w in words {
            h = mix(h, u64::from_le_bytes(*w));
        }
        let mut last = [0u8; 8];
        last[..rest.len()].copy_from_slice(rest);
        h = mix(h, u64::from_le_bytes(last) ^ (((yy - y0) as u64) << 56));
    }
    h
}

impl Cache {
    fn with_cap(cap: usize) -> Cache {
        Cache {
            exact: HashMap::new(),
            order: std::collections::VecDeque::new(),
            memo: HashMap::new(),
            memo_order: std::collections::VecDeque::new(),
            seen: HashMap::new(),
            cap,
        }
    }

    /// Réponse assez sûre pour être resservie.
    fn sure(m: &Match) -> bool {
        m.score as f64 >= CONFIDENT && m.margin() >= MIN_MARGIN_SEEN
    }

    fn key(job: &Job, thumb: &[i16]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        thumb.hash(&mut h);
        Self::shape(job).hash(&mut h);
        h.finish()
    }

    fn shape(job: &Job) -> (u8, u8, i32, i32) {
        let (v0, v1) = job.visible_rows();
        (job.b.w, job.b.h, v0, v1 - job.b.rect[3])
    }

    fn get(&self, job: &Job, thumb: &[i16]) -> Option<Match> {
        if let Some(m) = self.exact.get(&Self::key(job, thumb)) {
            return Some(m.clone());
        }
        let spot = (job.b.kind, job.b.col, job.b.row);
        let seen = self.seen.get(&Self::shape(job))?;
        let mut best: Option<(f64, &Match)> = None;
        for e in seen {
            let same = e.spot == spot;
            if !e.sure && !same {
                continue;
            }
            let (mut sum, mut max) = (0i64, 0i16);
            for (a, b) in e.thumb.iter().zip(thumb) {
                let d = (a - b).abs();
                sum += d as i64;
                max = max.max(d);
            }
            let d = sum as f64 / thumb.len() as f64;
            let lim = if same { NEAR_DIFF } else { NEAR_MOVED };
            if d <= lim && max <= NEAR_MAX && best.is_none_or(|b| d < b.0) {
                best = Some((d, &e.m));
            }
        }
        best.map(|b| b.1.clone())
    }

    /// Mémorise la réponse calculée pour ce contenu exact.
    fn memo_put(&mut self, key: u64, m: &Match) {
        if self.memo.insert(key, m.clone()).is_none() {
            self.memo_order.push_back(key);
            while self.memo_order.len() > self.cap {
                let old = self.memo_order.pop_front().unwrap();
                self.memo.remove(&old);
            }
        }
    }

    /// Garde la réponse : sûre, dans le cache exact et par ressemblance ; incertaine, seulement par
    /// ressemblance à la même case (le fond du jeu bouge derrière le panneau : sans cela, chaque
    /// réanalyse recalculerait les objets hors catalogue).
    fn put(&mut self, job: &Job, thumb: Vec<i16>, m: &Match) {
        let sure = Self::sure(m);
        if sure {
            let key = Self::key(job, &thumb);
            if self.exact.insert(key, m.clone()).is_none() {
                self.order.push_back(key);
                while self.order.len() > self.cap {
                    let old = self.order.pop_front().unwrap();
                    self.exact.remove(&old);
                }
            }
        }
        let seen = self.seen.entry(Self::shape(job)).or_default();
        seen.push_front(SeenEntry {
            thumb,
            spot: (job.b.kind, job.b.col, job.b.row),
            m: m.clone(),
            sure,
        });
        seen.truncate(SEEN_PER_SHAPE.min(self.cap));
    }
}

impl Matcher {
    /// Coffre fermé : oublie les réponses incertaines liées à une case (le prochain coffre n'a pas
    /// les mêmes cases) ; garde celles tirées du seul contenu (sûres, ou mémorisées pour des pixels
    /// identiques), valables partout : rouvrir un coffre ou revoir son sac ne coûte presque rien.
    pub fn forget_places(&mut self) {
        for v in self.cache.seen.values_mut() {
            v.retain(|e| e.sure);
        }
        self.cache.seen.retain(|_, v| !v.is_empty());
    }

    /// Oublie toutes les images déjà reconnues (après une panique de la reconnaissance).
    pub fn clear_cache(&mut self) {
        self.cache = Cache::with_cap(self.cache.cap);
    }

    /// Nombre de reconnaissances calculées par `match_many` depuis la création (les réponses du
    /// cache ne comptent pas).
    pub fn computed(&self) -> u64 {
        self.computed
    }

    /// Réponses sûres gardées (cache exact par miniature, resservies aussi par ressemblance).
    pub fn cached(&self) -> usize {
        self.cache.exact.len()
    }

    /// Réponses mémorisées pour un contenu identique (sûres ou non).
    pub fn memoized(&self) -> usize {
        self.cache.memo.len()
    }

    /// Change la taille du cache (`CACHE_SIZE` par défaut) ; le cache est vidé.
    pub fn set_cache_size(&mut self, n: usize) {
        self.cache = Cache::with_cap(n);
    }

    /// Reconnaît un objet entier (`match_box`) ou coupé (`match_clipped`), sans cache.
    pub fn match_job(&self, frame: &Bgr, job: &Job) -> Match {
        if job.b.clipped {
            return self.match_clipped(frame, job);
        }
        // quelques lignes hors de la fenêtre (en-tête, pied du panneau) : on ne les regarde pas
        let [x, y, w, h] = job.b.rect;
        let (y0, y1) = (y.max(job.vis.0), (y + h).min(job.vis.1));
        let b = ItemBox {
            rect: [x, y0, w, (y1 - y0).max(0)],
            ..job.b
        };
        self.match_box(frame, &b, 0.0)
    }

    /// Reconnaît une série d'objets : réponses déjà connues (cache), les autres en parallèle.
    pub fn match_many(&mut self, frame: &Bgr, jobs: &[Job]) -> Vec<Match> {
        use rayon::prelude::*;
        let thumbs: Vec<Option<Vec<i16>>> = jobs.iter().map(|j| thumb16(frame, j)).collect();
        let keys: Vec<u64> = jobs.iter().map(|j| content_key(frame, j)).collect();
        let mut out: Vec<Option<Match>> = jobs
            .iter()
            .zip(&thumbs)
            .zip(&keys)
            .map(|((j, t), k)| match t {
                None => Some(Match::none()),
                Some(t) => self
                    .cache
                    .memo
                    .get(k)
                    .cloned()
                    .or_else(|| self.cache.get(j, t)),
            })
            .collect();
        let todo: Vec<usize> = (0..jobs.len()).filter(|&i| out[i].is_none()).collect();
        self.computed += todo.len() as u64;
        let this: &Matcher = self;
        let done: Vec<Match> = todo
            .par_iter()
            .map(|&i| this.match_job(frame, &jobs[i]))
            .collect();
        for (i, m) in todo.into_iter().zip(done) {
            self.cache.memo_put(keys[i], &m);
            if let Some(t) = thumbs[i].clone() {
                self.cache.put(&jobs[i], t, &m);
            }
            out[i] = Some(m);
        }
        out.into_iter().map(Option::unwrap).collect()
    }

    /// Objet coupé par le haut ou le bas de la fenêtre (R3, prototype `clip_proto.py`) : on repère
    /// l'icône dans la partie visible, on déduit sa hauteur complète de sa largeur et des
    /// proportions de chaque sprite, et on ne compare que la partie visible.
    pub fn match_clipped(&self, frame: &Bgr, job: &Job) -> Match {
        let cv = match clip_view(frame, job) {
            None => return Match::none(),
            // icône entière dans la partie visible : reconnaissance ordinaire de cette partie
            Some(Clip::Whole(sub)) => return self.match_crop(&sub, &job.b),
            Some(Clip::Cut(cv)) => cv,
        };
        let b = &job.b;
        let box_h = b.rect[3] as f64;
        let items: Vec<&Entry> = self
            .entries
            .iter()
            .filter(|e| e.footprints.contains(&(b.w, b.h)))
            .collect();
        if items.is_empty() {
            return Match::none();
        }
        // hauteurs complètes essayées, en lignes de vue : proportions du sprite × CLIP_SCALES, et
        // hauteur déduite de la boîte × CLIP_GEO ; écartées si l'icône serait plus haute que la boîte
        let heights = |e: &Entry, scales: &[f64], kw: u32, kh: u32| -> Vec<u32> {
            let px = kw as f64 / cv.fw as f64;
            let mut v: Vec<u32> = scales
                .iter()
                .map(|&k| kw as f64 / e.clip.aspect * k)
                .chain(CLIP_GEO.iter().map(|&k| cv.geo_h * px * k))
                .map(|f| f.round().max(kh as f64) as u32)
                .filter(|&f| f as f64 / px <= CLIP_MAX_H * box_h)
                .collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        // 1. pré-tri : vues étroites, sans flou, hauteur naturelle ±7 %
        let pre: Vec<f64> = items
            .iter()
            .map(|e| {
                heights(e, &[0.93, 1.0, 1.08], CLIP_PRE_KW, cv.pre.h)
                    .into_iter()
                    .map(|f| clip_score(&cv.pre, &cv.ignore_pre, &e.clip.pre, f, cv.top_cut, false))
                    .fold(f64::NEG_INFINITY, f64::max)
            })
            .collect();
        let cand: Vec<&Entry> = order_desc(&pre)
            .into_iter()
            .take(PREFILTER)
            .filter(|&i| pre[i].is_finite())
            .map(|i| items[i])
            .collect();
        // 2. vues 40 de large, floutées, sur toutes les hauteurs
        let mut ranked: Vec<(f64, &str)> = cand
            .iter()
            .map(|e| {
                let s = heights(e, &CLIP_SCALES, CLIP_KW, cv.view.h)
                    .into_iter()
                    .map(|f| clip_score(&cv.view, &cv.ignore, &e.clip.full, f, cv.top_cut, true))
                    .fold(-1.0, f64::max);
                (s, e.id.as_str())
            })
            .collect();
        if ranked.is_empty() {
            return Match::none();
        }
        ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(a.1)));
        let (s2, i2) = ranked
            .get(1)
            .map_or((0.0, None), |&(s, i)| (s, Some(i.to_string())));
        Match {
            item_id: Some(ranked[0].1.to_string()),
            score: ranked[0].0 as f32,
            second_id: i2,
            second_score: s2 as f32,
        }
    }
}

/// Écart minimal (px) entre l'icône et le bord de la fenêtre pour la juger entière.
pub const CLIP_GAP: i32 = 2;

/// Partie visible d'un objet coupé : icône coupée par le bord (vues), ou icône entière (la partie
/// visible de la boîte).
enum Clip {
    Cut(ClipView),
    Whole(Bgr),
}

/// Partie visible de l'icône d'un objet coupé, mise en vues (40 et 16 de large).
fn clip_view(frame: &Bgr, job: &Job) -> Option<Clip> {
    let [x, y, w, h] = job.b.rect;
    let (v0, v1) = job.visible_rows();
    let (x0, x1) = (x.max(0), (x + w).min(frame.w as i32));
    let (y0, y1) = ((y + v0).max(0), (y + v1).min(frame.h as i32));
    if x1 - x0 < 12 || y1 - y0 < CLIP_MIN_VIS {
        return None;
    }
    let sub = frame.crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
    let top_cut = v0 > 0;
    // 3 lignes répétées du côté coupé : la recherche de l'icône ignore 3 lignes au bord
    let rep = |r: u32| sub.row(r).to_vec();
    let mut data = Vec::with_capacity(sub.data.len() + 6 * sub.w as usize);
    if top_cut {
        for _ in 0..3 {
            data.extend(rep(0));
        }
        data.extend_from_slice(&sub.data);
    } else {
        data.extend_from_slice(&sub.data);
        for _ in 0..3 {
            data.extend(rep(sub.h - 1));
        }
    }
    let padded = Bgr::new(sub.w, sub.h + 3, data);
    let (fx, fy, fw, fh) = foreground_bbox(&padded, !top_cut)?;
    let gap = if top_cut {
        fy - 3
    } else {
        sub.h as i32 - (fy + fh)
    };
    if gap >= CLIP_GAP {
        return Some(Clip::Whole(sub));
    }
    // lignes de l'icône visibles, dans `sub` : coupée au bord
    let (r0, r1) = if top_cut {
        (0, (fy - 3 + fh).min(sub.h as i32))
    } else {
        (fy.max(0), sub.h as i32)
    };
    let vis_h = r1 - r0;
    if vis_h < CLIP_MIN_VIS || fw < 8 {
        return None;
    }
    let icon = sub
        .crop(fx as u32, r0 as u32, fw as u32, vis_h as u32)
        .to_f32();
    // coins bas de la boîte (loupe, quantité) : ignorés s'ils sont visibles
    let (ch, cw) = ((h as f64 * CORNER_H) as i32, (w as f64 * CORNER_W) as i32);
    let ign_at =
        |bx: i32, by: i32| -> f32 { (by >= h - ch && (bx < cw || bx >= w - cw)) as u8 as f32 };
    let make = |kw: u32, blur: bool| -> (BgrF32, Vec<f32>) {
        let kh = ((kw as f64 * vis_h as f64 / fw as f64).round() as u32).max(6);
        let v = resize_area(&icon, kw, kh);
        let v = if blur { soft(&v) } else { v };
        let (nx, ny) = (nearest_taps(fw as u32, kw), nearest_taps(vis_h as u32, kh));
        let mut ig = Vec::with_capacity((kw * kh) as usize);
        for &sy in &ny {
            for &sx in &nx {
                // point de la boîte : colonne (x0 − x) + fx + sx, ligne v0 + r0 + sy
                ig.push(ign_at(x0 - x + fx + sx as i32, v0 + r0 + sy as i32));
            }
        }
        (v, ig)
    };
    let (view, ignore) = make(CLIP_KW, true);
    let (pre, ignore_pre) = make(CLIP_PRE_KW, false);
    // marge entre l'icône et le bord visible de la boîte, reportée de l'autre côté
    let margin = if top_cut { h - (v0 + r1) } else { v0 + r0 };
    let geo_h = (h - 2 * margin) as f64;
    Some(Clip::Cut(ClipView {
        view,
        pre,
        ignore,
        ignore_pre,
        fw,
        geo_h,
        top_cut,
    }))
}

/// Objet reconnu sans doute possible, et d'aucun set : on peut le jeter (mode inverse). Plus exigeant
/// qu'un cadre de set : dire « à jeter » à tort coûte plus cher que de se taire.
pub fn is_sure_other(m: &Match, catalog: &Catalog) -> bool {
    let Some(id) = m.item_id.as_deref() else {
        return false;
    };
    let second_in_set = m
        .second_id
        .as_deref()
        .is_some_and(|s| !catalog.collections_of(s).is_empty());
    catalog.collections_of(id).is_empty()
        && m.score as f64 >= INVERSE_MIN_SCORE
        && m.margin() >= MIN_MARGIN
        && !(second_in_set && m.margin() < INVERSE_MIN_GAP)
}

/// Objet de set reconnu assez nettement pour être encadré (`MIN_SCORE`, `MIN_MARGIN`).
pub fn is_collection_hit(m: &Match, catalog: &Catalog) -> bool {
    m.item_id
        .as_deref()
        .is_some_and(|id| !catalog.collections_of(id).is_empty())
        && m.score as f64 >= MIN_SCORE
        && m.margin() >= MIN_MARGIN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_like_numpy() {
        // np.percentile(np.arange(10), [0.5, 99.5]) == [0.045, 8.955]
        let v: Vec<i64> = (0..10).collect();
        assert!((percentile(&v, 0.5) - 0.045).abs() < 1e-12);
        assert!((percentile(&v, 99.5) - 8.955).abs() < 1e-12);
    }

    #[test]
    fn opening_shifts_like_opencv() {
        // relevé sous OpenCV 5.1 : bloc lignes 2-4, colonnes 2-5 → lignes 3-5, colonnes 3-6
        let (w, h) = (8, 8);
        let mut src = vec![0u8; w * h];
        for y in 2..5 {
            for x in 2..6 {
                src[y * w + x] = 1;
            }
        }
        let out = open_2x2(&src, w, h);
        for y in 0..h {
            for x in 0..w {
                let want = (3..6).contains(&y) && (3..7).contains(&x);
                assert_eq!(out[y * w + x] == 1, want, "({x}, {y})");
            }
        }
    }

    #[test]
    fn components_eight_connected() {
        let fg = [1, 0, 0, 0, 1, 0, 0, 0, 1];
        let (labels, n) = components8(&fg, 3, 3);
        assert_eq!(n, 2);
        assert!(labels.iter().zip(&fg).all(|(&l, &f)| (l > 0) == (f > 0)));
    }
}
