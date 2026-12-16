//! Machine à états de l'overlay, sans image : `Look` et `Analysis` fabriqués, horloge simulée.
//! Portage des comportements temporels de `pipeline.Scanner` et de `app.Worker` (C1 à C27 du plan).

use std::sync::Arc;

use rr_core::annotate::{Annotation, Shown, Tint};
use rr_core::machine::{step, Analysis, Core, Effect, Event, Glimpse, Look, Phase, Request};
use rr_core::model::{DisplayModel, Pane, ScrollSnap};
use rr_core::watch::{gate_thumb, GateThumb, Region};
use rr_vision::segment::Grid;
use rr_vision::{Bgr, Gray, Kind};

const SIZE: (u32, u32) = (1440, 1080);

fn grid() -> Grid {
    Grid {
        kind: Kind::Container,
        x: 10.0,
        y: 10.0,
        cell: 20.0,
        cols: 4,
        rows: 4,
        visible_top: 10,
        visible_bottom: 90,
    }
}

/// Miniature de changement d'une image unie de valeur `v` sur `grids`.
fn gate(v: u8, grids: &[Grid]) -> GateThumb {
    gate_thumb(&Bgr::new(200, 200, vec![v; 200 * 200 * 3]), grids)
}

/// Image sans cadre affiché : grilles trouvées `found`, image `v`.
fn closed_look(found: Vec<Grid>, v: u8) -> Event {
    let g = gate(v, &found);
    Event::Look(Look {
        shot: 0,
        size: SIZE,
        judge: None,
        found: Some(found),
        gate: g,
        moves: None,
    })
}

/// Image avec cadres affichés : verdict sur (écart, structure), image `v`.
fn open_look(diff: f32, structure: f32, v: u8) -> Event {
    open_look_sized(diff, structure, v, SIZE)
}

fn open_look_sized(diff: f32, structure: f32, v: u8, size: (u32, u32)) -> Event {
    Event::Look(Look {
        shot: 0,
        size,
        judge: Some(Glimpse {
            diff,
            structure,
            thumbs: vec![vec![v as f32; 24 * 36]],
        }),
        found: None,
        gate: gate(v, &[grid()]),
        moves: Some(vec![Some(-3.0)]),
    })
}

fn pane() -> Pane {
    Pane {
        l: 13,
        t: 10,
        r: 87,
        b: 90,
        cell: 20.0,
    }
}

fn ann(rect: [i32; 4]) -> Annotation {
    Annotation {
        rect,
        tint: Tint::Gold,
        set_ids: vec![1],
        item_id: "x".into(),
    }
}

/// Résultat d'analyse fabriqué : `n` cadres sur la grille, structure 0,5.
fn analysis(id: u64, n: usize, at: ScrollSnap) -> Analysis {
    let gray = Arc::new(Gray::new(4, 4, vec![0; 16]));
    Analysis {
        id,
        grids: vec![grid()],
        shown: Shown {
            annotations: (0..n)
                .map(|i| ann([13 + 20 * i as i32, 30, 20, 20]))
                .collect(),
            ..Shown::empty()
        },
        refs: vec![Region {
            rect: [10, 10, 90, 90],
            thumb: vec![0.0; 24 * 36],
        }],
        cov: 0.5,
        gray: gray.clone(),
        size: SIZE,
        scale: 1.0,
        panes: vec![pane()],
        at,
        base: gray,
        recheck: None,
        searched: false,
    }
}

fn requests(fx: &[Effect]) -> Vec<&Request> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Analyze(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn publishes(fx: &[Effect]) -> Vec<&DisplayModel> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Publish(m) => Some(&**m),
            _ => None,
        })
        .collect()
}

fn logs(fx: &[Effect]) -> Vec<&str> {
    fx.iter()
        .filter_map(|e| match e {
            Effect::Log(m) => Some(m.as_str()),
            _ => None,
        })
        .collect()
}

fn clears(fx: &[Effect]) -> bool {
    fx.iter().any(|e| matches!(e, Effect::ClearCache))
}

/// Un seul `Publish`, vide.
fn published_empty(fx: &[Effect]) -> bool {
    let p = publishes(fx);
    p.len() == 1 && p[0].shown.annotations.is_empty() && p[0].panes.is_empty()
}

/// Pilote minimal : applique l'événement et répond aussitôt à une demande d'analyse par `n` cadres.
struct Sim {
    core: Option<Core>,
    effects: Vec<Effect>,
    analyses: usize,
    frames: usize,
}

impl Sim {
    fn new(settle: bool) -> Sim {
        Sim {
            core: Some(Core::new(settle)),
            effects: Vec::new(),
            analyses: 0,
            frames: 3,
        }
    }

    fn core(&self) -> &Core {
        self.core.as_ref().unwrap()
    }

    /// Effets de l'événement (et de l'analyse demandée, s'il y en a une).
    fn feed(&mut self, ev: Event, t: f64) -> Vec<Effect> {
        let out = self.run(ev, t);
        self.effects.extend(out.iter().cloned());
        out
    }

    fn run(&mut self, ev: Event, t: f64) -> Vec<Effect> {
        let (core, fx) = step(self.core.take().unwrap(), ev, t);
        self.core = Some(core);
        let mut out = Vec::new();
        for e in fx {
            if let Effect::Analyze(r) = &e {
                self.analyses += 1;
                let at = ScrollSnap {
                    model_gen: self.core().gen(),
                    moves: vec![(pane(), Some(0.0))],
                };
                let more = self.run(
                    Event::Analyzed(Box::new(analysis(r.id, self.frames, at))),
                    t,
                );
                out.push(e);
                out.extend(more);
            } else {
                out.push(e);
            }
        }
        out
    }

    /// Coffre ouvert à `t` : image trouvée puis analysée.
    fn open(&mut self, t: f64) {
        let fx = self.feed(closed_look(vec![grid()], 50), t);
        assert_eq!(requests(&fx).len(), 1);
        assert!(matches!(self.core().phase(), Phase::Open(_)));
    }
}

#[test]
fn unchanged_look_no_analyze() {
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(open_look(0.5, 0.5, 50), 0.1);
    assert!(requests(&fx).is_empty(), "image inchangée : pas d'analyse");
    assert!(publishes(&fx).is_empty());
    let fx = s.feed(open_look(0.5, 0.5, 120), 0.2);
    assert_eq!(requests(&fx).len(), 1, "contenu changé : analyse");
}

#[test]
fn grids_gone_publishes_empty() {
    // grille disparue (image noire) : fermé, effacement
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(open_look(60.0, 0.0, 0), 0.1);
    assert!(published_empty(&fx));
    assert_eq!(s.core().phase_name(), "Closed");
    assert_eq!(logs(&fx), ["Coffre fermé (écart 60.0)."]);
    // analyse sans grille (recalage raté) alors que des cadres étaient affichés : effacement
    let mut s = Sim::new(false);
    s.open(0.0);
    let (core, fx) = step(s.core.take().unwrap(), open_look(0.5, 0.5, 120), 0.2);
    let id = requests(&fx)[0].id;
    let mut a = analysis(id, 3, ScrollSnap::default());
    a.grids.clear();
    let (core, fx) = step(core, Event::Analyzed(Box::new(a)), 0.3);
    assert!(published_empty(&fx));
    assert_eq!(core.phase_name(), "Closed");
    // sans grille trouvée, rien d'affiché : rien à publier
    let (core, fx) = step(core, closed_look(vec![], 0), 0.4);
    assert!(fx.is_empty());
    assert_eq!(core.phase_name(), "Closed");
}

#[test]
fn periodic_rescan_after_1_5_s() {
    let mut s = Sim::new(false);
    s.open(0.0);
    assert!(requests(&s.feed(open_look(0.5, 0.5, 50), 0.5)).is_empty());
    let fx = s.feed(open_look(0.5, 0.5, 50), 2.0);
    let r = requests(&fx);
    assert_eq!(r.len(), 1, "réanalyse périodique");
    assert!(r[0].track && r[0].realign, "périodique : grille recalée");
    assert_eq!(r[0].moves, Some(vec![Some(-3.0)]));
    assert_eq!(r[0].grids, vec![grid()]);
}

/// Image avec cadres affichés, défilement `mv` depuis l'image analysée.
fn open_look_moved(v: u8, mv: f32) -> Event {
    let Event::Look(mut l) = open_look(0.5, 0.5, v) else {
        unreachable!()
    };
    l.moves = Some(vec![Some(mv)]);
    Event::Look(l)
}

/// Défilement en cours (le suivi bouge d'une image à l'autre) : aucune réanalyse, même
/// périodique ; une seule quand il s'arrête.
#[test]
fn no_analysis_while_scrolling() {
    let mut s = Sim::new(false);
    s.open(0.0);
    assert!(requests(&s.feed(open_look_moved(50, 0.0), 0.1)).is_empty());
    for (i, mv) in [-10.0, -25.0, -40.0, -60.0].into_iter().enumerate() {
        let t = 0.2 + i as f64 * 0.6; // jusqu'à 2,0 s : la réanalyse périodique attend aussi
        let fx = s.feed(open_look_moved(100 + 10 * i as u8, mv), t);
        assert!(requests(&fx).is_empty(), "défilement à {t} s : pas d'analyse");
    }
    let fx = s.feed(open_look_moved(130, -60.0), 2.1);
    assert_eq!(requests(&fx).len(), 1, "défilement arrêté : une analyse");
    assert!(requests(&s.feed(open_look_moved(130, 0.0), 2.2)).is_empty());
}

#[test]
fn scroll_forces_tracked_analysis() {
    // gros écart, grille intacte : défilement, pas une fermeture ; analyse suivie forcée
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(open_look(30.0, 0.45, 50), 0.1);
    let r = requests(&fx);
    assert_eq!(r.len(), 1);
    assert!(r[0].track && !r[0].realign);
    assert_eq!(s.core().phase_name(), "Open");
    assert!(!clears(&fx), "le cache sert au défilement");
}

#[test]
fn suspect_twice_closes() {
    // structure trop faible pour juger : deux images de suite au-delà du seuil ferment
    let mut s = Sim::new(false);
    s.open(0.0);
    let (core, fx) = step(
        s.core.take().unwrap(),
        Event::Analyzed(Box::new(analysis(99, 0, ScrollSnap::default()))),
        0.0,
    );
    assert!(fx.is_empty(), "analyse non attendue : ignorée");
    s.core = Some(core);
    // cov_ref 0,5 ≥ STRUCTURE_MIN : on fabrique une analyse à structure faible
    let fx = s.feed(open_look(0.5, 0.5, 120), 0.1);
    assert_eq!(requests(&fx).len(), 1);
    let mut sim = Sim::new(false);
    let (core, fx) = step(sim.core.take().unwrap(), closed_look(vec![grid()], 50), 0.0);
    let id = requests(&fx)[0].id;
    let mut a = analysis(id, 2, ScrollSnap::default());
    a.cov = 0.1;
    let (core, _) = step(core, Event::Analyzed(Box::new(a)), 0.0);
    let (core, fx) = step(core, open_look(12.0, 0.1, 50), 0.1);
    assert_eq!(core.phase_name(), "Closing");
    assert!(fx.iter().all(|e| matches!(e, Effect::Analyze(_))) && publishes(&fx).is_empty());
    let (core, fx) = step(core, open_look(12.0, 0.1, 50), 0.2);
    assert_eq!(core.phase_name(), "Closed");
    assert!(published_empty(&fx));
    // une seule image suspecte puis retour : toujours ouvert
    let mut sim = Sim::new(false);
    let (core, fx) = step(sim.core.take().unwrap(), closed_look(vec![grid()], 50), 0.0);
    let mut a = analysis(requests(&fx)[0].id, 2, ScrollSnap::default());
    a.cov = 0.1;
    let (core, _) = step(core, Event::Analyzed(Box::new(a)), 0.0);
    let (core, _) = step(core, open_look(12.0, 0.1, 50), 0.1);
    let (core, fx) = step(core, open_look(1.0, 0.1, 50), 0.2);
    assert_eq!(core.phase_name(), "Open");
    assert!(publishes(&fx).is_empty());
}

#[test]
fn settle_waits_for_stable() {
    let mut s = Sim::new(true);
    assert!(
        s.feed(closed_look(vec![], 0), 0.0).is_empty(),
        "rien d'ouvert"
    );
    let fx = s.feed(closed_look(vec![grid()], 30), 0.1);
    assert!(requests(&fx).is_empty(), "apparition : on attend");
    assert_eq!(s.core().phase_name(), "Opening");
    let fx = s.feed(closed_look(vec![grid()], 50), 0.2);
    assert!(requests(&fx).is_empty(), "encore en mouvement : on attend");
    let fx = s.feed(closed_look(vec![grid()], 50), 0.3);
    assert_eq!(requests(&fx).len(), 1, "stable : analyse");
    assert!(!requests(&fx)[0].track);
    assert_eq!(s.core().phase_name(), "Open");
    assert_eq!(publishes(&fx)[0].shown.annotations.len(), 3);
    // l'inventaire disparaît pendant l'attente : retour à Closed
    let mut s = Sim::new(true);
    s.feed(closed_look(vec![grid()], 30), 0.0);
    let fx = s.feed(closed_look(vec![], 0), 0.05);
    assert_eq!(s.core().phase_name(), "Closed");
    assert!(publishes(&fx).is_empty());
}

#[test]
fn settle_gives_up_after_0_3_s() {
    let mut s = Sim::new(true);
    s.feed(closed_look(vec![], 0), 0.0);
    let since = 0.1;
    s.feed(closed_look(vec![grid()], 10), since);
    let mut first = None;
    for k in 1..20 {
        let t = since + k as f64 * 0.05;
        // décor qui bouge sans cesse : chaque image a changé
        let fx = s.feed(closed_look(vec![grid()], 10 + 20 * (k % 2 + 1) as u8), t);
        if !requests(&fx).is_empty() {
            first = Some(k);
            break;
        }
    }
    assert_eq!(first, Some(6), "analyse à since + SETTLE_MAX_S");
}

#[test]
fn close_forces_next_analysis() {
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(open_look(60.0, 0.0, 50), 0.1);
    assert!(published_empty(&fx));
    // même image juste après (porte inchangée, pas encore dû) : analyse forcée, cadres de retour
    let fx = s.feed(closed_look(vec![grid()], 50), 0.2);
    assert_eq!(requests(&fx).len(), 1);
    assert_eq!(publishes(&fx)[0].shown.annotations.len(), 3);
}

#[test]
fn pause_clears_and_resets() {
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(Event::Enabled(false), 0.1);
    assert!(published_empty(&fx));
    assert!(clears(&fx));
    assert_eq!(s.core().phase_name(), "Paused");
    assert!(
        s.feed(closed_look(vec![grid()], 50), 0.2).is_empty(),
        "en pause : images ignorées"
    );
    assert!(s.feed(open_look(0.0, 0.5, 50), 0.25).is_empty());
    let fx = s.feed(Event::Enabled(true), 0.3);
    assert!(
        publishes(&fx).is_empty(),
        "rien au retour avant une nouvelle analyse"
    );
    assert_eq!(s.core().phase_name(), "Closed");
    let fx = s.feed(closed_look(vec![grid()], 50), 0.35);
    assert_eq!(requests(&fx).len(), 1, "analyse à la première image");
    // pause répétée : sans effet
    s.feed(Event::Enabled(false), 0.4);
    assert!(s.feed(Event::Enabled(false), 0.5).is_empty());
}

#[test]
fn hidden_like_pause() {
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(Event::Focus(false), 0.1);
    assert!(published_empty(&fx));
    assert!(clears(&fx));
    assert_eq!(s.core().phase_name(), "Hidden");
    assert!(
        s.feed(closed_look(vec![grid()], 50), 0.2).is_empty(),
        "caché : aucune analyse"
    );
    // pause pendant qu'il est caché, retour du focus : toujours en pause
    s.feed(Event::Enabled(false), 0.3);
    assert_eq!(s.core().phase_name(), "Paused");
    s.feed(Event::Focus(true), 0.4);
    assert_eq!(s.core().phase_name(), "Paused");
    s.feed(Event::Enabled(true), 0.5);
    assert_eq!(s.core().phase_name(), "Closed");
    let fx = s.feed(closed_look(vec![grid()], 50), 0.6);
    assert_eq!(requests(&fx).len(), 1);
    // focus perdu puis rendu : Closed, analyse forcée
    s.feed(Event::Focus(false), 0.7);
    s.feed(Event::Focus(true), 0.8);
    assert_eq!(s.core().phase_name(), "Closed");
    assert_eq!(
        requests(&s.feed(closed_look(vec![grid()], 50), 0.9)).len(),
        1
    );
}

#[test]
fn capture_failure_logged_once() {
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(Event::CaptureFailed("écran verrouillé".into()), 0.1);
    assert_eq!(
        logs(&fx),
        ["Capture d'écran impossible pour l'instant (écran verrouillé), nouvel essai chaque seconde…"]
    );
    assert!(published_empty(&fx));
    assert_eq!(s.core().phase_name(), "Closed");
    let fx = s.feed(Event::CaptureFailed("écran verrouillé".into()), 1.1);
    assert!(fx.is_empty(), "un seul message par panne");
    let fx = s.feed(closed_look(vec![grid()], 50), 2.1);
    assert_eq!(logs(&fx)[0], "Capture d'écran rétablie.");
    assert_eq!(requests(&fx).len(), 1);
    assert!(s
        .feed(closed_look(vec![], 0), 2.2)
        .iter()
        .all(|e| !matches!(e, Effect::Log(_))));
}

#[test]
fn analysis_failure_clears() {
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(Event::Failed("division par zéro".into()), 0.1);
    assert_eq!(logs(&fx), ["Erreur pendant l'analyse : division par zéro"]);
    assert!(published_empty(&fx));
    assert_eq!(s.core().phase_name(), "Closed");
    let fx = s.feed(closed_look(vec![grid()], 50), 0.2);
    assert_eq!(requests(&fx).len(), 1, "l'overlay continue");
}

#[test]
fn recheck_closed_drops_result() {
    let core = Core::new(false);
    let (core, fx) = step(core, closed_look(vec![grid()], 50), 0.0);
    let id = requests(&fx)[0].id;
    let mut a = analysis(id, 4, ScrollSnap::default());
    a.recheck = Some(Glimpse {
        diff: 30.0,
        structure: 0.05,
        thumbs: vec![],
    });
    let (core, fx) = step(core, Event::Analyzed(Box::new(a)), 0.2);
    assert!(
        publishes(&fx)
            .iter()
            .all(|m| m.shown.annotations.is_empty()),
        "aucun cadre"
    );
    assert_eq!(core.phase_name(), "Closed");
    // l'image suivante est analysée (fermeture forcée)
    let (_, fx) = step(core, closed_look(vec![grid()], 50), 0.3);
    assert_eq!(requests(&fx).len(), 1);
    // gros écart mais grille intacte (défilement pendant l'analyse) : résultat gardé
    let core = Core::new(false);
    let (core, fx) = step(core, closed_look(vec![grid()], 50), 0.0);
    let mut a = analysis(requests(&fx)[0].id, 4, ScrollSnap::default());
    a.recheck = Some(Glimpse {
        diff: 30.0,
        structure: 0.4,
        thumbs: vec![],
    });
    let (core, fx) = step(core, Event::Analyzed(Box::new(a)), 0.2);
    assert_eq!(publishes(&fx)[0].shown.annotations.len(), 4);
    assert_eq!(core.phase_name(), "Open");
}

#[test]
fn analyzed_after_pause_dropped() {
    let core = Core::new(false);
    let (core, fx) = step(core, closed_look(vec![grid()], 50), 0.0);
    let id = requests(&fx)[0].id;
    let (core, _) = step(core, Event::Enabled(false), 0.05);
    let (core, _) = step(core, Event::Enabled(true), 0.06);
    let (core, fx) = step(
        core,
        Event::Analyzed(Box::new(analysis(id, 4, ScrollSnap::default()))),
        0.1,
    );
    assert!(fx.is_empty(), "résultat d'avant la pause jeté");
    assert_eq!(core.phase_name(), "Closed");
    // une analyse demandée pendant la pause n'existe pas ; en pause, un résultat est jeté
    let (core, fx) = step(core, closed_look(vec![grid()], 50), 0.2);
    let id = requests(&fx)[0].id;
    let (core, _) = step(core, Event::Enabled(false), 0.25);
    let (core, fx) = step(
        core,
        Event::Analyzed(Box::new(analysis(id, 4, ScrollSnap::default()))),
        0.3,
    );
    assert!(fx.is_empty());
    assert_eq!(core.phase_name(), "Paused");
}

#[test]
fn resolution_change_closes() {
    let mut s = Sim::new(false);
    s.open(0.0);
    let fx = s.feed(open_look_sized(0.0, 0.5, 50, (1920, 1080)), 0.1);
    assert!(published_empty(&fx));
    assert_eq!(s.core().phase_name(), "Closed");
    assert!(
        s.core().open().is_none(),
        "plus de grille d'une autre résolution"
    );
}

#[test]
fn analyzed_carries_clipped_frames() {
    // cadre très coupé (38 % visible) gardé de l'analyse précédente, décalé du défilement
    let (core, fx) = step(Core::new(false), closed_look(vec![grid()], 50), 0.0);
    let mut a = analysis(requests(&fx)[0].id, 0, ScrollSnap::default());
    a.shown.annotations = vec![ann([20, 10, 20, 50])];
    let (core, fx) = step(core, Event::Analyzed(Box::new(a)), 0.0);
    let gen = publishes(&fx)[0].gen;
    let (core, fx) = step(core, open_look(0.5, 0.5, 120), 0.1);
    let at = ScrollSnap {
        model_gen: gen,
        moves: vec![(pane(), Some(-31.0))],
    };
    let a = analysis(requests(&fx)[0].id, 0, at);
    let (core, fx) = step(core, Event::Analyzed(Box::new(a)), 0.1);
    let m = publishes(&fx)[0];
    assert_eq!(m.shown.annotations.len(), 1);
    assert_eq!(m.shown.annotations[0].rect, [20, -21, 20, 50]);
    let Some(Effect::Sets(sets)) = fx.iter().find(|e| matches!(e, Effect::Sets(_))) else {
        panic!("onglet Sets");
    };
    assert_eq!(sets.annotations.len(), 1);
    // instantané relatif à un autre modèle : rien de repris
    let (core, fx) = step(core, open_look(0.5, 0.5, 50), 0.2);
    let at = ScrollSnap {
        model_gen: 0,
        moves: vec![(pane(), Some(-31.0))],
    };
    let (_, fx) = step(
        core,
        Event::Analyzed(Box::new(analysis(requests(&fx)[0].id, 0, at))),
        0.2,
    );
    assert!(publishes(&fx)[0].shown.annotations.is_empty());
}

#[test]
fn generation_strictly_increases() {
    let mut s = Sim::new(true);
    let evs: Vec<(Event, f64)> = vec![
        (closed_look(vec![grid()], 10), 0.0),
        (closed_look(vec![grid()], 10), 0.05),
        (open_look(0.5, 0.5, 30), 0.1),
        (open_look(30.0, 0.45, 40), 0.2),
        (Event::Enabled(false), 0.3),
        (Event::Enabled(false), 0.35),
        (Event::Enabled(true), 0.4),
        (closed_look(vec![grid()], 40), 0.45),
        (closed_look(vec![grid()], 40), 0.5),
        (Event::Focus(false), 0.6),
        (Event::Focus(true), 0.7),
        (Event::CaptureFailed("x".into()), 0.8),
        (closed_look(vec![grid()], 40), 0.9),
        (closed_look(vec![grid()], 40), 0.95),
        (open_look(60.0, 0.0, 0), 1.0),
        (Event::Failed("y".into()), 1.1),
        (closed_look(vec![grid()], 40), 1.2),
        (closed_look(vec![grid()], 40), 1.25),
        (open_look_sized(0.0, 0.5, 40, (800, 600)), 1.3),
    ];
    for (ev, t) in evs {
        s.feed(ev, t);
    }
    let gens: Vec<u64> = publishes(&s.effects).iter().map(|m| m.gen).collect();
    assert!(gens.len() >= 8, "{gens:?}");
    assert!(gens.windows(2).all(|w| w[0] < w[1]), "{gens:?}");
    assert_eq!(*gens.last().unwrap(), s.core().gen());
}

#[test]
fn every_phase_change_traced() {
    let mut s = Sim::new(true);
    let mut names = vec![s.core().phase_name()];
    let evs: Vec<(Event, f64)> = vec![
        (closed_look(vec![grid()], 10), 0.0),
        (closed_look(vec![grid()], 10), 0.05),
        (Event::Focus(false), 0.1),
        (Event::Enabled(false), 0.2),
        (Event::Enabled(true), 0.3),
        (Event::Focus(true), 0.4),
        (closed_look(vec![grid()], 10), 0.5),
        (closed_look(vec![grid()], 10), 0.55),
        (open_look(60.0, 0.0, 0), 0.6),
    ];
    for (ev, t) in evs {
        s.feed(ev, t);
        let n = s.core().phase_name();
        if *names.last().unwrap() != n {
            names.push(n);
        }
    }
    let tr = s.core().trace();
    // les passages par Opening et Closed pendant une même image comptent aussi
    assert!(tr.len() >= names.len() - 1);
    assert_eq!(tr.front().unwrap().from, "Closed");
    assert_eq!(tr.back().unwrap().to, s.core().phase_name());
    for w in tr.iter().collect::<Vec<_>>().windows(2) {
        assert_eq!(w[0].to, w[1].from, "chaîne continue");
        assert!(w[0].t <= w[1].t);
    }
    for n in ["Opening", "Open", "Hidden", "Paused", "Closed"] {
        assert!(tr.iter().any(|x| x.to == n), "{n}");
    }
    assert!(tr.iter().all(|x| !x.cause.is_empty()));
    let line = tr.back().unwrap().to_string();
    assert!(line.contains("Open → Closed"), "{line}");
}

#[test]
fn resume_skips_settle_once() {
    // retour de pause ou d'Alt-Tab : coffre déjà ouvert, pas de fondu, cadres à la première image
    for (off, on) in [
        (Event::Enabled(false), Event::Enabled(true)),
        (Event::Focus(false), Event::Focus(true)),
    ] {
        let mut s = Sim::new(true);
        s.feed(closed_look(vec![grid()], 50), 0.0);
        s.feed(closed_look(vec![grid()], 50), 0.05);
        assert_eq!(s.core().phase_name(), "Open");
        s.feed(off, 0.1);
        s.feed(on, 0.2);
        let fx = s.feed(closed_look(vec![grid()], 50), 0.25);
        assert_eq!(requests(&fx).len(), 1, "analyse à la première image");
        assert_eq!(s.core().phase_name(), "Open");
        // une seule fois : un coffre qui apparaît ensuite attend son fondu
        s.feed(open_look(60.0, 0.0, 0), 0.3);
        let fx = s.feed(closed_look(vec![grid()], 70), 0.35);
        assert!(requests(&fx).is_empty());
        assert_eq!(s.core().phase_name(), "Opening");
    }
    // retour sur un écran sans inventaire : l'attente du fondu revient pour la suite
    let mut s = Sim::new(true);
    s.feed(Event::Focus(false), 0.0);
    s.feed(Event::Focus(true), 0.1);
    s.feed(closed_look(vec![], 0), 0.15);
    let fx = s.feed(closed_look(vec![grid()], 50), 0.2);
    assert!(requests(&fx).is_empty());
    assert_eq!(s.core().phase_name(), "Opening");
}

/// Motif 100×100 décalé de `dy` lignes (vers le haut si négatif).
fn pattern(dy: i32) -> Arc<Gray> {
    let data = (0..100i32)
        .flat_map(|y| (0..100i32).map(move |x| ((x * 7 + (y - dy) * 13).rem_euclid(251)) as u8))
        .collect();
    Arc::new(Gray::new(100, 100, data))
}

fn analysis_on(id: u64, at: ScrollSnap, gray: Arc<Gray>) -> Analysis {
    let mut a = analysis(id, 0, at);
    a.gray = gray.clone();
    a.base = gray;
    a
}

#[test]
fn carried_frame_dropped_when_band_changes() {
    // cadre repris (38 % visible) puis l'objet est retiré sans défilement : le cadre ne reste pas
    let (core, fx) = step(Core::new(false), closed_look(vec![grid()], 50), 0.0);
    let mut a = analysis_on(requests(&fx)[0].id, ScrollSnap::default(), pattern(0));
    a.shown.annotations = vec![ann([20, 10, 20, 50])];
    let (core, fx) = step(core, Event::Analyzed(Box::new(a)), 0.0);
    let gen = publishes(&fx)[0].gen;
    let (core, fx) = step(core, open_look(0.5, 0.5, 120), 0.1);
    let at = ScrollSnap {
        model_gen: gen,
        moves: vec![(pane(), Some(-31.0))],
    };
    let a = analysis_on(requests(&fx)[0].id, at, pattern(-31));
    let (core, fx) = step(core, Event::Analyzed(Box::new(a)), 0.1);
    assert_eq!(
        publishes(&fx)[0].shown.annotations.len(),
        1,
        "même contenu décalé : repris"
    );
    let gen = publishes(&fx)[0].gen;
    let still = |core: Core, gray: Arc<Gray>| {
        let (core, fx) = step(core, open_look(0.5, 0.5, 60), 2.0);
        let at = ScrollSnap {
            model_gen: gen,
            moves: vec![(pane(), Some(0.0))],
        };
        let a = analysis_on(requests(&fx)[0].id, at, gray);
        let (_, fx) = step(core, Event::Analyzed(Box::new(a)), 2.0);
        publishes(&fx)[0].shown.annotations.len()
    };
    assert_eq!(
        still(core.clone(), pattern(-31)),
        1,
        "rien n'a bougé : gardé"
    );
    let mut gone = (*pattern(-31)).clone();
    for y in 10..29 {
        for x in 20..40 {
            gone.data[y * 100 + x] = 0;
        }
    }
    assert_eq!(
        still(core, Arc::new(gone)),
        0,
        "objet retiré : cadre effacé"
    );
}
