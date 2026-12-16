//! Grilles d'inventaire (coffre et sac) dans une capture d'écran.
//!
//! 1. **Mise en page (R1)** : la position des grilles est fixée par l'interface du jeu, à l'échelle
//!    de la hauteur de l'écran. On essaie les mises en page connues (4:3, 16:9 natif, jeu 4:3 dans
//!    un écran plus large), on vérifie la présence de chaque panneau par ses séparateurs de colonnes,
//!    on choisit le haut (avec ou sans onglets), on cale la grille sur l'interface (« ESC FERMER »)
//!    et on trouve la phase du défilement en repliant les lignes horizontales modulo la case.
//! 2. **Secours** : portage de `grid.find_grids` du Python (recherche de lignes régulières) quand
//!    aucune mise en page ne colle.

use std::sync::OnceLock;

use crate::image::{resize_area, Bgr, Gray};
use crate::segment::Grid;
use crate::types::Kind;

// --- constantes du Python (grid.py) ---------------------------------------------------------------

pub const MIN_INTERIOR_LINES: usize = 4; // au moins 5 colonnes
pub const MIN_CELL: f64 = 30.0;
pub const MAX_CELL: f64 = 200.0;
// une case fait 5,75 % de la hauteur en 4:3 (62 px en 1080p) et 7 % en 16:9 natif (76 px) : on écarte les autres pas
pub const CELL_FRAC: (f64, f64) = (0.052, 0.078);
pub const GRID_COLS: u32 = 6; // coffres et sac ont toujours 6 colonnes
pub const WEAK_LINE: f64 = 0.5; // ligne de colonne < 50 % de la force médiane, en bout de suite : décor
pub const PANEL_MAX_LUM: f64 = 140.0; // fond d'un panneau d'inventaire (mesuré 45–90) ; ciel, sable ≈ 190
pub const PANEL_MAX_SAT: f64 = 28.0; // saturation du fond flou d'un panneau (mesuré ≤ 20 ; bas d'objets colorés ≈ 35)
pub const QUICK_BAND: (f64, f64) = (0.31, 0.72); // bande verticale toujours couverte par les grilles (330–780 px en 1080p)
pub const QUICK_STEP: usize = 3; // une rangée de pixels sur trois
pub const QUICK_COVER: f64 = 0.3; // part des rangées où une ligne de colonne doit être vue
pub const PAIR_GAP: f64 = 0.66; // écart entre coffre et sac, en cases (41 px en 1080p)
pub const D: usize = 3; // écart avec les voisins pour reconnaître une ligne fine
pub const THIN_DIFF: i16 = 12;
pub const COVERAGE: f64 = 0.3;
pub const FLAT_RANGE: i16 = 10;
pub const SHARP_DIFF: i16 = 20; // écart entre pixels voisins qui signale un contour net
pub const SHARP_FRAC: f64 = 0.01; // le décor flou derrière un panneau semi-transparent n'en a (presque) aucun
pub const MAX_HEIGHT: u32 = 1600; // au-delà, détection sur image réduite (les seuils sont réglés pour ~1080 px)
pub const STEP_DIFF: i16 = 30;
pub const EDGE_DIFF: i16 = 6;
pub const EDGE_FRAC: f64 = 0.6;

// --- mise en page (R1) ---------------------------------------------------------------------------

/// Présence d'un panneau ou d'une rangée : part médiane des rangées de pixels où chacun des
/// 5 séparateurs intérieurs est vu (prototype `fixed_grid.py` ; mesuré ≥ 0,43 sur les panneaux du
/// banc, ≤ 0,07 sans panneau, bande du bas).
pub const SEP_PRESENT: f64 = 0.25;
/// Gabarit d'interface trouvé : corrélation normalisée minimale (prototype `chrome.py`).
pub const ANCHOR_MIN: f64 = 0.6;
/// Recherche d'un gabarit autour de sa position attendue, en pixels.
pub const ANCHOR_RADIUS: i32 = 6;
/// Demi-largeur (px) de la bande de lignes horizontales dont on prend le centre comme ligne de rangée.
pub const PHASE_BAND: f64 = 3.0;
/// Recalage fin de la phase sur l'espace entre deux rangées : au plus ce décalage (px), et écart de
/// couleur toléré avec le fond du panneau.
pub const GAP_SHIFT: f64 = 2.0;
pub const GAP_COLOR: i16 = 10;
/// Recalage des séparateurs de colonnes autour de leur position attendue, en pixels.
pub const SEP_SEARCH: i32 = 3;
/// Sans « ESC FERMER » reconnu, part minimale des traits de séparateur gris (mesuré ≥ 0,39 sur les
/// inventaires du banc ; herbe d'une pelouse : 0,09).
pub const SEP_GREY_MIN: f64 = 0.3;
/// Écart maximal entre canaux d'un pixel de séparateur « gris ».
pub const SEP_GREY_CHROMA: i16 = 14;

/// Mise en page d'un format d'écran, en pixels d'un écran de 1080 px de haut (le jeu met son
/// interface à l'échelle de la hauteur).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Largeur de la zone de jeu rapportée à la hauteur (4/3, 16/9).
    pub aspect: f64,
    pub cell: f64,
    /// Bord gauche des grilles du coffre et du sac.
    pub container_x: f64,
    pub bag_x: f64,
    /// Haut visible : sans onglets, avec onglets (COFFRE | CARGAISONS).
    pub tops: [f64; 2],
    pub bottom: f64,
    /// Gabarits « TOUT PRENDRE », « ESC FERMER » et onglet : (PNG, x, y) dans la zone de jeu.
    anchors: [Option<(&'static [u8], f64, f64)>; 3],
}

const TOUT_PRENDRE: usize = 0;
const ESC_FERMER: usize = 1;
const ONGLET: usize = 2;

/// 1440x1080 : relevé sur les captures du banc (fx-1, fx-8).
pub const LAYOUT_4_3: Layout = Layout {
    aspect: 4.0 / 3.0,
    cell: 62.12,
    container_x: 366.9,
    bag_x: 781.4,
    tops: [254.0, 315.0],
    bottom: 812.0,
    anchors: [
        Some((
            include_bytes!("../assets/4x3-tout-prendre.png"),
            628.0,
            834.0,
        )),
        Some((
            include_bytes!("../assets/4x3-esc-fermer.png"),
            1306.0,
            834.0,
        )),
        Some((include_bytes!("../assets/4x3-onglet.png"), 372.0, 262.0)),
    ],
};

/// 1920x1080 natif : relevé sur fx-16 et fx-17 (pas de capture à onglets : haut à onglets supposé
/// à la même distance, en cases, qu'en 4:3).
pub const LAYOUT_16_9: Layout = Layout {
    aspect: 16.0 / 9.0,
    cell: 76.0,
    container_x: 607.5,
    bag_x: 1114.5,
    tops: [191.0, 266.0],
    bottom: 874.0,
    anchors: [
        Some((
            include_bytes!("../assets/16x9-tout-prendre.png"),
            920.0,
            900.0,
        )),
        Some((
            include_bytes!("../assets/16x9-esc-fermer.png"),
            1750.0,
            900.0,
        )),
        None,
    ],
};

/// Gabarit décodé (niveaux de gris).
struct Template {
    w: usize,
    h: usize,
    /// Valeurs centrées (moins la moyenne) et norme.
    centered: Vec<f64>,
    norm: f64,
}

fn template(png: &'static [u8]) -> Template {
    let rgb = ::image::load_from_memory(png)
        .expect("gabarit d'interface")
        .into_rgb8();
    let (w, h) = rgb.dimensions();
    let mut data = rgb.into_raw();
    for p in data.as_chunks_mut::<3>().0 {
        p.swap(0, 2);
    }
    let g = Bgr::new(w, h, data).to_gray();
    let mean = g.data.iter().map(|&v| v as f64).sum::<f64>() / g.data.len() as f64;
    let centered: Vec<f64> = g.data.iter().map(|&v| v as f64 - mean).collect();
    let norm = centered.iter().map(|v| v * v).sum::<f64>().sqrt();
    Template {
        w: w as usize,
        h: h as usize,
        centered,
        norm,
    }
}

/// Gabarits décodés une fois : [mise en page][ancre].
fn templates(l: &Layout) -> &'static [Option<Template>; 3] {
    static T43: OnceLock<[Option<Template>; 3]> = OnceLock::new();
    static T169: OnceLock<[Option<Template>; 3]> = OnceLock::new();
    let cell = if l.aspect < 1.5 { &T43 } else { &T169 };
    cell.get_or_init(|| l.anchors.map(|a| a.map(|(png, _, _)| template(png))))
}

/// Meilleure corrélation normalisée (`TM_CCOEFF_NORMED`) du gabarit autour de (x, y), à
/// ±`ANCHOR_RADIUS` px : (score, dx, dy). Score 0 hors de l'image.
fn find_anchor(gray: &Gray, t: &Template, x: i32, y: i32) -> (f64, i32, i32) {
    let mut best = (0.0, 0, 0);
    let n = (t.w * t.h) as f64;
    for dy in -ANCHOR_RADIUS..=ANCHOR_RADIUS {
        for dx in -ANCHOR_RADIUS..=ANCHOR_RADIUS {
            let (x0, y0) = (x + dx, y + dy);
            if x0 < 0
                || y0 < 0
                || x0 as usize + t.w > gray.w as usize
                || y0 as usize + t.h > gray.h as usize
            {
                continue;
            }
            let (mut s, mut ss, mut st) = (0f64, 0f64, 0f64);
            for r in 0..t.h {
                let row = &gray.row(y0 as u32 + r as u32)[x0 as usize..x0 as usize + t.w];
                let tr = &t.centered[r * t.w..(r + 1) * t.w];
                for (&v, &tv) in row.iter().zip(tr) {
                    let v = v as f64;
                    s += v;
                    ss += v * v;
                    st += v * tv;
                }
            }
            let var = ss - s * s / n;
            if var <= 1e-9 || t.norm <= 1e-9 {
                continue;
            }
            let c = st / (var.sqrt() * t.norm);
            if c > best.0 {
                best = (c, dx, dy);
            }
        }
    }
    best
}

// --- lignes fines -------------------------------------------------------------------------------

/// Masques de lignes fines de `_thin_lines`, calculés à la demande, point par point.
struct Lines<'a> {
    frame: &'a Bgr,
    gray: &'a Gray,
}

impl Lines<'_> {
    fn g(&self, x: usize, y: usize) -> i16 {
        self.gray.data[y * self.gray.w as usize + x] as i16
    }

    fn c(&self, x: usize, y: usize) -> [i16; 3] {
        let i = (y * self.frame.w as usize + x) * 3;
        let d = &self.frame.data;
        [d[i] as i16, d[i + 1] as i16, d[i + 2] as i16]
    }

    /// Ligne fine : plus claire ou plus sombre que ses deux voisins à `d` px, qui se ressemblent.
    fn thin(a: i16, l: i16, r: i16) -> bool {
        (2 * a - l - r).abs() > THIN_DIFF
            && (a - l).signum() == (a - r).signum()
            && (l - r).abs() < THIN_DIFF
    }

    /// Pixel d'une ligne verticale (`_thin_lines(gray, axis=1)`).
    fn v(&self, x: usize, y: usize) -> bool {
        let w = self.gray.w as usize;
        [2, D].iter().any(|&d| {
            x >= d && x + d < w && Self::thin(self.g(x, y), self.g(x - d, y), self.g(x + d, y))
        })
    }

    /// Pixel d'une ligne horizontale ou d'une marche nette, mesurée sur le canal qui varie le plus
    /// (`_thin_lines(gray, axis=0, steps=True, color=color)`).
    fn h(&self, x: usize, y: usize) -> bool {
        let h = self.gray.h as usize;
        if [2, D].iter().any(|&d| {
            y >= d && y + d < h && Self::thin(self.g(x, y), self.g(x, y - d), self.g(x, y + d))
        }) {
            return true;
        }
        if y >= 2 && y + 2 < h {
            let (a, b) = (self.c(x, y + 2), self.c(x, y - 2));
            return (0..3).map(|k| (a[k] - b[k]).abs()).max().unwrap() > STEP_DIFF;
        }
        false
    }
}

/// Part médiane, sur les 5 séparateurs intérieurs, des rangées de [y0, y1) où le séparateur est vu
/// (à un pixel près).
fn sep_coverage(lines: &Lines, x0: f64, cell: f64, y0: i32, y1: i32) -> f64 {
    let covs = sep_covs(lines, x0, cell, y0, y1);
    covs[covs.len() / 2]
}

/// Deuxième meilleure couverture des 5 séparateurs intérieurs : une rangée garnie d'objets de 2
/// cases n'en montre que 2 ou 3, mais toujours au moins 2.
fn row_seen(lines: &Lines, x0: f64, cell: f64, y0: i32, y1: i32) -> f64 {
    let covs = sep_covs(lines, x0, cell, y0, y1);
    covs[covs.len() - 2]
}

/// Couvertures des 5 séparateurs intérieurs sur [y0, y1), croissantes.
fn sep_covs(lines: &Lines, x0: f64, cell: f64, y0: i32, y1: i32) -> Vec<f64> {
    let (w, h) = (lines.gray.w as i32, lines.gray.h as i32);
    let (y0, y1) = (y0.max(0), y1.min(h));
    if y1 <= y0 {
        return vec![0.0; GRID_COLS as usize - 1];
    }
    let mut covs: Vec<f64> = (1..GRID_COLS)
        .map(|k| {
            let xi = (x0 + k as f64 * cell).round() as i32;
            if xi - 1 < 0 || xi + 2 > w {
                return 0.0;
            }
            let seen = (y0..y1)
                .filter(|&y| (xi - 1..xi + 2).any(|x| lines.v(x as usize, y as usize)))
                .count();
            seen as f64 / (y1 - y0) as f64
        })
        .collect();
    covs.sort_by(f64::total_cmp);
    covs
}

/// Part médiane, sur les 5 séparateurs intérieurs, des rangées de [y0, y1) où le trait vu est gris
/// (parmi celles où un trait est vu). Les séparateurs du jeu sont gris ; une texture (herbe,
/// feuillage) donne aussi des traits fins aux mêmes places, mais colorés.
fn sep_grey(lines: &Lines, x0: f64, cell: f64, y0: i32, y1: i32) -> f64 {
    let (w, h) = (lines.gray.w as i32, lines.gray.h as i32);
    let (y0, y1) = (y0.max(0), y1.min(h));
    let mut fr: Vec<f64> = (1..GRID_COLS)
        .map(|k| {
            let xi = (x0 + k as f64 * cell).round() as i32;
            if xi - 1 < 0 || xi + 2 > w {
                return 0.0;
            }
            let (mut seen, mut grey) = (0usize, 0usize);
            for y in y0..y1 {
                let mut line = (xi - 1..xi + 2).filter(|&x| lines.v(x as usize, y as usize));
                let Some(first) = line.next() else { continue };
                seen += 1;
                let is_grey = |x: i32| {
                    let c = lines.c(x as usize, y as usize);
                    c.iter().max().unwrap() - c.iter().min().unwrap() <= SEP_GREY_CHROMA
                };
                if is_grey(first) || line.any(is_grey) {
                    grey += 1;
                }
            }
            if seen == 0 {
                0.0
            } else {
                grey as f64 / seen as f64
            }
        })
        .collect();
    fr.sort_by(f64::total_cmp);
    fr[fr.len() / 2]
}

/// Grilles selon une mise en page, la zone de jeu commençant à `ox` : panneaux présents et leur
/// couverture (bande du bas).
fn layout_detect(frame: &Bgr, gray: &Gray, l: &Layout, ox: f64) -> Vec<(Grid, f64)> {
    let lines = Lines { frame, gray };
    let s = frame.h as f64 / 1080.0;
    let cell = l.cell * s;
    // gabarits : seulement à l'échelle où ils ont été découpés
    let mut score = [0.0; 3];
    let (mut dx, mut dy) = (0.0, 0.0);
    if (s - 1.0).abs() < 0.01 {
        for (k, t) in templates(l).iter().enumerate() {
            if let (Some(t), Some((_, ax, ay))) = (t, l.anchors[k]) {
                let (sc, ddx, ddy) =
                    find_anchor(gray, t, (ox + ax).round() as i32, ay.round() as i32);
                score[k] = sc;
                if k == ESC_FERMER && sc >= ANCHOR_MIN {
                    (dx, dy) = (ddx as f64, ddy as f64);
                }
            }
        }
    }
    let bottom = l.bottom * s + dy;
    let mut out = Vec::new();
    for (kind, px) in [(Kind::Container, l.container_x), (Kind::Bag, l.bag_x)] {
        let x0 = ox + px * s + dx;
        let cov = sep_coverage(
            &lines,
            x0,
            cell,
            (bottom - 3.0 * cell) as i32,
            bottom as i32 - 4,
        );
        let anchored = kind == Kind::Container && score[TOUT_PRENDRE] >= ANCHOR_MIN;
        if cov < SEP_PRESENT && !anchored {
            continue;
        }
        let tops = l.tops.map(|t| t * s + dy);
        let first_row =
            |t: f64| row_seen(&lines, x0, cell, t as i32 + 4, (t + cell - 4.0) as i32);
        let top = if kind == Kind::Container && score[ONGLET] >= ANCHOR_MIN {
            Some(tops[1])
        } else if anchored && l.anchors[ONGLET].is_none() {
            // sans gabarit d'onglet (16:9), le haut à onglets n'est jamais confirmé : un coffre ancré
            // commence à la première rangée, même si elle est garnie (fond doré : séparateurs peu vus)
            Some(tops[0])
        } else {
            tops.iter().copied().find(|&t| first_row(t) >= SEP_PRESENT)
        };
        let Some(top) = top.or(anchored.then_some(tops[0])) else {
            continue;
        };
        let (x0, cell_x) = refine_columns(&lines, x0, cell, top, bottom);
        // gabarits lisibles mais ni « ESC FERMER » ni « TOUT PRENDRE » : il faut des séparateurs gris
        let unconfirmed = (s - 1.0).abs() < 0.01 && score[ESC_FERMER] < ANCHOR_MIN && !anchored;
        if unconfirmed
            && sep_grey(&lines, x0, cell_x, top as i32 + 4, bottom as i32 - 4) < SEP_GREY_MIN
        {
            continue;
        }
        let (top, bottom) = (top.round() as i32, bottom.round() as i32);
        let y = row_phase(&lines, x0, cell, top, bottom);
        let rows = ((bottom as f64 - y - 2.0) / cell).ceil().max(1.0) as u32;
        out.push((
            Grid {
                kind,
                x: x0,
                y,
                cell: cell_x,
                cols: GRID_COLS,
                rows,
                visible_top: top,
                visible_bottom: bottom,
            },
            cov,
        ));
    }
    out
}

/// Séparateurs de colonnes recalés : chaque séparateur intérieur nettement vu est cherché à
/// ±`SEP_SEARCH` px de sa place, puis bord gauche et case ajustés (moindres carrés). Sans assez de
/// séparateurs nets, la mise en page reste telle quelle.
fn refine_columns(lines: &Lines, x0: f64, cell: f64, top: f64, bottom: f64) -> (f64, f64) {
    let (y0, y1) = (top as i32 + 4, bottom as i32 - 4);
    if y1 - y0 < 10 {
        return (x0, cell);
    }
    let w = lines.gray.w as i32;
    let mut pts = Vec::new();
    for k in 1..GRID_COLS {
        let xe = x0 + k as f64 * cell;
        let xi = xe.round() as i32;
        let cov: Vec<(i32, f64)> = (xi - SEP_SEARCH..=xi + SEP_SEARCH)
            .filter(|&x| x >= D as i32 && x + (D as i32) < w)
            .map(|x| {
                let n = (y0..y1)
                    .filter(|&y| lines.v(x as usize, y as usize))
                    .count();
                (x, n as f64 / (y1 - y0) as f64)
            })
            .collect();
        let Some(&(_, best)) = cov.iter().max_by(|a, b| a.1.total_cmp(&b.1)) else {
            continue;
        };
        if best < 2.0 * SEP_PRESENT {
            continue;
        }
        // centre des colonnes proches du maximum (une ligne de 2 px est vue sur ses deux bords)
        let near: Vec<&(i32, f64)> = cov.iter().filter(|c| c.1 >= 0.7 * best).collect();
        let wsum: f64 = near.iter().map(|c| c.1).sum();
        let xc = near.iter().map(|c| c.0 as f64 * c.1).sum::<f64>() / wsum;
        pts.push((k as f64, xc));
    }
    if pts.len() < 3 {
        return (x0, cell);
    }
    let n = pts.len() as f64;
    let km = pts.iter().map(|p| p.0).sum::<f64>() / n;
    let xm = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let skk: f64 = pts.iter().map(|p| (p.0 - km).powi(2)).sum();
    let skx: f64 = pts.iter().map(|p| (p.0 - km) * (p.1 - xm)).sum();
    let c = skx / skk;
    let x = xm - c * km;
    if (c - cell).abs() > 0.5 || (x - x0).abs() > SEP_SEARCH as f64 {
        return (x0, cell);
    }
    (x, c)
}

/// Ligne de la rangée 0 (au plus une case au-dessus du haut visible) : lignes horizontales de la
/// fenêtre repliées modulo la case (histogramme au quart de pixel, lissé).
fn row_phase(lines: &Lines, x0: f64, cell: f64, top: i32, bottom: i32) -> f64 {
    let h = lines.gray.h as i32;
    let (xa, xb) = (
        (x0 + 3.0) as usize,
        (x0 + GRID_COLS as f64 * cell - 3.0) as usize,
    );
    let xb = xb.min(lines.gray.w as usize);
    let n = (cell * 4.0).round() as usize;
    let mut hist = vec![0f64; n];
    for y in top.max(0)..bottom.min(h) {
        let v =
            (xa..xb).filter(|&x| lines.h(x, y as usize)).count() as f64 / (xb - xa).max(1) as f64;
        hist[((y as f64 % cell) * 4.0).round() as usize % n] += v;
    }
    // moyenne glissante circulaire sur 5 quarts de pixel
    let smooth: Vec<f64> = (0..n)
        .map(|i| (0..5).map(|k| hist[(i + n + k - 2) % n]).sum::<f64>() / 5.0)
        .collect();
    let k = (0..n).fold(0, |b, i| if smooth[i] > smooth[b] { i } else { b });
    // centre de la bande autour du pic (en 16:9, l'espace entre deux rangées fait ~5 px : le pic
    // tombe sur l'un de ses bords) : barycentre à ±PHASE_BAND px, au-dessus du niveau médian
    let mut sorted = smooth.clone();
    sorted.sort_by(f64::total_cmp);
    let base = sorted[n / 2];
    let r = (PHASE_BAND * 4.0) as i64;
    let (mut sw, mut sx) = (0.0, 0.0);
    for d in -r..=r {
        let v = (smooth[(k as i64 + d).rem_euclid(n as i64) as usize] - base).max(0.0);
        sw += v;
        sx += v * d as f64;
    }
    let phase = (k as f64 + if sw > 0.0 { sx / sw } else { 0.0 }) / 4.0;
    let phase = phase + gap_shift(lines, xa, xb, phase, cell, top, bottom);
    let mut y = phase + ((top as f64 - phase) / cell).floor() * cell;
    if top as f64 - y > cell - 1.5 {
        y += cell;
    }
    y
}

/// Recalage fin de la phase sur l'espace entre deux rangées : le pic des lignes horizontales tombe
/// sur le bord le plus net (bas clair d'un objet → espace), alors que la case doit commencer dans
/// l'espace, sans la dernière ligne de l'objet du dessus (fx-16 : 0,60 au lieu de 0,94 pour un pixel).
/// L'espace laisse voir le fond du panneau, de la couleur relevée juste au-dessus de la fenêtre.
/// Décalage (px) dans ±`GAP_SHIFT`, 0 sans indice net.
fn gap_shift(
    lines: &Lines,
    xa: usize,
    xb: usize,
    phase: f64,
    cell: f64,
    top: i32,
    bottom: i32,
) -> f64 {
    let (h, w) = (lines.gray.h as i32, lines.gray.w as usize);
    let xb = xb.min(w);
    if top - 6 < 0 || xb <= xa {
        return 0.0;
    }
    // couleur du fond : médiane par canal des lignes top−6..top−2
    let mut ch: [Vec<i16>; 3] = Default::default();
    for y in top - 6..top - 2 {
        for x in xa..xb {
            let p = lines.c(x, y as usize);
            for k in 0..3 {
                ch[k].push(p[k]);
            }
        }
    }
    let r: [i16; 3] = std::array::from_fn(|k| {
        ch[k].sort_unstable();
        ch[k][ch[k].len() / 2]
    });
    let count = |d: f64| -> usize {
        let mut n = 0;
        let mut k = ((top as f64 + 2.0 - phase - d) / cell).ceil() as i64;
        loop {
            let y = (phase + d + k as f64 * cell).round() as i32;
            if y >= (bottom - 2).min(h) {
                break;
            }
            n += (xa..xb)
                .filter(|&x| {
                    let p = lines.c(x, y as usize);
                    (0..3).all(|q| (p[q] - r[q]).abs() <= GAP_COLOR)
                })
                .count();
            k += 1;
        }
        n
    };
    let base = count(0.0);
    let mut best = (base, 0.0);
    for i in 1..=(GAP_SHIFT * 2.0) as i32 {
        for d in [i as f64 * 0.5, -i as f64 * 0.5] {
            let n = count(d);
            if n > best.0 {
                best = (n, d);
            }
        }
    }
    let rows = ((bottom - top) as f64 / cell).max(1.0);
    if best.0 as f64 > 1.2 * base as f64 && best.0 as f64 >= 0.2 * rows * (xb - xa) as f64 {
        best.1
    } else {
        0.0
    }
}

/// Mises en page à essayer pour cette image : (mise en page, début de la zone de jeu).
fn layouts_for(w: u32, h: u32) -> Vec<(&'static Layout, f64)> {
    let (w, h) = (w as f64, h as f64);
    let a = w / h;
    let near = |r: f64| (a - r).abs() < 0.02;
    let centered = (w - LAYOUT_4_3.aspect * h) / 2.0;
    if near(LAYOUT_4_3.aspect) {
        vec![(&LAYOUT_4_3, 0.0)]
    } else if near(LAYOUT_16_9.aspect) {
        // 16:9 natif, ou jeu 4:3 calé à gauche (fenêtré) ou centré (bandes noires)
        vec![
            (&LAYOUT_16_9, 0.0),
            (&LAYOUT_4_3, 0.0),
            (&LAYOUT_4_3, centered),
        ]
    } else if a > LAYOUT_4_3.aspect {
        vec![(&LAYOUT_4_3, 0.0), (&LAYOUT_4_3, centered)]
    } else {
        vec![]
    }
}

/// Grilles calées sur une mise en page connue (R1) : celle qui trouve le plus de panneaux (puis la
/// meilleure couverture). Vide si aucune ne colle.
pub fn layout_grids(frame: &Bgr) -> Vec<Grid> {
    let gray = frame.to_gray();
    let mut best: (usize, f64, Vec<Grid>) = (0, 0.0, Vec::new());
    for (l, ox) in layouts_for(frame.w, frame.h) {
        let found = layout_detect(frame, &gray, l, ox);
        let cov: f64 = found.iter().map(|f| f.1).sum();
        if found.len() > best.0 || (found.len() == best.0 && cov > best.1) {
            best = (found.len(), cov, found.into_iter().map(|f| f.0).collect());
        }
    }
    best.2
}

/// Grilles visibles (0, 1 ou 2), de gauche à droite : coffre puis sac. Mise en page connue d'abord
/// (R1), sinon recherche par les lignes (secours, si le test rapide voit une grille).
pub fn find_grids(frame: &Bgr) -> Vec<Grid> {
    let gs = layout_grids(frame);
    if !gs.is_empty() {
        return gs;
    }
    if quick_present(frame) {
        fallback_grids(frame)
    } else {
        Vec::new()
    }
}

// --- secours : portage de grid.find_grids ---------------------------------------------------------

/// Masque plein (ligne par ligne) d'un critère de `Lines`.
fn full_mask(w: usize, h: usize, f: impl Fn(usize, usize) -> bool) -> Vec<bool> {
    let mut m = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            m[y * w + x] = f(x, y);
        }
    }
    m
}

/// Centres des pics d'un profil (plateaux fusionnés, centre pondéré par le profil).
fn peaks(profile: &[f64], min_count: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut x = 0;
    while x < profile.len() {
        if profile[x] >= min_count {
            let s = x;
            while x < profile.len() && profile[x] >= min_count {
                x += 1;
            }
            let w = &profile[s..x];
            let ws: f64 = w.iter().sum();
            out.push((s..x).zip(w).map(|(i, &v)| i as f64 * v).sum::<f64>() / ws);
        }
        x += 1;
    }
    out
}

/// Force d'un pic : valeur du profil à sa position arrondie.
fn strength(profile: &[f64], p: f64) -> f64 {
    profile[p.round_ties_even() as usize]
}

/// Suites de pics alignés sur un pas régulier (`_sequences`) : (positions, pas), triées par position.
#[allow(clippy::too_many_arguments)]
fn sequences(
    peaks: &[f64],
    period: Option<f64>,
    tol: f64,
    max_skip: usize,
    min_cell: f64,
    max_cell: f64,
    strength: Option<&dyn Fn(f64) -> f64>,
) -> Vec<(Vec<f64>, f64)> {
    let mut cands: Vec<(Vec<f64>, f64)> = Vec::new();
    let Some(&last) = peaks.last() else {
        return Vec::new();
    };
    for i in 0..peaks.len() {
        for j in i + 1..peaks.len() {
            let p = peaks[j] - peaks[i];
            if p > max_cell {
                break;
            }
            if p < min_cell || period.is_some_and(|q| (p - q).abs() > tol) {
                continue;
            }
            let mut step = period.unwrap_or(p);
            let (mut seq, mut n, mut missing) = (vec![peaks[i]], 1usize, 0usize);
            while missing < max_skip {
                let target = peaks[i] + n as f64 * step;
                if target > last + tol {
                    break;
                }
                // argmin : premier plus proche
                let mut k = 0;
                for (q, &v) in peaks.iter().enumerate() {
                    if (v - target).abs() < (peaks[k] - target).abs() {
                        k = q;
                    }
                }
                if (peaks[k] - target).abs() <= tol {
                    seq.push(peaks[k]);
                    missing = 0;
                    if period.is_none() {
                        step = (seq[seq.len() - 1] - seq[0]) / n as f64;
                    }
                } else {
                    missing += 1;
                }
                n += 1;
            }
            if seq.len() >= 3 {
                let span = seq[seq.len() - 1] - seq[0];
                let st = span / (span / step).round_ties_even();
                cands.push((seq, st));
            }
        }
    }
    // tri stable décroissant (sort(reverse=True) de Python garde l'ordre des égaux)
    match strength {
        None => cands.sort_by_key(|a| std::cmp::Reverse(a.0.len())),
        Some(f) => {
            let tot = |c: &(Vec<f64>, f64)| c.0.iter().map(|&p| f(p)).sum::<f64>();
            cands.sort_by(|a, b| tot(b).total_cmp(&tot(a)));
        }
    }
    let mut chosen: Vec<(Vec<f64>, f64)> = Vec::new();
    for (seq, step) in cands {
        let (lo, hi) = (seq[0] - step / 2.0, seq[seq.len() - 1] + step / 2.0);
        if chosen
            .iter()
            .all(|c| hi < c.0[0] - c.1 / 2.0 || lo > c.0[c.0.len() - 1] + c.1 / 2.0)
        {
            chosen.push((seq, step));
        }
    }
    chosen.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
    chosen
}

/// Plages de vrais d'au moins `min_len` (`_runs`).
fn runs(mask: &[bool], min_len: usize) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut y = 0;
    while y < mask.len() {
        if mask[y] {
            let s = y;
            while y < mask.len() && mask[y] {
                y += 1;
            }
            if y - s >= min_len {
                out.push((s, y));
            }
        }
        y += 1;
    }
    out
}

/// `int()` de Python : troncature vers zéro.
fn trunc(v: f64) -> i64 {
    v.trunc() as i64
}

/// Médiane de numpy (moyenne des deux du milieu).
fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

/// Écart à la disposition du jeu d'une paire de grilles (`_pair_cost`) : 0 = parfaite.
fn pair_cost(a: &Grid, b: &Grid) -> f64 {
    let (a, b) = if a.x <= b.x { (a, b) } else { (b, a) };
    let cell = (a.cell + b.cell) / 2.0;
    let gap = b.x - (a.x + a.cols as f64 * a.cell);
    ((a.cell - b.cell).abs() * 5.0
        + (a.visible_bottom - b.visible_bottom).abs() as f64
        + (gap - PAIR_GAP * cell).abs())
        / cell
}

/// Test rapide avant la recherche complète (`quick_present`) : des lignes verticales fines au pas
/// d'une case dans la bande où se trouvent toujours les grilles, une rangée de pixels sur trois.
pub fn quick_present(frame: &Bgr) -> bool {
    let gray = frame.to_gray();
    let lines = Lines { frame, gray: &gray };
    let h = frame.h as f64;
    let (y0, y1) = (
        trunc(QUICK_BAND.0 * h) as usize,
        trunc(QUICK_BAND.1 * h) as usize,
    );
    let ys: Vec<usize> = (y0..y1.min(frame.h as usize)).step_by(QUICK_STEP).collect();
    let w = frame.w as usize;
    let profile: Vec<f64> = (0..w)
        .map(|x| ys.iter().filter(|&&y| lines.v(x, y)).count() as f64)
        .collect();
    let pk = peaks(&profile, 10f64.max(QUICK_COVER * ys.len() as f64));
    let st = |p: f64| strength(&profile, p);
    sequences(
        &pk,
        None,
        2.5,
        1,
        CELL_FRAC.0 * h,
        CELL_FRAC.1 * h,
        Some(&st),
    )
    .iter()
    .any(|(xs, _)| xs.len() >= MIN_INTERIOR_LINES - 1)
}

/// Recherche des grilles par leurs lignes (portage de `grid.find_grids`), sans mise en page : au-delà
/// de `MAX_HEIGHT` px de haut, sur une image réduite.
pub fn fallback_grids(frame: &Bgr) -> Vec<Grid> {
    if frame.h <= MAX_HEIGHT {
        return find_grids_lines(frame);
    }
    let s = MAX_HEIGHT as f64 / frame.h as f64;
    let (w, h) = (
        (frame.w as f64 * s).round() as u32,
        (frame.h as f64 * s).round() as u32,
    );
    let small = resize_area(frame, w, h);
    find_grids_lines(&small)
        .into_iter()
        .map(|g| Grid {
            x: g.x / s,
            y: g.y / s,
            cell: g.cell / s,
            visible_top: (frame.h as i32).min((g.visible_top as f64 / s).round_ties_even() as i32),
            visible_bottom: (frame.h as i32)
                .min((g.visible_bottom as f64 / s).round_ties_even() as i32),
            ..g
        })
        .collect()
}

fn find_grids_lines(frame: &Bgr) -> Vec<Grid> {
    let gray = frame.to_gray();
    let lines = Lines { frame, gray: &gray };
    let (w, h) = (frame.w as usize, frame.h as usize);
    let hf = h as f64;
    let g = |x: usize, y: usize| gray.data[y * w + x] as i16;
    let c = |x: usize, y: usize| lines.c(x, y);
    // bords pleine largeur (haut/bas de la zone visible), en couleur
    let hedge = |x: usize, y: usize| {
        let (a, b) = (c(x, y + 2), c(x, y));
        (0..3).map(|k| (a[k] - b[k]).abs()).max().unwrap() > EDGE_DIFF
    };
    let vthin = full_mask(w, h, |x, y| lines.v(x, y));
    let hthin = full_mask(w, h, |x, y| lines.h(x, y));
    let vt = |x: usize, y: usize| vthin[y * w + x];

    let xprofile: Vec<f64> = (0..w)
        .map(|x| (0..h).filter(|&y| vt(x, y)).count() as f64)
        .collect();
    let xpeaks = peaks(&xprofile, 60f64.max(hf * 0.12));
    let xs_strength = |p: f64| strength(&xprofile, p);
    let mut grids: Vec<Grid> = Vec::new();
    for (mut xs, cell) in sequences(
        &xpeaks,
        None,
        2.5,
        1,
        CELL_FRAC.0 * hf,
        CELL_FRAC.1 * hf,
        Some(&xs_strength),
    ) {
        let n = GRID_COLS as usize + 1;
        if xs.len() > n {
            let tot = |i: usize| xs[i..i + n].iter().map(|&x| xs_strength(x)).sum::<f64>();
            let mut k = 0;
            for i in 1..=xs.len() - n {
                if tot(i) > tot(k) {
                    k = i;
                }
            }
            xs = xs[k..k + n].to_vec();
        }
        let med = median(&xs.iter().map(|&x| xs_strength(x)).collect::<Vec<_>>());
        while xs.len() > 2 && xs_strength(xs[0]) < WEAK_LINE * med {
            xs.remove(0);
        }
        while xs.len() > 2 && xs_strength(xs[xs.len() - 1]) < WEAK_LINE * med {
            xs.pop();
        }
        if xs.len() < MIN_INTERIOR_LINES - 1 {
            continue;
        }
        let rnd = |v: f64| v.round_ties_even() as i64;
        // séparateur vu à un pixel près sur la rangée y
        let sep_at = |x: f64, y: usize| {
            let xi = rnd(x);
            ((xi - 1).max(0)..(xi + 2).min(w as i64)).any(|xx| vt(xx as usize, y))
        };
        // 1. étendue verticale : là où les séparateurs verticaux sont présents
        let need = 1f64.max(0.2 * xs.len() as f64);
        let mask: Vec<bool> = (0..h)
            .map(|y| xs.iter().filter(|&&x| sep_at(x, y)).count() as f64 >= need)
            .collect();
        let present = close_1d(&mask, (trunc(cell * 0.8) | 1) as usize);
        let rs = runs(&present, trunc(cell * 2.0) as usize);
        // 2. lignes de rangée, entre le premier et le dernier séparateur
        let (xa, xb) = (
            trunc(xs[0]) as usize + 2,
            trunc(xs[xs.len() - 1]) as usize - 2,
        );
        let row_profile: Vec<f64> = (0..h)
            .map(|y| (xa..xb).filter(|&x| hthin[y * w + x]).count() as f64)
            .collect();
        let ypeaks = peaks(&row_profile, (xb - xa) as f64 * 0.12);
        let mut best: Option<(Vec<f64>, usize, usize)> = None;
        for &(top, bottom) in &rs {
            let inside: Vec<f64> = ypeaks
                .iter()
                .copied()
                .filter(|&y| top as f64 - 2.0 <= y && y <= bottom as f64 + 2.0)
                .collect();
            for (ys, _) in sequences(&inside, Some(cell), 2.5, 3, MIN_CELL, MAX_CELL, None) {
                if best.as_ref().is_none_or(|b| ys.len() > b.0.len()) {
                    best = Some((ys, top, bottom));
                }
            }
        }
        let Some((mut ys, _top, _bottom)) = best else {
            continue;
        };
        if ys.len() < 3 {
            continue;
        }
        while ys.len() > 3 && ys[ys.len() - 1] - ys[ys.len() - 2] > 1.5 * cell {
            ys.pop();
        }
        while ys.len() > 3 && ys[1] - ys[0] > 1.5 * cell {
            ys.remove(0);
        }
        // 3. bords visibles, recalés sur les bords pleine largeur
        let edge_frac: Vec<f64> = (0..h - 2)
            .map(|y| (xa..xb).filter(|&x| hedge(x, y)).count() as f64 / (xb - xa) as f64)
            .collect();
        let flat = |y0: i64, y1: i64, blurred: bool| -> bool {
            let (y0, y1) = (y0.max(0) as usize, (y1.min(h as i64)).max(0) as usize);
            if y1 <= y0 || xb <= xa {
                return false;
            }
            let npx = ((y1 - y0) * (xb - xa)) as f64;
            let (mut sum, mut lo, mut hi) = (0f64, i16::MAX, i16::MIN);
            for y in y0..y1 {
                for x in xa..xb {
                    let v = g(x, y);
                    sum += v as f64;
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
            if sum / npx > PANEL_MAX_LUM {
                return false; // fond clair (ciel, sable) : hors du panneau, toujours sombre
            }
            let seps = xs
                .iter()
                .filter(|&&x| {
                    let k = (y0..y1).filter(|&y| sep_at(x, y)).count();
                    k as f64 / (y1 - y0) as f64 > 0.5
                })
                .count() as f64;
            if seps >= 2f64.max(xs.len() as f64 / 2.0) {
                return false; // séparateurs de cases au-dessus : bord intérieur de la grille
            }
            if hi - lo < FLAT_RANGE {
                return true;
            }
            let ns = ((y1 - y0) * (xb - xa - 2)) as f64;
            let sharp = (y0..y1)
                .map(|y| {
                    (xa..xb - 2)
                        .filter(|&x| (g(x + 2, y) - g(x, y)).abs() > SHARP_DIFF)
                        .count()
                })
                .sum::<usize>() as f64;
            if !blurred || sharp / ns >= SHARP_FRAC {
                return false;
            }
            // flou : fond du panneau gris, pas le bas coloré d'une rangée d'objets
            let sat: f64 = (y0..y1)
                .flat_map(|y| (xa..xb).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let p = c(x, y);
                    (p.iter().max().unwrap() - p.iter().min().unwrap()) as f64
                })
                .sum();
            sat / npx <= PANEL_MAX_SAT
        };
        let edge_rows = |lo: f64, hi: f64| -> Vec<i64> {
            let (lo, hi) = (trunc(lo).max(0), trunc(hi).min(edge_frac.len() as i64));
            (lo..hi.max(lo))
                .filter(|&y| edge_frac[y as usize] > EDGE_FRAC)
                .map(|y| y + 1)
                .collect()
        };
        let edges = |lo: f64, hi: f64, side: i32| -> Vec<i64> {
            let rows = edge_rows(lo, hi);
            if side < 0 {
                return rows
                    .into_iter()
                    .filter(|&e| flat(e - 8, e - 2, true))
                    .collect();
            }
            let sharp: Vec<i64> = rows
                .iter()
                .copied()
                .filter(|&e| flat(e + 2, e + 8, false))
                .collect();
            if !sharp.is_empty() {
                return sharp;
            }
            rows.into_iter()
                .filter(|&e| flat(e + 2, e + 8, true))
                .collect()
        };
        // pas de bord haut au-dessus de la première rangée : ligne de décor, on l'écarte
        let mut top_edges;
        loop {
            top_edges = edges(ys[0] - 12.0 * cell, ys[0] + 3.5, -1)
                .into_iter()
                .filter(|&e| e as f64 <= ys[0] + 3.0)
                .collect::<Vec<_>>();
            if !top_edges.is_empty() || ys.len() <= 3 {
                break;
            }
            ys.remove(0);
        }
        if top_edges.is_empty() {
            continue;
        }
        let bottoms = edges(ys[0], ys[ys.len() - 1] + 12.0 * cell, 1);
        let mut visible_top = *top_edges.iter().max().unwrap();
        while top_edges
            .iter()
            .any(|&e| visible_top - 8 <= e && e < visible_top)
        {
            visible_top = top_edges
                .iter()
                .copied()
                .filter(|&e| visible_top - 8 <= e && e < visible_top)
                .min()
                .unwrap();
        }
        let visible_top = visible_top.max(0);
        let visible_bottom = (h as i64).min(
            bottoms
                .iter()
                .copied()
                .filter(|&e| e as f64 >= visible_top as f64 + cell)
                .min()
                .unwrap_or_else(|| rnd(ys[ys.len() - 1] + cell)),
        );
        ys.retain(|&y| visible_top as f64 - 3.0 <= y && y <= visible_bottom as f64 + 3.0);
        if ys.is_empty() {
            continue;
        }
        // 4. colonnes : on étend vers l'extérieur tant que les lignes de rangée couvrent la colonne
        let (mut left, mut right) = (xs[0], xs[xs.len() - 1]);
        let column_coverage = |x0: f64| -> f64 {
            let (xa, xb) = (rnd(x0 + 4.0), rnd(x0 + cell - 4.0));
            if xa < 0 || xb > w as i64 || xb <= xa {
                return 0.0;
            }
            let hits = ys
                .iter()
                .filter(|&&y| {
                    let yi = rnd(y);
                    let (r0, r1) = ((yi - 2).max(0), (yi + 3).min(h as i64));
                    let any = (xa..xb)
                        .filter(|&x| (r0..r1).any(|r| hthin[r as usize * w + x as usize]))
                        .count();
                    any as f64 / (xb - xa) as f64 >= 0.5
                })
                .count();
            hits as f64 / ys.len() as f64
        };
        let closed_by_edge = |x: f64| -> bool {
            let xi = rnd(x);
            if xi - 4 < 0 || xi + 4 >= w as i64 {
                return false;
            }
            let (s0, s1) = (visible_top + 2, visible_bottom - 2);
            if s1 <= s0 {
                return false;
            }
            [-1i64, 0, 1].iter().any(|&d| {
                let (xp, xm) = ((xi + d + 2) as usize, (xi + d - 2) as usize);
                let k = (s0..s1)
                    .filter(|&y| {
                        let (a, b) = (c(xp, y as usize), c(xm, y as usize));
                        (0..3).map(|q| (a[q] - b[q]).abs()).max().unwrap() > EDGE_DIFF
                    })
                    .count();
                k as f64 / (s1 - s0) as f64 >= EDGE_FRAC
            })
        };
        while ((right - left) / cell).round_ties_even() < GRID_COLS as f64 {
            let (cov_l, cov_r) = (column_coverage(left - cell), column_coverage(right));
            let ok_l = cov_l >= COVERAGE || closed_by_edge(left - cell);
            let ok_r = cov_r >= COVERAGE || closed_by_edge(right + cell);
            if ok_l && (!ok_r || cov_l > cov_r) {
                left -= cell;
            } else if ok_r {
                right += cell;
            } else {
                break;
            }
        }
        let (x0, cols) = (left, ((right - left) / cell).round_ties_even() as u32);
        // calage vertical : médiane des écarts au réseau
        let devs: Vec<f64> = ys
            .iter()
            .map(|&v| (v - ys[0]) - ((v - ys[0]) / cell).round_ties_even() * cell)
            .collect();
        let y_ref = ys[0] + median(&devs);
        let y = y_ref - ((y_ref - visible_top as f64 - 1.0) / cell).ceil() * cell;
        let rows = ((visible_bottom as f64 - y - 2.0) / cell).ceil();
        if (cols as usize) < MIN_INTERIOR_LINES + 1 {
            continue;
        }
        grids.push(Grid {
            kind: Kind::Container,
            x: x0,
            y,
            cell,
            cols,
            rows: rows.max(0.0) as u32,
            visible_top: visible_top as i32,
            visible_bottom: visible_bottom as i32,
        });
    }
    grids.sort_by(|a, b| a.x.total_cmp(&b.x));
    if grids.len() > 2 {
        // le décor peut imiter une grille : on garde la paire disposée comme coffre + sac
        let mut best = (f64::INFINITY, 0, 1);
        for i in 0..grids.len() {
            for j in i + 1..grids.len() {
                let c = pair_cost(&grids[i], &grids[j]);
                if c < best.0 {
                    best = (c, i, j);
                }
            }
        }
        grids = vec![grids[best.1], grids[best.2]];
    }
    if grids.len() == 2 {
        grids[1].kind = Kind::Bag;
    } else if grids.len() == 1
        && grids[0].x + grids[0].cols as f64 * grids[0].cell / 2.0 > w as f64 / 2.0
    {
        grids[0].kind = Kind::Bag;
    }
    grids
}

/// Fermeture morphologique 1D (`MORPH_CLOSE`, noyau vertical de `k` points centré, bords ignorés).
fn close_1d(mask: &[bool], k: usize) -> Vec<bool> {
    let r = k / 2;
    let n = mask.len();
    let win = |i: usize| (i.saturating_sub(r), (i + r + 1).min(n));
    let dil: Vec<bool> = (0..n)
        .map(|i| {
            let (a, b) = win(i);
            mask[a..b].iter().any(|&v| v)
        })
        .collect();
    (0..n)
        .map(|i| {
            let (a, b) = win(i);
            dil[a..b].iter().all(|&v| v)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peaks_weighted_centres() {
        let p = [0.0, 5.0, 5.0, 0.0, 0.0, 9.0, 0.0];
        assert_eq!(peaks(&p, 1.0), vec![1.5, 5.0]);
    }

    #[test]
    fn sequences_regular_step() {
        let pk = [10.0, 72.0, 134.0, 196.0, 300.0];
        let s = sequences(&pk, None, 2.5, 1, 30.0, 200.0, None);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].0, vec![10.0, 72.0, 134.0, 196.0]);
        assert!((s[0].1 - 62.0).abs() < 1e-9);
    }

    #[test]
    fn closing_fills_small_gaps() {
        let m = [true, true, false, true, true, false, false, false, true];
        assert_eq!(
            close_1d(&m, 3),
            vec![true, true, true, true, true, false, false, false, true]
        );
    }

    #[test]
    fn layouts_by_aspect() {
        assert_eq!(layouts_for(1440, 1080).len(), 1);
        assert_eq!(layouts_for(1920, 1080).len(), 3);
        assert_eq!(layouts_for(1920, 1080)[2].1, 240.0);
        assert!(layouts_for(1000, 1080).is_empty());
    }
}
