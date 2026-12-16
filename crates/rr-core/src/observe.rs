//! Les deux mesures sur l'image, pures, faites avant la machine à états : [`glance`] (~1 ms, à
//! chaque image entière) et [`analyze`] (reconnaissance, quand la machine la demande).


use rr_vision::{analyze_grids, find_grids, quick_present, Catalog, Gray, Matcher};

use crate::annotate::build_shown;
use crate::follow::{pane_of, realign, shift_grid, track_scroll};
use crate::machine::{Analysis, Core, Glimpse, Look, Request};
use crate::model::Shot;
use crate::watch::{diff, gate_thumb, regions, structure, thumbs_of, Region, Thumb, Work};

/// Défilement ignoré en dessous (px de travail) : grille gardée telle quelle.
const MIN_SHIFT: f32 = 0.5;

/// Mesures de fermeture de l'image de travail `w` contre les zones `refs` des grilles `grids`.
pub fn glimpse(w: &Work, refs: &[Region], grids: &[rr_vision::Grid]) -> Glimpse {
    let thumbs = thumbs_of(&w.gray, refs);
    let base: Vec<Thumb> = refs.iter().map(|r| r.thumb.clone()).collect();
    Glimpse {
        diff: diff(&base, &thumbs),
        structure: structure(&w.gray, grids),
        thumbs,
    }
}

/// Ce que montre une image entière (`w` : son image de travail). Cadres affichés : verdict de
/// fermeture contre les références du coffre affiché, **sans aucune recherche de grille**, et
/// défilement fourni par le suivi (`shot.scroll`, × `w.scale`) s'il est relatif au modèle courant.
/// Sinon : grilles trouvées (`quick_present` d'abord, ~1 ms, avant la vraie recherche).
pub fn glance(core: &Core, w: &Work, shot: &Shot) -> Look {
    let size = (shot.img.w, shot.img.h);
    if let Some(o) = core.open() {
        if size != o.size {
            // autre résolution : la machine ferme, rien à mesurer
            return Look {
                shot: shot.id,
                size,
                judge: None,
                found: None,
                gate: gate_thumb(&w.img, &[]),
                moves: None,
            };
        }
        let moves = (shot.scroll.model_gen == core.gen()).then(|| {
            o.panes
                .iter()
                .map(|p| shot.scroll.move_of(p).map(|d| d * w.scale))
                .collect()
        });
        return Look {
            shot: shot.id,
            size,
            judge: Some(glimpse(w, &o.refs, &o.grids)),
            found: None,
            gate: gate_thumb(&w.img, &o.grids),
            moves,
        };
    }
    let found = if quick_present(&w.img) {
        find_grids(&w.img)
    } else {
        Vec::new()
    };
    Look {
        shot: shot.id,
        size,
        judge: None,
        gate: gate_thumb(&w.img, &found),
        found: Some(found),
        moves: None,
    }
}

/// Reconnaissance demandée par `req` sur l'image `shot` (`w` : son image de travail ; `prev` : image
/// de travail en gris de l'analyse précédente). Coffre affiché (`track`) : chaque grille est décalée
/// du défilement fourni (`req.moves`), sinon mesuré d'un coup contre `prev` ; une mesure manquante
/// ou une réanalyse périodique (`realign`) recale les grilles sur une nouvelle recherche
/// (`searched`). Puis objets, cadres, références de fermeture, fenêtres.
pub fn analyze(
    req: &Request,
    w: &Work,
    shot: &Shot,
    prev: Option<&Gray>,
    cat: &Catalog,
    m: &mut Matcher,
) -> Analysis {
    let mut grids = req.grids.clone();
    let mut searched = false;
    if req.track {
        let given = req.moves.as_ref().filter(|mv| mv.len() == grids.len());
        let mut lost = false;
        for (i, g) in grids.iter_mut().enumerate() {
            let d = given
                .and_then(|mv| mv[i])
                .or_else(|| prev.and_then(|p| track_scroll(p, &w.gray, g)));
            match d {
                Some(d) if d.abs() >= MIN_SHIFT => *g = shift_grid(g, d),
                Some(_) => {}
                None => lost = true,
            }
        }
        if lost || req.realign {
            // une image qui détecte moins de grilles (sac raté) ne remplace pas la grille connue
            grids = realign(&grids, &find_grids(&w.img));
            searched = true;
        }
    }
    let obs = analyze_grids(&w.img, &grids, cat, m);
    let shown = build_shown(&obs, cat, w.scale);
    Analysis {
        id: req.id,
        refs: regions(&w.gray, &grids),
        cov: structure(&w.gray, &grids),
        gray: w.gray.clone(),
        size: (shot.img.w, shot.img.h),
        scale: w.scale,
        panes: grids.iter().map(|g| pane_of(g, w.scale)).collect(),
        at: shot.scroll.clone(),
        base: shot.gray.clone(),
        recheck: None,
        searched,
        grids,
        shown,
    }
}
