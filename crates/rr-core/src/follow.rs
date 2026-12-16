//! Suivi fluide du défilement (portage de `follow.py` et des aides de `pipeline.py`) : à chaque
//! capture (quelques ms), le glissement du contenu de chaque fenêtre affichée est mesuré et les
//! cadres sont décalés d'autant, sans attendre la reconnaissance.
//!
//! Le [`Follower`] est possédé par le seul fil de capture (aucun verrou). Il reçoit les modèles
//! publiés par le fil d'analyse ([`Follower::set_model`]) et donne, pour chaque image, l'instantané de
//! défilement relatif au modèle courant ([`Follower::snapshot`]) et les cadres décalés
//! ([`Follower::compose`]).

use std::sync::Arc;

use rr_vision::analyze::FRAME_MAX_HIDDEN;
use rr_vision::segment::Grid;
use rr_vision::{track_band, Gray};

use crate::annotate::{Annotation, Shown};
use crate::consts::{CARRY_MAX_DIFF, KEY_SPAN, MIN_KEEP, TRACK_RADIUS_CELLS};
use crate::model::{DisplayModel, Pane, ScrollSnap};

/// Cadre repris de l'analyse précédente (objet très coupé, R3) seulement s'il en reste moins que
/// cette part visible : au-delà, `rr-vision` l'encadre lui-même (`1 − FRAME_MAX_HIDDEN`).
const CARRY_MAX_VISIBLE: f32 = (1.0 - FRAME_MAX_HIDDEN) as f32;
/// Recouvrement (IoU) au-delà duquel un cadre repris ferait doublon avec un cadre de l'analyse.
const CARRY_MAX_IOU: f32 = 0.3;

/// Fenêtre visible d'une grille de travail en px de l'écran (`window_of`, `scale` = travail / écran).
pub fn pane_of(g: &Grid, scale: f32) -> Pane {
    let k = scale as f64;
    let r = |v: f64| (v / k).round_ties_even() as i32;
    Pane {
        l: r(g.x + 3.0),
        t: r(g.visible_top.max(0) as f64),
        r: r(g.x + g.cols as f64 * g.cell - 3.0),
        b: r(g.visible_bottom as f64),
        cell: (g.cell / k) as f32,
    }
}

/// Grille décalée de `dy` px (défilement) ; la rangée 0 redevient la première visible (`_shift_grid`).
pub fn shift_grid(g: &Grid, dy: f32) -> Grid {
    let mut y = g.y + dy as f64;
    y += ((g.visible_top as f64 - y) / g.cell).floor() * g.cell;
    let rows = ((g.visible_bottom as f64 - y) / g.cell - 0.05)
        .ceil()
        .max(1.0) as u32;
    Grid { y, rows, ..*g }
}

/// Même fenêtre de grille (position, taille de case, haut et bas visibles) : seul le défilement
/// change (`_same_window`).
pub fn same_window(a: &Grid, b: &Grid) -> bool {
    a.kind == b.kind
        && (a.x - b.x).abs() <= 4.0
        && (a.cell - b.cell).abs() <= 1.5
        && (a.visible_top - b.visible_top).abs() <= 4
        && (a.visible_bottom - b.visible_bottom).abs() <= 6
}

/// Grilles du coffre ouvert recalées sur une nouvelle détection (`_realign`) : on reprend la grille
/// trouvée qui garde la même fenêtre ; une fenêtre différente (image mal lue) est ignorée ; plus de
/// grilles trouvées (sac raté à l'ouverture) : la détection remplace tout.
pub fn realign(cur: &[Grid], found: &[Grid]) -> Vec<Grid> {
    if found.len() > cur.len() {
        return found.to_vec();
    }
    cur.iter()
        .map(|g| *found.iter().find(|f| same_window(g, f)).unwrap_or(g))
        .collect()
}

/// Une colonne sur deux : la mesure verticale garde sa précision, calcul divisé par 2 (`_thin`).
pub fn thin(g: &Gray) -> Gray {
    let w = g.w.div_ceil(2);
    let mut data = Vec::with_capacity((w * g.h) as usize);
    for y in 0..g.h {
        data.extend(g.row(y).iter().step_by(2));
    }
    Gray::new(w, g.h, data)
}

/// Découpe `[x0, x1) × [y0, y1)` si elle est non vide et tient dans l'image.
fn crop_in(g: &Gray, x0: i32, y0: i32, x1: i32, y1: i32) -> Option<Gray> {
    (x0 >= 0 && y0 >= 0 && x1 <= g.w as i32 && y1 <= g.h as i32 && x1 > x0 && y1 > y0)
        .then(|| g.crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32))
}

/// Glissement vertical du contenu de la grille `g` entre deux images entières en gris (px de
/// l'image, négatif : le contenu monte), mesuré d'un coup (limité à ~3 cases), ou `None`.
pub fn track_scroll(a: &Gray, b: &Gray, g: &Grid) -> Option<f32> {
    if (a.w, a.h) != (b.w, b.h) {
        return None;
    }
    let x0 = g.x.trunc() as i32 + 3;
    let x1 = (g.x + g.cols as f64 * g.cell).trunc() as i32 - 3;
    let (y0, y1) = (g.visible_top.max(0), g.visible_bottom.min(a.h as i32));
    let ra = crop_in(a, x0, y0, x1, y1)?;
    let rb = crop_in(b, x0, y0, x1, y1)?;
    track_band(&ra, &rb, g.cell as f32, 0.0, None)
}

/// Position de défilement d'une fenêtre, mesurée contre une image de référence (et non d'image en
/// image : pas d'erreurs qui s'additionnent). Portage de `_Track`.
#[derive(Debug, Clone)]
struct Track {
    key: Gray,
    key_pos: f32,
    pos: f32,
    /// Position de l'image analysée du modèle courant : décalage des cadres = `pos − anchor`.
    anchor: f32,
    /// Suivi perdu jusqu'au modèle suivant.
    lost: bool,
}

impl Track {
    fn new(key: Gray, lost: bool) -> Track {
        Track {
            key,
            key_pos: 0.0,
            pos: 0.0,
            anchor: 0.0,
            lost,
        }
    }

    /// Nouvelle image (découpée à la fenêtre, amincie) ; vrai si la piste vient d'être perdue.
    fn feed(&mut self, crop: Gray, cell: f32) -> bool {
        // d'une image à l'autre le contenu bouge peu : recherche autour de la dernière position
        let expect = self.pos - self.key_pos;
        match track_band(
            &self.key,
            &crop,
            cell,
            expect,
            Some(TRACK_RADIUS_CELLS * cell),
        ) {
            None => {
                // perdu (fermeture, fondu, infobulle sur toute la fenêtre) : on repart d'ici
                self.key = crop;
                self.key_pos = self.pos;
                let fresh = !self.lost;
                self.lost = true;
                fresh
            }
            Some(dy) => {
                self.pos = self.key_pos + dy;
                if dy.abs() >= KEY_SPAN * cell {
                    self.key = crop;
                    self.key_pos = self.pos;
                }
                false
            }
        }
    }

    /// Défilement depuis l'image analysée, si connu.
    fn offset(&self) -> Option<f32> {
        (!self.lost).then_some(self.pos - self.anchor)
    }
}

/// Suivi du défilement des fenêtres du modèle affiché, possédé par le seul fil de capture.
#[derive(Debug, Clone)]
pub struct Follower {
    gen: u64,
    shown: Arc<Shown>,
    panes: Vec<Pane>,
    /// Une piste par fenêtre (absente si l'image analysée ne la contient pas).
    tracks: Vec<Option<Track>>,
    /// Génération et décalages du dernier affichage composé.
    composed: Option<(u64, Vec<Option<i32>>)>,
}

impl Default for Follower {
    fn default() -> Self {
        Follower::new()
    }
}

impl Follower {
    /// Aucun modèle reçu (génération 0, rien à afficher).
    pub fn new() -> Follower {
        Follower {
            gen: 0,
            shown: Arc::new(Shown::empty()),
            panes: Vec::new(),
            tracks: Vec::new(),
            composed: None,
        }
    }

    /// Génération du modèle courant.
    pub fn gen(&self) -> u64 {
        self.gen
    }

    /// Nouveau modèle publié. Pour chaque fenêtre : si l'instantané `m.at` est relatif au modèle
    /// courant, que la piste existe, n'est pas perdue et que `m.at` en donne le défilement `d`, la
    /// piste continue (ancre + `d`) ; sinon elle repart de l'image analysée (`m.base`), ancre 0. Les
    /// fenêtres absentes du modèle sont oubliées. Un modèle plus ancien que le courant est ignoré.
    pub fn set_model(&mut self, m: &DisplayModel) {
        if m.gen < self.gen {
            return;
        }
        let continues = m.at.model_gen == self.gen;
        let mut old: Vec<(Pane, Option<Track>)> =
            self.panes.drain(..).zip(self.tracks.drain(..)).collect();
        let mut tracks = Vec::with_capacity(m.panes.len());
        for p in &m.panes {
            let kept = continues
                .then(|| old.iter_mut().find(|(q, _)| q == p))
                .flatten()
                .and_then(|(_, t)| t.take());
            let t = match (kept, m.at.move_of(p)) {
                (Some(mut t), Some(d)) if !t.lost => {
                    t.anchor += d;
                    Some(t)
                }
                _ => m
                    .base
                    .as_deref()
                    .and_then(|g| crop_in(g, p.l, p.t, p.r, p.b))
                    .map(|c| Track::new(thin(&c), false)),
            };
            tracks.push(t);
        }
        self.gen = m.gen;
        self.shown = m.shown.clone();
        self.panes = m.panes.clone();
        self.tracks = tracks;
        self.composed = None;
    }

    /// Rectangle (gauche, haut, droite, bas) englobant les fenêtres suivies, ou `None` : zone à
    /// capturer entre deux images entières.
    pub fn region(&self) -> Option<[i32; 4]> {
        let first = self.panes.first()?;
        Some(
            self.panes
                .iter()
                .fold([first.l, first.t, first.r, first.b], |[l, t, r, b], p| {
                    [l.min(p.l), t.min(p.t), r.max(p.r), b.max(p.b)]
                }),
        )
    }

    /// Nouvelle image en gris dont le coin haut gauche est `origin` à l'écran (écran entier ou
    /// seule [`region`](Self::region)) : positions mises à jour. Vrai si une piste vient d'être
    /// perdue (ses cadres restent en place jusqu'au modèle suivant).
    pub fn observe(&mut self, gray: &Gray, origin: (i32, i32)) -> bool {
        let (ox, oy) = origin;
        let mut lost = false;
        for (p, t) in self.panes.iter().zip(&mut self.tracks) {
            let Some(c) = crop_in(gray, p.l - ox, p.t - oy, p.r - ox, p.b - oy) else {
                continue;
            };
            let c = thin(&c);
            match t {
                // fenêtre hors de l'image analysée : position inconnue jusqu'au modèle suivant
                None => *t = Some(Track::new(c, true)),
                Some(t) => lost |= t.feed(c, p.cell),
            }
        }
        lost
    }

    /// Défilement de chaque fenêtre depuis l'image analysée du modèle courant.
    pub fn snapshot(&self) -> ScrollSnap {
        ScrollSnap {
            model_gen: self.gen,
            moves: self
                .panes
                .iter()
                .zip(&self.tracks)
                .map(|(p, t)| (*p, t.as_ref().and_then(Track::offset)))
                .collect(),
        }
    }

    /// Cadres du modèle décalés du défilement et coupés à leur fenêtre, avec la génération du
    /// modèle ; `None` si ni la génération ni les décalages n'ont changé depuis le dernier appel.
    pub fn compose(&mut self) -> Option<(u64, Arc<Shown>)> {
        let offsets: Vec<(Pane, Option<i32>)> = self
            .panes
            .iter()
            .zip(&self.tracks)
            .map(|(p, t)| {
                let d = t.as_ref().and_then(Track::offset);
                (*p, d.map(|d| d.round_ties_even() as i32))
            })
            .collect();
        let key = (self.gen, offsets.iter().map(|(_, d)| *d).collect());
        if self.composed.as_ref() == Some(&key) {
            return None;
        }
        self.composed = Some(key);
        Some((self.gen, Arc::new(shift_shown(&self.shown, &offsets))))
    }
}

/// Fenêtre (et son décalage) qui contient le centre horizontal du rect, à 4 px près.
fn pane_for<'a, T>(rect: &[i32; 4], offsets: &'a [(Pane, T)]) -> Option<&'a (Pane, T)> {
    let cx = rect[0] as f32 + rect[2] as f32 / 2.0;
    offsets
        .iter()
        .find(|(p, _)| p.l as f32 - 4.0 <= cx && cx <= p.r as f32 + 4.0)
}

/// Rect décalé et coupé à sa fenêtre, `None` s'il en reste moins de [`MIN_KEEP`] (`_shift_rect`).
fn shift_rect(rect: [i32; 4], offsets: &[(Pane, Option<i32>)]) -> Option<[i32; 4]> {
    let [x, y, w, h] = rect;
    let Some((p, d)) = pane_for(&rect, offsets) else {
        return Some(rect);
    };
    // suivi perdu : cadres laissés en place jusqu'à la prochaine analyse
    let Some(d) = *d else { return Some(rect) };
    let (y0, y1) = ((y + d).max(p.t), (y + d + h).min(p.b));
    if ((y1 - y0) as f32) < MIN_KEEP * h as f32 {
        return None;
    }
    Some([x, y0, w, y1 - y0])
}

/// Cadres et objets à jeter décalés de `offsets` (fenêtre, dy px ou `None`), toujours coupés au bord
/// de leur fenêtre (même à décalage nul : objets coupés de R3) ; retirés s'il en reste moins de
/// [`MIN_KEEP`]. Décalage `None` (suivi perdu) ou hors de toute fenêtre : inchangés.
pub fn shift_shown(s: &Shown, offsets: &[(Pane, Option<i32>)]) -> Shown {
    if offsets.is_empty() {
        return s.clone();
    }
    Shown {
        annotations: s
            .annotations
            .iter()
            .filter_map(|a| {
                shift_rect(a.rect, offsets).map(|rect| Annotation { rect, ..a.clone() })
            })
            .collect(),
        discard: s
            .discard
            .iter()
            .filter_map(|&r| shift_rect(r, offsets))
            .collect(),
        ..s.clone()
    }
}

/// Recouvrement (intersection sur union) de deux rects `[x, y, w, h]`.
fn iou(a: &[i32; 4], b: &[i32; 4]) -> f32 {
    let ix = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let iy = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    if ix <= 0 || iy <= 0 {
        return 0.0;
    }
    let inter = (ix * iy) as f32;
    inter / ((a[2] * a[3] + b[2] * b[3]) as f32 - inter)
}

/// Objets coupés repris par le suivi (R3, spec §5.3) : un cadre de `prev` (dernier modèle publié),
/// décalé du défilement `at` de l'image analysée, dont la part visible dans sa fenêtre est entre
/// [`MIN_KEEP`] et 0,4 (trop coupé pour être reconnu) et qui ne recouvre (IoU > 0,3) aucun cadre de
/// `new` y est ajouté, avec son rect entier. `at` doit être relatif au modèle de `prev`.
///
/// `same(avant, maintenant)` dit si la bande visible du cadre (`[x, y, w, h]` en pixels d'écran,
/// dans l'image de `prev` puis dans l'image analysée) n'a pas changé : sinon (objet retiré ou
/// remplacé, infobulle), le cadre n'est pas repris, même sans défilement.
pub fn carry_clipped(
    prev: &Shown,
    at: &ScrollSnap,
    new: Shown,
    same: impl Fn([i32; 4], [i32; 4]) -> bool,
) -> Shown {
    let mut out = new;
    for a in &prev.annotations {
        let Some((p, Some(d))) = pane_for(&a.rect, &at.moves) else {
            continue;
        };
        let [x, y0, w, h] = a.rect;
        let dy = d.round_ties_even() as i32;
        let y = y0 + dy;
        let (top, bottom) = (y.max(p.t), (y + h).min(p.b));
        let vis = (bottom - top) as f32 / h.max(1) as f32;
        let rect = [x, y, w, h];
        if (MIN_KEEP..CARRY_MAX_VISIBLE).contains(&vis)
            && !out
                .annotations
                .iter()
                .any(|b| iou(&b.rect, &rect) > CARRY_MAX_IOU)
            && same([x, top - dy, w, bottom - top], [x, top, w, bottom - top])
        {
            out.annotations.push(Annotation { rect, ..a.clone() });
        }
    }
    out
}

/// La bande `old` de `a` se retrouve-t-elle en `new` dans `b` (pixels d'écran, images de travail à
/// l'échelle `scale`) ? Écart absolu moyen au plus [`CARRY_MAX_DIFF`], à ±1 ligne près (arrondis du
/// défilement). Sans pixel commun aux deux images : rien ne dit le contraire, vrai.
pub fn band_unchanged(a: &Gray, b: &Gray, old: [i32; 4], new: [i32; 4], scale: f32) -> bool {
    let k = |v: i32| (v as f32 * scale).round() as i32;
    let (ox, oy, nx, ny) = (k(old[0]), k(old[1]), k(new[0]), k(new[1]));
    let (w, h) = (k(new[2]), k(new[3]));
    let inside = |g: &Gray, x: i32, y: i32| x >= 0 && y >= 0 && x < g.w as i32 && y < g.h as i32;
    let mut best: Option<f32> = None;
    for s in -1..=1 {
        let (mut sum, mut n) = (0u64, 0u64);
        for r in 0..h {
            for c in 0..w {
                let (xa, ya, xb, yb) = (ox + c, oy + s + r, nx + c, ny + r);
                if inside(a, xa, ya) && inside(b, xb, yb) {
                    let pa = a.data[ya as usize * a.w as usize + xa as usize];
                    let pb = b.data[yb as usize * b.w as usize + xb as usize];
                    sum += pa.abs_diff(pb) as u64;
                    n += 1;
                }
            }
        }
        if n > 0 {
            let mad = sum as f32 / n as f32;
            best = Some(best.map_or(mad, |m| m.min(mad)));
        }
    }
    best.is_none_or(|m| m <= CARRY_MAX_DIFF)
}
