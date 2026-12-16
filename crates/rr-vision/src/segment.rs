//! Découpage des objets dans une grille (portage de `segment.py`) : cases occupées, puis fusion des
//! cases d'un même objet d'après les lignes de séparation du jeu (« joints »).

use std::collections::{HashMap, HashSet};

use crate::consts::{
    CLIP_TOL, DIP_MIN_CHROMA, DIP_RATIO, INSET, LINE_CONTRAST, LINE_SIDES, MAX_SPAN,
    OCC_BOTTOM_SAT, OCC_EDGE, OCC_EDGE_FRAC, RESTART_ABOVE_CHROMA, RESTART_CHROMA, RESTART_LUM,
    SEAM_SPLIT, SEPARATOR_CHROMA, SEPARATOR_LUM, TINTED_CHROMA, TINTED_LUM, TINTED_RATIO,
};
use crate::image::{Bgr, GrayF32, Img};

pub use crate::types::Kind;

/// Grille de cases carrées : coin haut gauche de la case (0, 0) en (`x`, `y`), côté `cell` en pixels
/// (flottants, en `f64` comme le Python pour arrondir les cases au même pixel), `cols` × `rows` cases.
/// Seules les lignes de pixels de [`visible_top`, `visible_bottom`) sont visibles (défilement).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grid {
    pub kind: Kind,
    pub x: f64,
    pub y: f64,
    pub cell: f64,
    pub cols: u32,
    pub rows: u32,
    pub visible_top: i32,
    pub visible_bottom: i32,
}

impl Grid {
    /// Rect `[x, y, w, h]` de la case (c, r), arrondi comme `Grid.cell_rect` du Python (arrondi au
    /// pair des demis, `round` de Python) ; `c`, `r` peuvent sortir de la grille.
    pub fn cell_rect(&self, c: i32, r: i32) -> [i32; 4] {
        let (x0, y0) = (self.x + c as f64 * self.cell, self.y + r as f64 * self.cell);
        let rnd = |v: f64| v.round_ties_even() as i32;
        [
            rnd(x0),
            rnd(y0),
            rnd(x0 + self.cell) - rnd(x0),
            rnd(y0 + self.cell) - rnd(y0),
        ]
    }
}

pub use crate::types::ItemBox;

/// Partie visible `[x, y, w, h]` de la case, ou `None` si elle est trop peu visible pour en juger.
fn cell_visible(grid: &Grid, c: i32, r: i32) -> Option<[i32; 4]> {
    let [x, y, w, h] = grid.cell_rect(c, r);
    let (y0, y1) = (y.max(grid.visible_top), (y + h).min(grid.visible_bottom));
    if y1 - y0 < 2 * INSET + 4 {
        return None;
    }
    Some([x, y0, w, y1 - y0])
}

/// Indice replié par `BORDER_REFLECT_101` (bord par défaut de `cv2.Sobel`).
fn reflect101(i: i64, n: i64) -> usize {
    if n == 1 {
        return 0;
    }
    let mut i = i;
    while i < 0 || i >= n {
        i = if i < 0 { -i } else { 2 * n - 2 - i };
    }
    i as usize
}

/// Module du gradient de Sobel 3×3 (`hypot(Sobel(dx), Sobel(dy))` en `CV_32F`), filtre séparable
/// dans l'ordre d'OpenCV (lignes puis colonnes), bord `BORDER_REFLECT_101`.
fn sobel_magnitude(g: &GrayF32) -> Vec<f32> {
    let (w, h) = (g.w as i64, g.h as i64);
    let at = |x: i64, y: i64| g.data[y as usize * w as usize + reflect101(x, w)];
    // passe horizontale : dérivée [-1, 0, 1] pour dx, lissage [1, 2, 1] pour dy
    let mut dx_row = vec![0f32; g.data.len()];
    let mut dy_row = vec![0f32; g.data.len()];
    for y in 0..h {
        for x in 0..w {
            let (l, c, r) = (at(x - 1, y), at(x, y), at(x + 1, y));
            let i = (y * w + x) as usize;
            dx_row[i] = r - l;
            dy_row[i] = l + c * 2.0 + r;
        }
    }
    let mut out = vec![0f32; g.data.len()];
    for y in 0..h {
        let (yu, yd) = (reflect101(y - 1, h), reflect101(y + 1, h));
        for x in 0..w as usize {
            let i = y as usize * w as usize + x;
            let (u, d) = (yu * w as usize + x, yd * w as usize + x);
            // passe verticale : lissage [1, 2, 1] pour dx, dérivée [-1, 0, 1] pour dy
            let gx = dx_row[u] + dx_row[i] * 2.0 + dx_row[d];
            let gy = dy_row[d] - dy_row[u];
            out[i] = gx.hypot(gy);
        }
    }
    out
}

/// Case occupée : bas de case nettement coloré (fond de rareté : vert, violet, doré…) ou contours
/// nets d'une icône. Une case vide d'un panneau semi-transparent laisse voir le décor (sable, ciel) :
/// un peu coloré partout et flou, sans le bas saturé d'un fond de rareté ni contour d'icône.
fn cell_occupied(frame: &Bgr, rect: [i32; 4]) -> bool {
    let [x, y, w, h] = rect;
    // découpage numpy frame[y+INSET : y+h-INSET, x+INSET : x+w-INSET], coupé aux bords
    let (x0, y0) = ((x + INSET).max(0), (y + INSET).max(0));
    let (x1, y1) = ((x + w - INSET).max(x0), (y + h - INSET).max(y0));
    let patch = frame.crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32);
    if patch.w == 0 || patch.h == 0 {
        return false;
    }
    let px = patch.data.as_chunks::<3>().0;
    // saturation moyenne (max − min des canaux) des 6 dernières lignes
    let bottom = &px[patch.h.saturating_sub(6) as usize * patch.w as usize..];
    let sat: u32 = bottom
        .iter()
        .map(|p| (p.iter().max().unwrap() - p.iter().min().unwrap()) as u32)
        .sum();
    if sat as f32 / bottom.len() as f32 >= OCC_BOTTOM_SAT {
        return true;
    }
    // moyenne des trois canaux en float32, comme `patch.mean(axis=2)`
    let gray: GrayF32 = Img::new(
        patch.w,
        patch.h,
        px.iter()
            .map(|p| (p[0] as f32 + p[1] as f32 + p[2] as f32) / 3.0)
            .collect(),
    );
    let gm = sobel_magnitude(&gray);
    let edges = gm.iter().filter(|&&v| v > OCC_EDGE).count();
    edges as f64 / gm.len() as f64 > OCC_EDGE_FRAC
}

/// Occupation de chaque case de la grille, ligne par ligne (`r × cols + c`) ; une case trop peu
/// visible est vide.
pub fn occupied(frame: &Bgr, grid: &Grid) -> Vec<bool> {
    let mut out = Vec::with_capacity((grid.cols * grid.rows) as usize);
    for r in 0..grid.rows as i32 {
        for c in 0..grid.cols as i32 {
            out.push(cell_visible(grid, c, r).is_some_and(|v| cell_occupied(frame, v)));
        }
    }
    out
}

/// Pixel (x, y) en entiers signés, comme la vue `_AsInt16` du Python.
fn px16(frame: &Bgr, x: i32, y: i32) -> [i16; 3] {
    let p = frame.pixel(x as u32, y as u32);
    [p[0] as i16, p[1] as i16, p[2] as i16]
}

fn chroma(p: [i16; 3]) -> i16 {
    p.iter().max().unwrap() - p.iter().min().unwrap()
}

fn lum(p: [i16; 3]) -> f64 {
    (p[0] as i32 + p[1] as i32 + p[2] as i32) as f64 / 3.0
}

/// Plus grand écart canal par canal.
fn diff(p: [i16; 3], q: [i16; 3]) -> i16 {
    (0..3).map(|i| (p[i] - q[i]).abs()).max().unwrap()
}

/// Part de la frontière entre la case (c, r) et sa voisine (droite si `horizontal`, sinon dessous)
/// où l'on voit la ligne de séparation grise du jeu. Deux objets distincts : ligne presque partout.
/// Un même objet sur 2 cases : fond continu ou icône, jamais cette ligne de façon suivie.
fn seam(frame: &Bgr, grid: &Grid, c: i32, r: i32, horizontal: bool) -> f64 {
    let [x, y, w, h] = grid.cell_rect(c, r);
    let (bx, by) = (x + w, y + h);
    let span = if horizontal {
        y.max(grid.visible_top) + INSET..(y + h).min(grid.visible_bottom) - INSET
    } else {
        x + INSET..x + w - INSET
    };
    // pixel à la position t le long de la frontière et à la distance k de celle-ci
    let at = |t: i32, k: i32| {
        if horizontal {
            px16(frame, bx + k, t)
        } else {
            px16(frame, t, by + k)
        }
    };
    let n = span.len();
    if n == 0 {
        return f64::NAN; // moyenne d'un tableau vide en numpy
    }
    let mut found = 0usize;
    for t in span {
        let (a, b) = (at(t, -5), at(t, 4));
        let (ca, cb) = (chroma(a), chroma(b));
        let mut hit = false;
        if !horizontal {
            // le fond de chaque objet est un dégradé qui repart d'un gris sombre neutre en haut de la
            // case : coloré au-dessus de la frontière, gris sombre juste dessous = début d'un autre objet
            let above = ca >= RESTART_ABOVE_CHROMA;
            hit = above
                && (1..5).any(|k| {
                    let row = at(t, k);
                    chroma(row) <= RESTART_CHROMA && lum(row) <= RESTART_LUM
                });
        }
        let around = ca.max(cb) as f64;
        let both = ca.min(cb);
        hit = hit
            || (-3..4).any(|k| {
                let ln = at(t, k);
                let (l, ch) = (lum(ln), chroma(ln));
                let gray = (ch <= SEPARATOR_CHROMA && l >= SEPARATOR_LUM.0 && l <= SEPARATOR_LUM.1)
                    || (ch <= TINTED_CHROMA
                        && l >= TINTED_LUM.0
                        && l <= TINTED_LUM.1
                        && ch as f64 <= TINTED_RATIO * around)
                    // ligne fine nettement différente de ses deux voisins, qui se ressemblent
                    // (séparateur semi-transparent teinté par le décor, entre deux objets de même fond)
                    || (diff(ln, a) > LINE_CONTRAST
                        && diff(ln, b) > LINE_CONTRAST
                        && diff(a, b) <= LINE_SIDES)
                    // fond très coloré des deux côtés, ligne nettement moins saturée : la séparation,
                    // même floutée par un changement de résolution
                    || (both >= DIP_MIN_CHROMA && ch as f64 <= DIP_RATIO * both as f64);
                let contrast = diff(ln, a) > 6 || diff(ln, b) > 6;
                gray && contrast
            });
        found += hit as usize;
    }
    found as f64 / n as f64
}

/// Union-find sur les cases (indice `r × cols + c`).
struct Sets(Vec<usize>);

impl Sets {
    fn find(&mut self, mut k: usize) -> usize {
        while self.0[k] != k {
            self.0[k] = self.0[self.0[k]];
            k = self.0[k];
        }
        k
    }

    fn union(&mut self, into: usize, from: usize) {
        let (a, b) = (self.find(into), self.find(from));
        self.0[b] = a;
    }
}

/// Découpe les objets de la grille : cases occupées, assemblage vertical puis horizontal selon les
/// joints, formes impossibles ramenées aux morceaux verticaux puis aux cases seules. Boxes triées par
/// (rangée, colonne).
pub fn segment_items(frame: &Bgr, grid: &Grid) -> Vec<ItemBox> {
    let (cols, rows) = (grid.cols as i32, grid.rows as i32);
    let occ = occupied(frame, grid);
    let idx = |c: i32, r: i32| (r * cols + c) as usize;
    let is_occ = |c: i32, r: i32| c >= 0 && r >= 0 && c < cols && r < rows && occ[idx(c, r)];
    let mut sets = Sets((0..occ.len()).collect());

    // 1. assemblage vertical (objets hauts)
    for r in 0..rows {
        for c in 0..cols {
            if is_occ(c, r)
                && is_occ(c, r + 1)
                && cell_visible(grid, c, r + 1).is_some()
                && seam(frame, grid, c, r, false) < SEAM_SPLIT
            {
                sets.union(idx(c, r), idx(c, r + 1));
            }
        }
    }
    // 2. assemblage horizontal, jugé sur toute la frontière commune de deux morceaux : une seule
    //    rangée avec une séparation nette suffit (une icône qui déborde peut cacher la ligne ailleurs)
    let vertical: Vec<usize> = (0..occ.len()).map(|k| sets.find(k)).collect();
    let mut seams: Vec<((usize, usize), f64)> = Vec::new();
    for r in 0..rows {
        for c in 0..cols {
            if is_occ(c, r) && is_occ(c + 1, r) {
                let key = (vertical[idx(c, r)], vertical[idx(c + 1, r)]);
                let v = seam(frame, grid, c, r, true);
                match seams.iter_mut().find(|(k, _)| *k == key) {
                    // max() de Python : garde le premier en cas de NaN
                    Some((_, m)) => {
                        if v > *m {
                            *m = v
                        }
                    }
                    None => seams.push((key, v)),
                }
            }
        }
    }
    for ((ka, kb), m) in seams {
        if m < SEAM_SPLIT {
            sets.union(ka, kb);
        }
    }

    let mut groups: HashMap<usize, Vec<(i32, i32)>> = HashMap::new();
    for r in 0..rows {
        for c in 0..cols {
            if is_occ(c, r) {
                groups.entry(sets.find(idx(c, r))).or_default().push((c, r));
            }
        }
    }

    let rect_of = |cells: &[(i32, i32)]| -> Option<(i32, i32, i32, i32)> {
        let c0 = cells.iter().map(|p| p.0).min()?;
        let r0 = cells.iter().map(|p| p.1).min()?;
        let w = cells.iter().map(|p| p.0).max()? - c0 + 1;
        let h = cells.iter().map(|p| p.1).max()? - r0 + 1;
        (w <= MAX_SPAN as i32 && h <= MAX_SPAN as i32 && (w * h) as usize == cells.len())
            .then_some((c0, r0, w, h))
    };

    let mut boxes = Vec::new();
    for cells in groups.values() {
        if let Some((c, r, w, h)) = rect_of(cells) {
            boxes.push(make_box(grid, c, r, w, h));
            continue;
        }
        // forme impossible : on revient aux morceaux verticaux (une fusion horizontale était fausse),
        // et, s'ils sont eux-mêmes impossibles, aux cases seules ; l'appariement tranchera
        let mut parts: HashMap<usize, Vec<(i32, i32)>> = HashMap::new();
        for &(c, r) in cells {
            parts.entry(vertical[idx(c, r)]).or_default().push((c, r));
        }
        for part in parts.values() {
            match rect_of(part) {
                Some((c, r, w, h)) => boxes.push(make_box(grid, c, r, w, h)),
                None => boxes.extend(part.iter().map(|&(c, r)| make_box(grid, c, r, 1, 1))),
            }
        }
    }
    boxes.sort_by_key(|b| (b.row, b.col));
    boxes
}

/// Box de `w` × `h` cases à partir de (c, r), coupée si plus de `CLIP_TOL` case est masquée.
fn make_box(grid: &Grid, c: i32, r: i32, w: i32, h: i32) -> ItemBox {
    let [x, y, _, _] = grid.cell_rect(c, r);
    let [x1, y1, cw, ch] = grid.cell_rect(c + w - 1, r + h - 1);
    // quelques pixels masqués ne gênent pas la reconnaissance
    let tol = CLIP_TOL * grid.cell;
    let clipped = (y as f64) < grid.visible_top as f64 - tol
        || ((y1 + ch) as f64) > grid.visible_bottom as f64 + tol;
    ItemBox {
        kind: grid.kind,
        col: c as u32,
        row: r as u32,
        w: w as u8,
        h: h as u8,
        rect: [x, y, x1 + cw - x, y1 + ch - y],
        clipped,
    }
}

// --- pavage guidé par la reconnaissance (R2) -----------------------------------------------------

/// Rangées cachées essayées au-dessus et au-dessous de la fenêtre, pour un objet coupé.
pub const HIDDEN_ROWS: i32 = 2;
/// Case visible sur moins de cette part de sa hauteur : traitée comme cachée (un liseré au bord de la
/// fenêtre ne dit rien de l'objet ; fx-3, f8-185259).
pub const SLIVER: f64 = 0.4;
/// Part masquée maximale d'une hypothèse (au-delà, la partie visible ne dit rien de l'objet).
pub const HYP_MAX_HIDDEN: f64 = 0.75;

/// Réglages du pavage : a priori tiré des joints (lignes de séparation du jeu).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileParams {
    /// Joint intérieur à une hypothèse au-delà de ce taux : pénalisé (mesuré ≤ 0,45 dans un objet).
    pub seam_in_free: f64,
    pub k_in: f64,
    /// Joint avec une case occupée voisine en deçà de ce taux : pénalisé (même objet, probablement).
    pub seam_out_free: f64,
    pub k_out: f64,
    /// Pénalité d'une hypothèse qui déborde de la fenêtre (cases cachées).
    pub hidden: f64,
}

pub const TILE: TileParams = TileParams {
    seam_in_free: 0.45,
    k_in: 0.3,
    seam_out_free: 0.3,
    k_out: 0.3,
    hidden: 0.03,
};

/// État d'une case pour le pavage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cell {
    /// Hors de la fenêtre (ou trop peu visible pour en juger).
    Hidden,
    Empty,
    Occupied,
}

/// Hypothèse d'objet : boîte de l'objet entier, lignes visibles, cases couvertes (cachées comprises)
/// et a priori (≤ 0) ajouté au score de reconnaissance.
#[derive(Debug, Clone, PartialEq)]
pub struct Hyp {
    pub b: ItemBox,
    pub vis: (i32, i32),
    pub cells: Vec<(i32, i32)>,
    /// Cases visibles et occupées (les autres sont cachées).
    pub occupied: Vec<(i32, i32)>,
    pub prior: f64,
}

/// Hypothèses d'une grille (R2) : chaque emprise du catalogue posée sur des cases occupées (ou
/// cachées, au bord de la fenêtre), avec son a priori tiré des joints.
pub fn hypotheses(frame: &Bgr, grid: &Grid, footprints: &[(u8, u8)], p: &TileParams) -> Vec<Hyp> {
    let (cols, rows) = (grid.cols as i32, grid.rows as i32);
    let (r_lo, r_hi) = (-HIDDEN_ROWS, rows + HIDDEN_ROWS);
    let nr = (r_hi - r_lo) as usize;
    let mut state = vec![Cell::Hidden; nr * cols as usize];
    let at = |c: i32, r: i32| (r - r_lo) as usize * cols as usize + c as usize;
    for r in r_lo..r_hi {
        for c in 0..cols {
            if let Some(v) = cell_visible(grid, c, r).filter(|v| v[3] as f64 >= SLIVER * grid.cell)
            {
                state[at(c, r)] = if cell_occupied(frame, v) {
                    Cell::Occupied
                } else {
                    Cell::Empty
                };
            }
        }
    }
    let st = |c: i32, r: i32| -> Cell {
        if c < 0 || c >= cols || r < r_lo || r >= r_hi {
            Cell::Hidden
        } else {
            state[at(c, r)]
        }
    };
    // joints entre cases voisines occupées : (c, r, vers la droite ?) → taux de ligne vue
    let mut seams: HashMap<(i32, i32, bool), f64> = HashMap::new();
    for r in r_lo..r_hi {
        for c in 0..cols {
            if st(c, r) != Cell::Occupied {
                continue;
            }
            if st(c + 1, r) == Cell::Occupied {
                seams.insert((c, r, true), seam(frame, grid, c, r, true));
            }
            if st(c, r + 1) == Cell::Occupied {
                seams.insert((c, r, false), seam(frame, grid, c, r, false));
            }
        }
    }
    // joint entre (c, r) et sa voisine (dc, dr) ∈ {(1, 0), (0, 1), (−1, 0), (0, −1)}
    let seam_between = |c: i32, r: i32, dc: i32, dr: i32| -> Option<f64> {
        let key = if dc + dr > 0 {
            (c, r, dc == 1)
        } else {
            (c + dc, r + dr, dc == -1)
        };
        seams.get(&key).copied().filter(|v| !v.is_nan())
    };
    let mut out = Vec::new();
    for r in r_lo..r_hi {
        for c in 0..cols {
            for &(w, h) in footprints {
                let (w, h) = (w as i32, h as i32);
                if c + w > cols {
                    continue;
                }
                let cells: Vec<(i32, i32)> = (0..h)
                    .flat_map(|j| (0..w).map(move |i| (c + i, r + j)))
                    .collect();
                if cells.iter().any(|&(cc, rr)| st(cc, rr) == Cell::Empty)
                    || !cells.iter().any(|&(cc, rr)| st(cc, rr) == Cell::Occupied)
                {
                    continue;
                }
                let b = make_box(grid, c, r, w, h);
                let [_, y, _, bh] = b.rect;
                let vis = (y.max(grid.visible_top), (y + bh).min(grid.visible_bottom));
                let hidden_part = 1.0 - (vis.1 - vis.0).max(0) as f64 / bh as f64;
                if hidden_part > HYP_MAX_HIDDEN {
                    continue;
                }
                // a priori : joints francs à l'intérieur, joints absents vers une voisine occupée
                let inside = |cc: i32, rr: i32| cells.contains(&(cc, rr));
                let (mut pen_in, mut pen_out) = (0.0, 0.0);
                for &(cc, rr) in &cells {
                    for (dc, dr) in [(1, 0), (0, 1), (-1, 0), (0, -1)] {
                        let (nc, nr) = (cc + dc, rr + dr);
                        let Some(sv) = seam_between(cc, rr, dc, dr) else {
                            continue;
                        };
                        if inside(nc, nr) {
                            if dc + dr > 0 {
                                pen_in += (sv - p.seam_in_free).max(0.0);
                            }
                        } else {
                            pen_out += (p.seam_out_free - sv).max(0.0);
                        }
                    }
                }
                let hid = cells.iter().any(|&(cc, rr)| st(cc, rr) == Cell::Hidden);
                let prior = -p.k_in * pen_in - p.k_out * pen_out - if hid { p.hidden } else { 0.0 };
                let b = ItemBox {
                    row: r.max(0) as u32,
                    ..b
                };
                let occupied = cells
                    .iter()
                    .copied()
                    .filter(|&(cc, rr)| st(cc, rr) == Cell::Occupied)
                    .collect();
                out.push(Hyp {
                    b,
                    vis,
                    cells,
                    occupied,
                    prior,
                });
            }
        }
    }
    out
}

/// Pavage glouton (R2, prototype `seg_recog.py`) : hypothèses par score + a priori décroissant (à
/// égalité, la plus grande), chacune retenue si aucune de ses cases n'est déjà prise. Indices des
/// hypothèses retenues. Les cases `taken` sont déjà prises (objets sûrs).
pub fn tile(hyps: &[Hyp], scores: &[f64], taken: &[(i32, i32)]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..hyps.len()).collect();
    let area = |i: usize| hyps[i].cells.len();
    order.sort_by(|&a, &b| {
        let (sa, sb) = (scores[a] + hyps[a].prior, scores[b] + hyps[b].prior);
        sb.total_cmp(&sa).then_with(|| area(b).cmp(&area(a)))
    });
    let mut used: std::collections::HashSet<(i32, i32)> = taken.iter().copied().collect();
    let mut chosen = Vec::new();
    for i in order {
        if hyps[i].cells.iter().any(|k| used.contains(k)) {
            continue;
        }
        used.extend(hyps[i].cells.iter().copied());
        chosen.push(i);
    }
    chosen
}

/// États du pavage exact : cases couvertes → (valeur, état précédent, hypothèse posée).
type States = HashMap<u32, (f64, u32, Option<usize>)>;

/// Pavage exact (R2) : parmi les pavages qui couvrent chaque case occupée exactement une fois (les
/// cases cachées au plus une fois), celui qui maximise la somme, sur les cases occupées, du score
/// plus l'a priori de l'objet qui la couvre. Programmation dynamique case par case (ordre ligne par
/// ligne), l'état étant les cases déjà couvertes dans une fenêtre de `cols × hauteur max` cases.
/// `None` si une emprise est trop haute pour la fenêtre (le pavage glouton prend le relais).
pub fn tile_exact(
    hyps: &[Hyp],
    scores: &[f64],
    taken: &[(i32, i32)],
    cols: i32,
) -> Option<Vec<usize>> {
    if hyps.is_empty() {
        return Some(Vec::new());
    }
    let r_lo = hyps
        .iter()
        .flat_map(|h| h.cells.iter().map(|c| c.1))
        .min()?;
    let r_hi = hyps
        .iter()
        .flat_map(|h| h.cells.iter().map(|c| c.1))
        .max()?
        + 1;
    let max_h = hyps.iter().map(|h| h.b.h as i32).max()?;
    let win = (cols * max_h) as usize;
    if win > 24 {
        return None;
    }
    let idx = |c: i32, r: i32| ((r - r_lo) * cols + c) as usize;
    let n = ((r_hi - r_lo) * cols) as usize;
    let taken: HashSet<usize> = taken
        .iter()
        .filter(|c| c.1 >= r_lo && c.1 < r_hi && c.0 >= 0 && c.0 < cols)
        .map(|&(c, r)| idx(c, r))
        .collect();
    let mut must = vec![false; n];
    // hypothèses par case d'ancrage (haut gauche) : (indice, masque relatif, valeur)
    let mut at: Vec<Vec<(usize, u32, f64)>> = vec![Vec::new(); n];
    for (k, h) in hyps.iter().enumerate() {
        let a = h.cells.iter().map(|&(c, r)| idx(c, r)).min()?;
        let mut mask = 0u32;
        for &(c, r) in &h.cells {
            let off = idx(c, r) - a;
            if off >= win {
                return None;
            }
            mask |= 1 << off;
        }
        for &(c, r) in &h.occupied {
            must[idx(c, r)] = true;
        }
        let value = (scores[k] + h.prior) * h.occupied.len() as f64;
        at[a].push((k, mask, value));
    }
    // états : cases couvertes de i à i + win − 1 → (valeur, état précédent, hypothèse posée)
    let mut steps: Vec<States> = Vec::with_capacity(n + 1);
    let mut cur: States = HashMap::new();
    cur.insert(0, (0.0, 0, None));
    for i in 0..n {
        let mut next: States = HashMap::new();
        let mut push = |st: u32, v: f64, prev: u32, hyp: Option<usize>| {
            let e = next.entry(st).or_insert((f64::NEG_INFINITY, 0, None));
            if v > e.0 {
                *e = (v, prev, hyp);
            }
        };
        for (&st, &(v, _, _)) in &cur {
            let covered = st & 1 == 1 || taken.contains(&i);
            if covered || !must[i] {
                // case déjà couverte, ou facultative (cachée, vide) : on passe
                push(st >> 1, v, st, None);
            }
            if !covered {
                for &(k, mask, val) in &at[i] {
                    if st & mask == 0
                        && !hyps[k]
                            .cells
                            .iter()
                            .any(|&(c, r)| taken.contains(&idx(c, r)))
                    {
                        push((st | mask) >> 1, v + val, st, Some(k));
                    }
                }
            }
        }
        steps.push(std::mem::replace(&mut cur, next));
    }
    // meilleur état final, puis remontée
    let (mut st, _) = cur
        .iter()
        .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
        .map(|(s, v)| (*s, v.0))?;
    let mut chosen = Vec::new();
    let mut table = cur;
    for i in (0..n).rev() {
        let (_, prev, hyp) = table[&st];
        if let Some(k) = hyp {
            chosen.push(k);
        }
        st = prev;
        table = steps.pop()?;
        debug_assert!(table.contains_key(&st) || i == 0);
    }
    chosen.reverse();
    Some(chosen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Grid {
        Grid {
            kind: Kind::Bag,
            x: 10.5,
            y: 20.0,
            cell: 62.5,
            cols: 6,
            rows: 9,
            visible_top: 20,
            visible_bottom: 300,
        }
    }

    #[test]
    fn cell_rect_rounds_half_to_even() {
        // 10,5 → 10 ; 73,0 → 73 ; 135,5 → 136 (comme round() de Python)
        assert_eq!(grid().cell_rect(0, 0), [10, 20, 63, 62]);
        assert_eq!(grid().cell_rect(1, 1), [73, 82, 63, 63]);
        assert_eq!(grid().cell_rect(2, 0)[0], 136);
    }

    #[test]
    fn hidden_cells_are_not_visible() {
        let g = grid();
        assert!(cell_visible(&g, 0, 3).is_some());
        // case 4 : y de 270 à 332, 30 px visibles ; case 5 : rien
        assert_eq!(cell_visible(&g, 0, 4), Some([10, 270, 63, 30]));
        assert_eq!(cell_visible(&g, 0, 5), None);
    }

    fn hyp(c: i32, r: i32, w: i32, h: i32) -> Hyp {
        let cells: Vec<(i32, i32)> = (0..h)
            .flat_map(|j| (0..w).map(move |i| (c + i, r + j)))
            .collect();
        Hyp {
            b: make_box(&grid(), c, r, w, h),
            vis: (0, 1000),
            occupied: cells.clone(),
            cells,
            prior: 0.0,
        }
    }

    #[test]
    fn exact_tiling_maximises_score_per_cell() {
        // fx-14 : 2x1 à 0,748 contre deux 1x1 à 0,546 et 0,764 ; le glouton prend le 1x1 à 0,764
        let hyps = [hyp(3, 0, 2, 1), hyp(3, 0, 1, 1), hyp(4, 0, 1, 1)];
        let scores = [0.748, 0.546, 0.764];
        assert_eq!(tile(&hyps, &scores, &[]), vec![2, 1]);
        assert_eq!(tile_exact(&hyps, &scores, &[], 6), Some(vec![0]));
        // deux objets nets ne sont pas fusionnés en un 2x1 médiocre
        assert_eq!(
            tile_exact(&hyps, &[0.6, 0.95, 0.95], &[], 6),
            Some(vec![1, 2])
        );
    }

    #[test]
    fn exact_tiling_covers_each_cell_once_and_skips_taken() {
        let hyps = [
            hyp(0, 0, 1, 2),
            hyp(0, 0, 1, 1),
            hyp(0, 1, 1, 1),
            hyp(1, 0, 1, 1),
            hyp(0, 1, 2, 1),
            hyp(1, 1, 1, 1),
        ];
        let scores = [0.9, 0.5, 0.5, 0.8, 0.95, 0.4];
        // (1, 1) déjà pris par un objet sûr : le 2x1 du bas est impossible
        let got = tile_exact(&hyps, &scores, &[(1, 1)], 6).unwrap();
        assert_eq!(got, vec![0, 3]);
        let got = tile_exact(&hyps, &scores, &[], 6).unwrap();
        let mut cells: Vec<(i32, i32)> = got.iter().flat_map(|&k| hyps[k].cells.clone()).collect();
        cells.sort();
        assert_eq!(cells, vec![(0, 0), (0, 1), (1, 0), (1, 1)]);
    }

    #[test]
    fn clipped_box_beyond_tolerance() {
        let g = grid();
        assert!(!make_box(&g, 0, 0, 1, 1).clipped);
        assert!(make_box(&g, 0, 4, 1, 1).clipped);
    }
}
