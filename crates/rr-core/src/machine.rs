//! Machine à états de l'overlay : quand analyser, afficher, garder ou effacer les cadres. Portage de
//! la logique temporelle de `pipeline.Scanner` et de `app.Worker`, sans image, sans horloge et sans
//! entrée-sortie : [`step`]`(état, événement, t) -> (état, effets)`.
//!
//! Les mesures sur l'image sont faites avant (`observe::glance`, ~1 ms) et arrivent dans un
//! [`Look`] ; la reconnaissance est demandée par [`Effect::Analyze`] et revient en
//! [`Event::Analyzed`]. Chaque [`Effect::Publish`] porte une génération strictement croissante ;
//! chaque changement de phase est gardé dans la trace (rapport F8).
//!
//! | Phase | Sens |
//! |---|---|
//! | `Paused` | overlay en pause (touche) : rien d'affiché, aucune analyse |
//! | `Hidden` | le jeu n'est pas au premier plan : comme la pause |
//! | `Closed` | aucun inventaire affiché ; on cherche les grilles à chaque image |
//! | `Opening` | inventaire apparu : on attend une image stable (fondu d'ouverture) |
//! | `Open` | cadres affichés ; fermeture jugée à chaque image sans chercher les grilles |
//! | `Closing` | une image au-delà du seuil sans structure lisible : une seconde fermera |

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;

use rr_vision::segment::Grid;
use rr_vision::Gray;

use crate::annotate::Shown;
use crate::consts::{CLOSE_DIFF, RESCAN_S, SCROLL_STILL_PX, SETTLE_MAX_S, STRUCTURE_MIN, TRACE_LEN};
use crate::follow::{band_unchanged, carry_clipped};
use crate::model::{DisplayModel, Pane, ScrollSnap};
use crate::watch::{gate_changed, judge, GateThumb, Region, Thumb, Verdict};

/// Heure en secondes (horloge monotone, ou simulée).
pub type Secs = f64;

/// Mesures de fermeture d'une image contre les zones de la dernière analyse (px de travail).
#[derive(Debug, Clone, PartialEq)]
pub struct Glimpse {
    /// Écart des miniatures aux références.
    pub diff: f32,
    /// Structure de la grille (lignes entre colonnes) dans l'image.
    pub structure: f32,
    /// Miniatures de l'image, nouvelles références si l'écart est petit.
    pub thumbs: Vec<Thumb>,
}

/// Ce que `glance` a vu sur une image entière (~1 ms).
#[derive(Debug, Clone)]
pub struct Look {
    /// Numéro de la capture.
    pub shot: u64,
    /// Taille de l'image (px de l'écran).
    pub size: (u32, u32),
    /// Cadres affichés : verdict de fermeture (aucune recherche de grille).
    pub judge: Option<Glimpse>,
    /// Rien d'affiché : grilles trouvées (px de travail), vide si aucun inventaire.
    pub found: Option<Vec<Grid>>,
    /// Miniature de changement sur les grilles affichées ou trouvées.
    pub gate: GateThumb,
    /// Défilement de chaque grille affichée depuis l'image analysée (px de travail), fourni par le
    /// suivi si son instantané est relatif au modèle courant.
    pub moves: Option<Vec<Option<f32>>>,
}

/// Demande de reconnaissance.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// Numéro attendu dans [`Analysis::id`] ; toute autre réponse est jetée.
    pub id: u64,
    /// Grilles à analyser (px de travail) : trouvées, ou celles du coffre affiché.
    pub grids: Vec<Grid>,
    /// Coffre affiché : grilles à décaler du défilement (`moves`, sinon mesuré) avant l'analyse.
    pub track: bool,
    pub moves: Option<Vec<Option<f32>>>,
    /// Réanalyse périodique : grilles recalées sur une nouvelle recherche.
    pub realign: bool,
}

/// Résultat d'une reconnaissance.
#[derive(Debug, Clone)]
pub struct Analysis {
    pub id: u64,
    /// Grilles analysées (px de travail), vides si aucune.
    pub grids: Vec<Grid>,
    /// Ce qu'il faut afficher (px de l'écran).
    pub shown: Shown,
    /// Zones des grilles et leurs miniatures : références de fermeture.
    pub refs: Vec<Region>,
    /// Structure de la grille dans l'image analysée.
    pub cov: f32,
    /// Image analysée en gris (travail) : référence du défilement mesuré d'un coup.
    pub gray: Arc<Gray>,
    /// Taille de l'image analysée (px de l'écran).
    pub size: (u32, u32),
    /// Facteur de travail (travail / écran).
    pub scale: f32,
    /// Fenêtres des grilles (px de l'écran).
    pub panes: Vec<Pane>,
    /// Instantané de défilement de l'image analysée.
    pub at: ScrollSnap,
    /// Image analysée en gris (écran) : départ des pistes de suivi.
    pub base: Arc<Gray>,
    /// Analyse longue (≥ `QUICK_CHECK_S`) : mesures de fermeture sur la dernière image.
    pub recheck: Option<Glimpse>,
    /// Les grilles ont été recherchées (recalage), et non seulement décalées.
    pub searched: bool,
}

/// Événement reçu par la machine.
#[derive(Debug, Clone)]
pub enum Event {
    /// Une image entière, mesurée.
    Look(Look),
    /// Une reconnaissance terminée.
    Analyzed(Box<Analysis>),
    /// La reconnaissance a échoué (panique), message en clair.
    Failed(String),
    /// Overlay activé ou mis en pause (touche, interface).
    Enabled(bool),
    /// Le jeu passe au premier plan ou le quitte (Alt-Tab).
    Focus(bool),
    /// Capture d'écran impossible, message en clair.
    CaptureFailed(String),
}

/// Effet demandé par la machine.
#[derive(Debug, Clone)]
pub enum Effect {
    /// Lancer une reconnaissance.
    Analyze(Request),
    /// Nouveau modèle d'affichage (génération croissante).
    Publish(Arc<DisplayModel>),
    /// Résultat d'une analyse, pour l'onglet Sets.
    Sets(Arc<Shown>),
    /// Vider le cache de reconnaissance (changement de phase).
    ClearCache,
    /// Ligne du journal de l'onglet Overlay.
    Log(String),
}

/// Coffre affiché : ce qu'il faut pour juger sa fermeture et suivre son défilement.
#[derive(Debug, Clone)]
pub struct Open {
    /// Grilles de l'image analysée (px de travail).
    pub grids: Vec<Grid>,
    /// Zones et miniatures de référence (rafraîchies par les petits écarts).
    pub refs: Vec<Region>,
    /// Structure au moment de l'analyse.
    pub cov_ref: f32,
    /// Image analysée en gris (travail).
    pub gray: Arc<Gray>,
    /// Taille de l'écran analysé.
    pub size: (u32, u32),
    pub scale: f32,
    pub panes: Vec<Pane>,
    /// Ce qui est publié (avant décalage).
    pub shown: Arc<Shown>,
}

/// Le défilement a-t-il bougé (≥ `SCROLL_STILL_PX` sur une fenêtre) depuis l'image précédente ?
fn scrolled(prev: Option<&[Option<f32>]>, cur: Option<&[Option<f32>]>) -> bool {
    match (prev, cur) {
        (Some(p), Some(c)) if p.len() == c.len() => p.iter().zip(c).any(|(a, b)| match (a, b) {
            (Some(a), Some(b)) => (a - b).abs() >= SCROLL_STILL_PX,
            _ => false,
        }),
        _ => false,
    }
}

/// Phase de l'overlay.
#[derive(Debug, Clone)]
pub enum Phase {
    Paused,
    Hidden,
    Closed,
    Opening { since: Secs },
    Open(Box<Open>),
    Closing(Box<Open>),
}

impl Phase {
    /// Nom de la phase (trace, rejeu).
    pub fn name(&self) -> &'static str {
        match self {
            Phase::Paused => "Paused",
            Phase::Hidden => "Hidden",
            Phase::Closed => "Closed",
            Phase::Opening { .. } => "Opening",
            Phase::Open(_) => "Open",
            Phase::Closing(_) => "Closing",
        }
    }
}

/// Changement de phase, gardé dans la trace.
#[derive(Debug, Clone, PartialEq)]
pub struct Transition {
    pub t: Secs,
    pub from: &'static str,
    pub to: &'static str,
    pub cause: &'static str,
}

impl fmt::Display for Transition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:.3} {} → {} ({})",
            self.t, self.from, self.to, self.cause
        )
    }
}

/// État complet de la machine.
#[derive(Debug, Clone)]
pub struct Core {
    phase: Phase,
    settle: bool,
    enabled: bool,
    focus: bool,
    gen: u64,
    /// Analyse suivante forcée (après une fermeture, ou contenu changé sous une grille intacte).
    force: bool,
    last_full: Secs,
    gate: Option<GateThumb>,
    /// Analyse attendue.
    pending: Option<u64>,
    next_id: u64,
    /// Capture en panne (un seul message par panne).
    broken: bool,
    /// Reprise (pause levée, retour au jeu) : la première image n'attend pas le fondu d'ouverture.
    resume: bool,
    /// Défilement de la dernière image vue avec des cadres (relatif au modèle publié) : s'il change
    /// d'une image à l'autre, le joueur fait défiler.
    prev_moves: Option<Vec<Option<f32>>>,
    trace: VecDeque<Transition>,
}

/// Applique un événement à l'heure `t` : nouvel état et effets.
pub fn step(core: Core, ev: Event, t: Secs) -> (Core, Vec<Effect>) {
    let mut core = core;
    let fx = core.apply(ev, t);
    (core, fx)
}

impl Core {
    /// Overlay actif, jeu au premier plan, rien d'affiché. `settle` : attendre une image stable
    /// quand un inventaire apparaît (l'appli) ; sans, analyse dès la première image (tests).
    pub fn new(settle: bool) -> Core {
        Core {
            phase: Phase::Closed,
            settle,
            enabled: true,
            focus: true,
            gen: 0,
            force: false,
            last_full: f64::NEG_INFINITY,
            gate: None,
            pending: None,
            next_id: 1,
            broken: false,
            resume: false,
            prev_moves: None,
            trace: VecDeque::new(),
        }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn phase_name(&self) -> &'static str {
        self.phase.name()
    }

    /// Génération du dernier modèle publié (0 avant toute publication).
    pub fn gen(&self) -> u64 {
        self.gen
    }

    /// Des cadres sont affichés (coffre analysé à l'écran).
    pub fn showing(&self) -> bool {
        self.open().is_some()
    }

    /// Coffre affiché (phase `Open` ou `Closing`).
    pub fn open(&self) -> Option<&Open> {
        match &self.phase {
            Phase::Open(o) | Phase::Closing(o) => Some(o),
            _ => None,
        }
    }

    /// Ni en pause, ni caché.
    pub fn active(&self) -> bool {
        self.enabled && self.focus
    }

    /// Les [`TRACE_LEN`] derniers changements de phase.
    pub fn trace(&self) -> &VecDeque<Transition> {
        &self.trace
    }

    /// Applique un événement à l'heure `t` (forme en place de [`step`]).
    pub fn apply(&mut self, ev: Event, t: Secs) -> Vec<Effect> {
        let mut fx = Vec::new();
        match ev {
            Event::Enabled(on) => {
                if on == self.enabled {
                    return fx;
                }
                self.enabled = on;
                if !on {
                    self.suspend(Phase::Paused, "pause", t, &mut fx);
                } else if self.focus {
                    self.reopen("reprise", t, &mut fx);
                } else {
                    self.go(Phase::Hidden, "reprise sans le jeu", t, &mut fx);
                }
            }
            Event::Focus(on) => {
                if on == self.focus {
                    return fx;
                }
                self.focus = on;
                if !self.enabled {
                    return fx; // en pause : la pause l'emporte
                }
                if on {
                    self.reopen("retour au jeu", t, &mut fx);
                } else {
                    self.suspend(Phase::Hidden, "jeu quitté", t, &mut fx);
                }
            }
            Event::CaptureFailed(m) => {
                if self.active() && !self.broken {
                    self.broken = true;
                    fx.push(Effect::Log(format!(
                        "Capture d'écran impossible pour l'instant ({m}), nouvel essai chaque seconde…"
                    )));
                    self.gate = None;
                    self.pending = None;
                    self.close("panne de capture", t, true, &mut fx);
                }
            }
            Event::Failed(m) => {
                if self.active() {
                    fx.push(Effect::Log(format!("Erreur pendant l'analyse : {m}")));
                    self.gate = None;
                    self.pending = None;
                    self.close("erreur d'analyse", t, true, &mut fx);
                }
            }
            Event::Look(l) => {
                if self.active() {
                    if self.broken {
                        self.broken = false;
                        fx.push(Effect::Log("Capture d'écran rétablie.".into()));
                    }
                    self.look(l, t, &mut fx);
                }
            }
            Event::Analyzed(a) => {
                if self.pending == Some(a.id) {
                    self.pending = None;
                    if self.active() {
                        self.analyzed(*a, t, &mut fx);
                    }
                }
            }
        }
        fx
    }

    /// Change de phase ; trace si le nom change ; cache vidé en entrant dans Closed, Paused, Hidden.
    fn go(&mut self, to: Phase, cause: &'static str, t: Secs, fx: &mut Vec<Effect>) {
        let (from, name) = (self.phase.name(), to.name());
        if from != name {
            if self.trace.len() == TRACE_LEN {
                self.trace.pop_front();
            }
            self.trace.push_back(Transition {
                t,
                from,
                to: name,
                cause,
            });
            if matches!(to, Phase::Closed | Phase::Paused | Phase::Hidden) {
                fx.push(Effect::ClearCache);
            }
        }
        self.phase = to;
    }

    fn publish(&mut self, m: DisplayModel, fx: &mut Vec<Effect>) {
        // défilement relatif au nouveau modèle : l'ancien ne se compare plus
        self.prev_moves = None;
        fx.push(Effect::Publish(Arc::new(m)));
    }

    /// Plus rien d'affiché.
    fn publish_empty(&mut self, fx: &mut Vec<Effect>) {
        self.gen += 1;
        let m = DisplayModel::empty(self.gen);
        self.publish(m, fx);
    }

    /// Pause ou jeu quitté : effacement, détection de changement et analyse en cours oubliées.
    fn suspend(&mut self, to: Phase, cause: &'static str, t: Secs, fx: &mut Vec<Effect>) {
        let was_active = !matches!(self.phase, Phase::Paused | Phase::Hidden);
        self.gate = None;
        self.pending = None;
        self.go(to, cause, t, fx);
        if was_active {
            self.publish_empty(fx);
        }
    }

    /// Retour (pause levée, jeu revenu) : on repart de zéro, analyse forcée à la première image.
    fn reopen(&mut self, cause: &'static str, t: Secs, fx: &mut Vec<Effect>) {
        self.gate = None;
        self.pending = None;
        self.force = true;
        self.resume = true;
        self.go(Phase::Closed, cause, t, fx);
    }

    /// Coffre fermé (même à tort) : analyse suivante forcée, effacement si demandé.
    fn close(&mut self, cause: &'static str, t: Secs, publish: bool, fx: &mut Vec<Effect>) {
        self.force = true;
        self.go(Phase::Closed, cause, t, fx);
        if publish {
            self.publish_empty(fx);
        }
    }

    fn request(
        &mut self,
        grids: Vec<Grid>,
        track: bool,
        moves: Option<Vec<Option<f32>>>,
        realign: bool,
        t: Secs,
        fx: &mut Vec<Effect>,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        self.pending = Some(id);
        self.last_full = t;
        self.force = false;
        fx.push(Effect::Analyze(Request {
            id,
            grids,
            track,
            moves,
            realign,
        }));
    }

    fn look(&mut self, l: Look, t: Secs, fx: &mut Vec<Effect>) {
        let none_found = l.found.as_ref().is_none_or(|f| f.is_empty());
        let changed = gate_changed(self.gate.as_ref(), &l.gate, l.judge.is_none() && none_found);
        self.gate = Some(l.gate);
        let due = t - self.last_full >= RESCAN_S;
        // au retour, le coffre est déjà ouvert (ou fermé) : aucun fondu d'ouverture à attendre
        let resume = std::mem::take(&mut self.resume);
        match std::mem::replace(&mut self.phase, Phase::Closed) {
            Phase::Open(o) => {
                self.look_open(o, false, l.size, l.judge, l.moves, changed, due, t, fx)
            }
            Phase::Closing(o) => {
                self.look_open(o, true, l.size, l.judge, l.moves, changed, due, t, fx)
            }
            Phase::Closed => {
                let found = l.found.unwrap_or_default();
                if found.is_empty() {
                    return;
                }
                if self.settle && !resume {
                    // inventaire qui apparaît : le fondu d'ouverture change chaque image, une
                    // analyse maintenant serait inutile ; on attend une image stable
                    self.go(Phase::Opening { since: t }, "inventaire apparu", t, fx);
                } else if changed || self.force || due {
                    self.request(found, false, None, false, t, fx);
                }
            }
            Phase::Opening { since } => {
                self.phase = Phase::Opening { since };
                let found = l.found.unwrap_or_default();
                if found.is_empty() {
                    self.go(Phase::Closed, "inventaire disparu", t, fx);
                } else if !(changed && t - since < SETTLE_MAX_S) {
                    self.request(found, false, None, false, t, fx);
                }
            }
            other => self.phase = other, // Paused, Hidden : jamais ici (images ignorées)
        }
    }

    /// Image avec cadres affichés : fermeture, défilement, réanalyse.
    #[allow(clippy::too_many_arguments)]
    fn look_open(
        &mut self,
        mut o: Box<Open>,
        closing: bool,
        size: (u32, u32),
        glimpse: Option<Glimpse>,
        moves: Option<Vec<Option<f32>>>,
        changed: bool,
        due: bool,
        t: Secs,
        fx: &mut Vec<Effect>,
    ) {
        self.phase = if closing {
            Phase::Closing(o.clone())
        } else {
            Phase::Open(o.clone())
        };
        if size != o.size {
            // autre résolution : les grilles ne valent plus rien
            self.close("résolution changée", t, true, fx);
            return;
        }
        let verdict = match &glimpse {
            Some(g) => judge(g.diff, g.structure, o.cov_ref, closing),
            None => Verdict::Keep {
                refresh: false,
                force: false,
                suspect: closing,
            },
        };
        match verdict {
            Verdict::Closed => {
                let d = glimpse.map_or(0.0, |g| g.diff);
                fx.push(Effect::Log(format!("Coffre fermé (écart {d:.1}).")));
                self.close("coffre fermé", t, true, fx);
            }
            Verdict::Keep { suspect: true, .. } => {
                self.go(Phase::Closing(o), "écart suspect", t, fx);
            }
            Verdict::Keep { refresh, force, .. } => {
                if refresh {
                    if let Some(g) = glimpse {
                        for (r, th) in o.refs.iter_mut().zip(g.thumbs) {
                            r.thumb = th;
                        }
                    }
                }
                self.force |= force;
                let grids = o.grids.clone();
                self.go(Phase::Open(o), "écart résorbé", t, fx);
                let scrolling = scrolled(self.prev_moves.as_deref(), moves.as_deref());
                self.prev_moves.clone_from(&moves);
                if scrolling {
                    // positions intermédiaires : rien à reconnaître ; une analyse à l'arrêt
                    self.force |= changed || due;
                } else if changed || self.force || due {
                    self.request(grids, true, moves, due, t, fx);
                }
            }
        }
    }

    fn analyzed(&mut self, a: Analysis, t: Secs, fx: &mut Vec<Effect>) {
        if let Some(g) = &a.recheck {
            // gros changement pendant l'analyse : fermé, sauf si la grille est intacte (défilement)
            let intact = a.cov >= STRUCTURE_MIN && g.structure >= 0.5 * a.cov;
            if g.diff > 2.0 * CLOSE_DIFF && !intact {
                self.close("fermé pendant l'analyse", t, true, fx);
                return;
            }
        }
        if a.grids.is_empty() {
            let showing = self.showing();
            self.go(Phase::Closed, "plus de grille", t, fx);
            if showing {
                self.publish_empty(fx);
            }
            return;
        }
        let shown = match self.open() {
            Some(o) if a.at.model_gen == self.gen && o.size == a.size => {
                let (old, new, k) = (&o.gray, &a.gray, a.scale);
                carry_clipped(&o.shown, &a.at, a.shown, |before, now| {
                    band_unchanged(old, new, before, now, k)
                })
            }
            _ => a.shown,
        };
        let shown = Arc::new(shown);
        let open = Open {
            grids: a.grids,
            refs: a.refs,
            cov_ref: a.cov,
            gray: a.gray,
            size: a.size,
            scale: a.scale,
            panes: a.panes.clone(),
            shown: shown.clone(),
        };
        self.go(Phase::Open(Box::new(open)), "analyse", t, fx);
        self.gen += 1;
        let m = DisplayModel {
            gen: self.gen,
            shown: shown.clone(),
            panes: a.panes,
            at: a.at,
            base: Some(a.base),
        };
        self.publish(m, fx);
        fx.push(Effect::Sets(shown));
    }
}
