//! Pilote du fil d'analyse (et du rejeu) : chaque image entière passe par `glance` puis par la
//! machine à états ; une analyse demandée est faite aussitôt (rattrapée si elle panique), revérifiée
//! sur la dernière image si elle a été longue, et les événements arrivés pendant ce temps (pause,
//! focus) passent avant son résultat.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use rr_vision::{Catalog, Gray, Matcher};

use crate::consts::QUICK_CHECK_S;
use crate::machine::{Analysis, Core, Effect, Event, Glimpse, Request, Secs};
use crate::model::Shot;
use crate::observe::{analyze, glance, glimpse};
use crate::watch::{to_work_shared, Work};

/// Fonction d'analyse (par défaut [`analyze`] ; les tests la remplacent).
pub type AnalyzeFn = fn(&Request, &Work, &Shot, Option<&Gray>, &Catalog, &mut Matcher) -> Analysis;

/// Ce que le pilote demande au monde extérieur pendant une analyse.
pub trait DriverIo {
    /// Image entière la plus récente, si une nouvelle est disponible (revérification de fermeture).
    fn latest(&mut self) -> Option<Shot>;
    /// Événements arrivés entre-temps (pause, focus, panne) ; les `Look` y sont ignorés.
    fn events(&mut self) -> Vec<Event>;
    /// Heure (s).
    fn now(&self) -> Secs;
}

/// Machine à états, catalogue et reconnaissance, possédés par le fil d'analyse.
pub struct Driver {
    core: Core,
    cat: Arc<Catalog>,
    matcher: Matcher,
    analyzer: AnalyzeFn,
    analyses: u64,
}

/// Message d'une panique (`panic!("…")`), sinon texte générique.
fn panic_message(p: Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panique sans message".into())
}

impl Driver {
    /// Prépare la reconnaissance (sprites des icônes du catalogue).
    pub fn new(cat: Arc<Catalog>, settle: bool) -> rr_vision::Result<Driver> {
        let matcher = Matcher::new(&cat)?;
        Ok(Driver::with_matcher(cat, matcher, settle))
    }

    /// Pilote sur une reconnaissance déjà prête.
    pub fn with_matcher(cat: Arc<Catalog>, matcher: Matcher, settle: bool) -> Driver {
        Driver {
            core: Core::new(settle),
            cat,
            matcher,
            analyzer: analyze,
            analyses: 0,
        }
    }

    pub fn core(&self) -> &Core {
        &self.core
    }

    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.cat
    }

    pub fn matcher_mut(&mut self) -> &mut Matcher {
        &mut self.matcher
    }

    /// Remplace la fonction d'analyse (tests).
    pub fn set_analyzer(&mut self, f: AnalyzeFn) {
        self.analyzer = f;
    }

    /// Analyses lancées depuis la création.
    pub fn analyses(&self) -> u64 {
        self.analyses
    }

    /// Nouvelle image entière : mesures, machine à états, analyse si demandée. Rend les effets à
    /// appliquer (`Publish`, `Sets`, `Log`) ; jamais `Analyze` ni `ClearCache`, faits ici. En pause
    /// ou jeu caché, l'image est ignorée.
    pub fn on_shot(&mut self, shot: &Shot, io: &mut dyn DriverIo) -> Vec<Effect> {
        if !self.core.active() {
            return Vec::new();
        }
        let w = to_work_shared(&shot.img, &shot.gray);
        let look = glance(&self.core, &w, shot);
        let fx = self.core.apply(Event::Look(look), shot.t);
        self.run(fx, Some((&w, shot)), io)
    }

    /// Événement hors image (pause, focus, panne de capture) à l'heure `t`.
    pub fn on_event(&mut self, ev: Event, t: Secs) -> Vec<Effect> {
        let fx = self.core.apply(ev, t);
        self.run(fx, None, &mut NoIo(t))
    }

    /// Exécute les effets internes dans l'ordre ; rend les autres.
    fn run(
        &mut self,
        fx: Vec<Effect>,
        ctx: Option<(&Work, &Shot)>,
        io: &mut dyn DriverIo,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        let mut queue: VecDeque<Effect> = fx.into();
        while let Some(e) = queue.pop_front() {
            match e {
                Effect::ClearCache => self.matcher.forget_places(),
                Effect::Analyze(req) => {
                    // seule une image demande une analyse ; jamais un événement seul
                    let Some((w, shot)) = ctx else { continue };
                    let more = self.analyze(&req, w, shot, io);
                    for e in more.into_iter().rev() {
                        queue.push_front(e);
                    }
                }
                other => out.push(other),
            }
        }
        out
    }

    /// Analyse (rattrapée si elle panique), revérification, événements arrivés, puis résultat.
    fn analyze(
        &mut self,
        req: &Request,
        w: &Work,
        shot: &Shot,
        io: &mut dyn DriverIo,
    ) -> Vec<Effect> {
        self.analyses += 1;
        let t0 = io.now();
        let prev = self.core.open().map(|o| o.gray.clone());
        let (f, cat) = (self.analyzer, self.cat.clone());
        let matcher = &mut self.matcher;
        let res = catch_unwind(AssertUnwindSafe(|| {
            f(req, w, shot, prev.as_deref(), &cat, matcher)
        }));
        let mut fx = Vec::new();
        match res {
            Ok(mut a) => {
                if io.now() - t0 >= QUICK_CHECK_S {
                    // analyse longue : le coffre a-t-il été fermé entre-temps ?
                    if let Some(late) = io.latest() {
                        a.recheck = Some(if (late.img.w, late.img.h) == a.size {
                            glimpse(&to_work_shared(&late.img, &late.gray), &a.refs, &a.grids)
                        } else {
                            // autre résolution : résultat à l'ancienne échelle, jeté
                            Glimpse {
                                diff: f32::INFINITY,
                                structure: 0.0,
                                thumbs: Vec::new(),
                            }
                        });
                    }
                }
                self.apply_arrived(io, &mut fx);
                fx.extend(self.core.apply(Event::Analyzed(Box::new(a)), io.now()));
            }
            Err(p) => {
                self.matcher.clear_cache();
                self.apply_arrived(io, &mut fx);
                fx.extend(self.core.apply(Event::Failed(panic_message(p)), io.now()));
            }
        }
        fx
    }

    /// Pause, focus ou panne arrivés pendant l'analyse : appliqués avant son résultat, même si elle
    /// a paniqué (les `Look` sont ignorés).
    fn apply_arrived(&mut self, io: &mut dyn DriverIo, fx: &mut Vec<Effect>) {
        for ev in io.events() {
            if !matches!(ev, Event::Look(_)) {
                fx.extend(self.core.apply(ev, io.now()));
            }
        }
    }
}

/// Aucune entrée-sortie (événements hors image) : heure fixe.
struct NoIo(Secs);

impl DriverIo for NoIo {
    fn latest(&mut self) -> Option<Shot> {
        None
    }
    fn events(&mut self) -> Vec<Event> {
        Vec::new()
    }
    fn now(&self) -> Secs {
        self.0
    }
}
