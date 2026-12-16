//! Ce que l'overlay affiche : cadres sur les objets de collection, panneau des sets trouvés, objets à
//! jeter du mode inverse. Portage de `annotate.py` (sans dépendance graphique), à partir de
//! l'[`Observation`] de `rr-vision`.

use std::collections::BTreeMap;

use rr_vision::matcher::is_sure_other;
use rr_vision::{Catalog, Observation};

/// Couleur d'un cadre, selon la valeur de la caisse du set (`annotate.Color`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tint {
    Gold,
    Blue,
    Green,
}

/// Couleur d'une caisse (`color_for`) : 500 000 or, 150 000 bleu, 50 000 vert ; une autre valeur
/// prend la couleur du palier atteint.
pub fn tint_for(value: u32) -> Tint {
    match value {
        500000 => Tint::Gold,
        150000 => Tint::Blue,
        50000 => Tint::Green,
        v if v >= 500000 => Tint::Gold,
        v if v >= 150000 => Tint::Blue,
        _ => Tint::Green,
    }
}

/// Cadre sur un objet de collection, en pixels de l'écran.
#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    /// `[x, y, w, h]` de l'objet entier (peut déborder de sa fenêtre pour un objet coupé).
    pub rect: [i32; 4],
    /// Couleur de la caisse la plus chère parmi ses sets.
    pub tint: Tint,
    pub set_ids: Vec<u32>,
    pub item_id: String,
}

/// Un set du panneau : ses objets et ceux vus à l'écran.
#[derive(Debug, Clone, PartialEq)]
pub struct PanelEntry {
    pub set_id: u32,
    pub crate_value: u32,
    /// Objets du set, dans l'ordre de `collections.json`.
    pub item_ids: Vec<String>,
    /// Objets vus, sans doublon, dans l'ordre des cadres.
    pub found_ids: Vec<String>,
}

/// Résultat affichable d'une analyse (`ScanResult` sans l'état du pipeline), en pixels de l'écran.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    /// Cadres, triés par (grille qui contient leur centre, y, x).
    pub annotations: Vec<Annotation>,
    /// Sets trouvés, du plus cher au moins cher (puis par numéro).
    pub panel: Vec<PanelEntry>,
    /// Mode inverse : objets entiers reconnus à coup sûr qui ne servent à aucun set.
    pub discard: Vec<[i32; 4]>,
    /// Bord gauche de la grille la plus à gauche (`f32::INFINITY` sans grille).
    pub grid_left: f32,
    /// Bord droit de la grille la plus à droite (0 sans grille).
    pub grids_right: f32,
}

impl Shown {
    /// Rien à afficher (`pipeline.EMPTY`).
    pub fn empty() -> Shown {
        Shown {
            annotations: Vec::new(),
            panel: Vec::new(),
            discard: Vec::new(),
            grid_left: f32::INFINITY,
            grids_right: 0.0,
        }
    }
}

impl Default for Shown {
    fn default() -> Self {
        Shown::empty()
    }
}

/// Valeur de caisse en `u32` (les caisses valent au plus 500 000 $).
fn value32(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Ce que montre l'overlay pour une observation faite sur l'image de travail (`scale` = hauteur de
/// travail / hauteur de l'écran) : rects et bords divisés par `scale`, arrondis au pair comme
/// `round` du Python. Portage de `build_annotations` et de `Scanner._scan.result`.
pub fn build_shown(obs: &Observation, cat: &Catalog, scale: f32) -> Shown {
    if obs.grids.is_empty() && obs.frames.is_empty() && obs.boxes.is_empty() {
        return Shown::empty();
    }
    let k = scale as f64;
    let px = |v: i32| (v as f64 / k).round_ties_even() as i32;
    let back = |r: [i32; 4]| [px(r[0]), px(r[1]), px(r[2]), px(r[3])];
    // grille qui contient le centre du cadre (sinon : après toutes les grilles)
    let grid_of = |r: &[i32; 4]| {
        let cx = r[0] as f64 + r[2] as f64 / 2.0;
        obs.grids
            .iter()
            .position(|g| cx >= g.x && cx < g.x + g.cols as f64 * g.cell)
            .unwrap_or(obs.grids.len())
    };
    let mut frames: Vec<_> = obs.frames.iter().collect();
    frames.sort_by_key(|f| (grid_of(&f.rect), f.rect[1], f.rect[0]));
    let mut annotations = Vec::with_capacity(frames.len());
    let mut panel: BTreeMap<u32, PanelEntry> = BTreeMap::new();
    for f in frames {
        let sets: Vec<_> = f
            .set_ids
            .iter()
            .filter_map(|&id| cat.collection(id))
            .collect();
        if sets.is_empty() {
            continue;
        }
        let best = sets.iter().map(|c| c.crate_value).max().unwrap_or(0);
        annotations.push(Annotation {
            rect: back(f.rect),
            tint: tint_for(value32(best)),
            set_ids: sets.iter().map(|c| c.id).collect(),
            item_id: f.item_id.clone(),
        });
        for c in sets {
            let e = panel.entry(c.id).or_insert_with(|| PanelEntry {
                set_id: c.id,
                crate_value: value32(c.crate_value),
                item_ids: c.items.clone(),
                found_ids: Vec::new(),
            });
            if !e.found_ids.contains(&f.item_id) {
                e.found_ids.push(f.item_id.clone());
            }
        }
    }
    let mut panel: Vec<PanelEntry> = panel.into_values().collect();
    panel.sort_by_key(|e| (std::cmp::Reverse(e.crate_value), e.set_id));
    let discard = obs
        .boxes
        .iter()
        .filter(|(b, m)| !b.clipped && is_sure_other(m, cat))
        .map(|(b, _)| back(b.rect))
        .collect();
    let (left, right) = obs.grids.iter().fold((f64::INFINITY, 0f64), |(l, r), g| {
        (l.min(g.x), r.max(g.x + g.cols as f64 * g.cell))
    });
    Shown {
        annotations,
        panel,
        discard,
        grid_left: (left / k) as f32,
        grids_right: (right / k) as f32,
    }
}

/// Abscisse du panneau des sets (`annotate.panel_x`) : à gauche du coffre s'il y a la place (10 px
/// au moins), sinon contre le bord droit de l'écran.
pub fn panel_x(grid_left: f32, total_w: i32, screen_w: i32, _grids_right: f32) -> i32 {
    let left = (grid_left as i32)
        .saturating_sub(total_w)
        .saturating_sub(20);
    if left >= 10 {
        left
    } else {
        screen_w - total_w - 20
    }
}

/// Montant avec une espace entre les milliers (`overlay.fmt_money`) : `500 000 $`.
pub fn fmt_money(v: u32) -> String {
    let digits = v.to_string();
    let mut out = String::with_capacity(digits.len() + 6);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(ch);
    }
    out.push_str(" $");
    out
}
