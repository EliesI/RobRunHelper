//! Analyse complète d'une capture : grilles (R1), pavage guidé par la reconnaissance (R2), objets
//! coupés (R3), cadres à afficher.

use std::collections::{BTreeSet, HashSet};

use crate::catalog::Catalog;
use crate::grid::find_grids;
use crate::image::{resize_area, Bgr};
use crate::matcher::{is_collection_hit, Job, Match, Matcher};
use crate::segment::{hypotheses, segment_items, tile, tile_exact, Grid, Hyp, TileParams, TILE};
use crate::types::ItemBox;

/// Hauteur d'analyse : les réglages (marges, joints, seuils) sont calibrés en 1080p.
pub const WORK_HEIGHT: u32 = 1080;
/// Objet coupé encadré seulement si sa part masquée ne dépasse pas ce seuil (au-delà, la partie
/// visible ne suffit pas à le reconnaître sûrement).
pub const FRAME_MAX_HIDDEN: f64 = 0.6;

/// Cadre à afficher sur un objet de collection : rect de l'objet entier (peut sortir de la fenêtre
/// de la grille pour un objet coupé), en pixels de l'image analysée.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub rect: [i32; 4],
    pub item_id: String,
    /// Collections (sets) qui contiennent l'objet.
    pub set_ids: Vec<u32>,
}

/// Ce que l'analyse voit dans une capture, en pixels de la capture.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Observation {
    /// Grilles visibles, coffre puis sac.
    pub grids: Vec<Grid>,
    /// Objets découpés et leur reconnaissance, par grille puis (rangée, colonne). `ItemBox.rect`
    /// couvre l'objet entier ; `clipped` : objet coupé par le haut ou le bas de la fenêtre.
    pub boxes: Vec<(ItemBox, Match)>,
    /// Cadres des objets de collection.
    pub frames: Vec<Frame>,
}

/// Réglages de l'analyse (les valeurs par défaut sont celles mesurées sur le banc).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    /// Pavage guidé par la reconnaissance (R2) ; sinon découpage par les joints (Python).
    pub r2: bool,
    /// Objets coupés reconnus sur leur partie visible (R3) ; sinon jamais encadrés (Python).
    pub r3: bool,
    /// Mode réparation de R2 : les objets du découpage par les joints reconnus nettement sont
    /// gardés, le pavage ne porte que sur les cases des objets douteux (sinon : pavage exhaustif).
    pub repair: bool,
    /// Pavage exact (somme des scores par case maximale) ; sinon glouton par score décroissant.
    pub exact: bool,
    pub tile: TileParams,
}

pub const PARAMS: Params = Params {
    r2: true,
    r3: true,
    repair: true,
    exact: true,
    tile: TILE,
};

/// Mode réparation : objet du découpage gardé d'office si reconnu à ce score (`CONFIDENT` du
/// matcher)…
pub const REPAIR_SCORE: f64 = 0.85;
/// …avec cette avance sur le second (`MIN_MARGIN`). Mesuré sur le banc : toutes les boîtes que le
/// pavage exhaustif remplace sont sous l'un des deux seuils.
pub const REPAIR_MARGIN: f64 = 0.04;

/// Analyse une capture d'écran avec les réglages par défaut.
pub fn analyze(frame: &Bgr, catalog: &Catalog, matcher: &mut Matcher) -> Observation {
    analyze_with(frame, catalog, matcher, &PARAMS)
}

/// Analyse une capture : l'image est ramenée à `WORK_HEIGHT` px de haut, et les résultats remis à
/// l'échelle de la capture.
pub fn analyze_with(
    frame: &Bgr,
    catalog: &Catalog,
    matcher: &mut Matcher,
    p: &Params,
) -> Observation {
    analyze_scaled(frame, None, catalog, matcher, p)
}

/// Analyse une capture sur des grilles déjà connues (en pixels de la capture), sans les rechercher :
/// `analyze` = `find_grids` + `analyze_grids`. Réglages par défaut.
pub fn analyze_grids(
    frame: &Bgr,
    grids: &[Grid],
    catalog: &Catalog,
    matcher: &mut Matcher,
) -> Observation {
    analyze_scaled(frame, Some(grids), catalog, matcher, &PARAMS)
}

/// Grille mise à l'échelle `k` (bords visibles arrondis au pixel).
fn scale_grid(g: &Grid, k: f64) -> Grid {
    let r = |v: i32| (v as f64 * k).round() as i32;
    Grid {
        x: g.x * k,
        y: g.y * k,
        cell: g.cell * k,
        visible_top: r(g.visible_top),
        visible_bottom: r(g.visible_bottom),
        ..*g
    }
}

/// Analyse à la hauteur de travail ; grilles cherchées si `grids` vaut `None`.
fn analyze_scaled(
    frame: &Bgr,
    grids: Option<&[Grid]>,
    catalog: &Catalog,
    matcher: &mut Matcher,
    p: &Params,
) -> Observation {
    let scale = WORK_HEIGHT as f64 / frame.h as f64;
    if (scale - 1.0).abs() <= 0.01 {
        let grids = grids.map_or_else(|| find_grids(frame), <[Grid]>::to_vec);
        return analyze_work(frame, grids, catalog, matcher, p);
    }
    let w = (frame.w as f64 * scale).round() as u32;
    let work = resize_area(frame, w, WORK_HEIGHT);
    let grids = match grids {
        Some(gs) => gs.iter().map(|g| scale_grid(g, scale)).collect(),
        None => find_grids(&work),
    };
    let o = analyze_work(&work, grids, catalog, matcher, p);
    let k = 1.0 / scale;
    let r = |v: i32| (v as f64 * k).round() as i32;
    let rect = |a: [i32; 4]| [r(a[0]), r(a[1]), r(a[2]), r(a[3])];
    Observation {
        grids: o.grids.iter().map(|g| scale_grid(g, k)).collect(),
        boxes: o
            .boxes
            .into_iter()
            .map(|(b, m)| {
                (
                    ItemBox {
                        rect: rect(b.rect),
                        ..b
                    },
                    m,
                )
            })
            .collect(),
        frames: o
            .frames
            .into_iter()
            .map(|f| Frame {
                rect: rect(f.rect),
                ..f
            })
            .collect(),
    }
}

/// Emprises (largeur, hauteur) des objets du catalogue.
fn footprints(catalog: &Catalog) -> Vec<(u8, u8)> {
    let set: BTreeSet<(u8, u8)> = catalog
        .items()
        .iter()
        .flat_map(|it| it.footprints.iter().copied())
        .collect();
    set.into_iter().collect()
}

/// Boîtes du découpage par les joints, en hypothèses (sans a priori).
fn seg_hyps(frame: &Bgr, g: &Grid) -> Vec<Hyp> {
    segment_items(frame, g)
        .into_iter()
        .map(|b| {
            let [_, y, _, h] = b.rect;
            let cells: Vec<(i32, i32)> = (0..b.h as i32)
                .flat_map(|j| (0..b.w as i32).map(move |i| (b.col as i32 + i, b.row as i32 + j)))
                .collect();
            Hyp {
                b,
                vis: (y.max(g.visible_top), (y + h).min(g.visible_bottom)),
                occupied: cells.clone(),
                cells,
                prior: 0.0,
            }
        })
        .collect()
}

/// Objet du découpage par les joints reconnu assez nettement pour ne pas être remis en cause.
fn sure(h: &Hyp, m: &Match) -> bool {
    !h.b.clipped
        && m.score as f64 >= REPAIR_SCORE
        && m.score as f64 - m.second_score as f64 >= REPAIR_MARGIN
}

/// Reconnaît des hypothèses (objets coupés seulement avec R3).
fn recognize(frame: &Bgr, matcher: &mut Matcher, hyps: &[&Hyp], r3: bool) -> Vec<Match> {
    let todo: Vec<Job> = hyps
        .iter()
        .filter(|h| r3 || !h.b.clipped)
        .map(|h| Job { b: h.b, vis: h.vis })
        .collect();
    let mut got = matcher.match_many(frame, &todo).into_iter();
    hyps.iter()
        .map(|h| {
            if r3 || !h.b.clipped {
                got.next().unwrap()
            } else {
                Match::default()
            }
        })
        .collect()
}

fn analyze_work(
    frame: &Bgr,
    grids: Vec<Grid>,
    catalog: &Catalog,
    matcher: &mut Matcher,
    p: &Params,
) -> Observation {
    let fps = footprints(catalog);
    // par grille : objets retenus d'office (sûrs), puis hypothèses à paver
    let mut fixed: Vec<Vec<(Hyp, Match)>> = vec![Vec::new(); grids.len()];
    let mut pending: Vec<Vec<Hyp>> = Vec::with_capacity(grids.len());
    if !p.r2 || p.repair {
        let seg: Vec<Vec<Hyp>> = grids.iter().map(|g| seg_hyps(frame, g)).collect();
        let flat: Vec<&Hyp> = seg.iter().flatten().collect();
        let mut ms = recognize(frame, matcher, &flat, p.r3).into_iter();
        for (gi, (g, hs)) in grids.iter().zip(seg).enumerate() {
            let hm: Vec<(Hyp, Match)> = hs.into_iter().map(|h| (h, ms.next().unwrap())).collect();
            if !p.r2 {
                fixed[gi] = hm;
                pending.push(Vec::new());
                continue;
            }
            // mode réparation : pavage seulement sur les cases des objets douteux
            let (ok, doubt): (Vec<_>, Vec<_>) = hm.into_iter().partition(|(h, m)| sure(h, m));
            let doubtful: HashSet<(i32, i32)> = doubt
                .iter()
                .flat_map(|(h, _)| h.cells.iter().copied())
                .collect();
            let taken: HashSet<(i32, i32)> = ok
                .iter()
                .flat_map(|(h, _)| h.cells.iter().copied())
                .collect();
            let region: Vec<Hyp> = if doubtful.is_empty() {
                Vec::new()
            } else {
                hypotheses(frame, g, &fps, &p.tile)
                    .into_iter()
                    .filter(|h| {
                        h.occupied.iter().all(|c| doubtful.contains(c))
                            && h.cells.iter().all(|c| !taken.contains(c))
                    })
                    .collect()
            };
            fixed[gi] = ok;
            pending.push(region);
        }
    } else {
        pending = grids
            .iter()
            .map(|g| hypotheses(frame, g, &fps, &p.tile))
            .collect();
    }
    let flat: Vec<&Hyp> = pending.iter().flatten().collect();
    let mut ms = recognize(frame, matcher, &flat, p.r3).into_iter();
    let mut boxes = Vec::new();
    let mut frames = Vec::new();
    for ((fx, hyps), g) in fixed.into_iter().zip(pending).zip(&grids) {
        let grid_cols = g.cols as i32;
        let hm: Vec<Match> = hyps.iter().map(|_| ms.next().unwrap()).collect();
        let taken: Vec<(i32, i32)> = fx
            .iter()
            .flat_map(|(h, _)| h.cells.iter().copied())
            .collect();
        let scores: Vec<f64> = hm.iter().map(|m| m.score as f64).collect();
        let chosen = if p.exact {
            tile_exact(&hyps, &scores, &taken, grid_cols)
                .unwrap_or_else(|| tile(&hyps, &scores, &taken))
        } else {
            tile(&hyps, &scores, &taken)
        };
        let mut picked: Vec<(Job, Match)> = fx
            .into_iter()
            .map(|(h, m)| (Job { b: h.b, vis: h.vis }, m))
            .chain(chosen.iter().map(|&i| {
                (
                    Job {
                        b: hyps[i].b,
                        vis: hyps[i].vis,
                    },
                    hm[i].clone(),
                )
            }))
            .collect();
        picked.sort_by_key(|(j, _)| (j.b.rect[1], j.b.rect[0]));
        for (j, m) in picked {
            if is_collection_hit(&m, catalog) && (!j.b.clipped || j.hidden() <= FRAME_MAX_HIDDEN) {
                let id = m.item_id.clone().unwrap_or_default();
                frames.push(Frame {
                    rect: j.b.rect,
                    set_ids: catalog.collections_of(&id).to_vec(),
                    item_id: id,
                });
            }
            boxes.push((j.b, m));
        }
    }
    Observation {
        grids,
        boxes,
        frames,
    }
}
