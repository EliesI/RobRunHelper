//! Rejeu de séquences à horloge simulée (spec §7) : images et événements datés passent par le
//! pilote et par le suivi du défilement, comme dans l'appli (fil d'analyse et fil de capture réunis
//! en un seul, sans attente). Sert aux tests de la machine à états et au rejeu d'enregistrements.

use std::sync::Arc;

use rr_vision::{Bgr, Catalog};

use crate::annotate::Shown;
use crate::driver::{Driver, DriverIo};
use crate::follow::Follower;
use crate::machine::{Effect, Event, Secs};
use crate::model::Shot;

/// Contenu d'un pas : une image entière de l'écran ou un événement (pause, focus, panne).
#[derive(Debug, Clone)]
pub enum StepKind {
    Image(Arc<Bgr>),
    Event(Event),
}

/// Un pas daté de la séquence.
#[derive(Debug, Clone)]
pub struct Step {
    pub t: Secs,
    pub kind: StepKind,
}

/// Ce qui s'est passé à un pas.
#[derive(Debug, Clone, PartialEq)]
pub struct TraceLine {
    pub t: Secs,
    /// Phase après le pas.
    pub phase: &'static str,
    /// Dernier modèle publié pendant le pas : (génération, nombre de cadres).
    pub published: Option<(u64, usize)>,
    /// Une analyse a été lancée pendant le pas.
    pub analyzed: bool,
    /// Lignes du journal.
    pub logs: Vec<String>,
}

/// Horloge simulée, sans nouvelle image ni événement pendant une analyse.
struct ReplayIo(Secs);

impl DriverIo for ReplayIo {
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

/// Le pilote et le suivi du défilement, nourris pas à pas.
pub struct Session {
    driver: Driver,
    follower: Follower,
    next_id: u64,
    shown: Arc<Shown>,
}

impl Session {
    /// Session neuve (prépare la reconnaissance). `settle` : attente du fondu d'ouverture.
    pub fn new(cat: Arc<Catalog>, settle: bool) -> rr_vision::Result<Session> {
        Ok(Session::with_driver(Driver::new(cat, settle)?))
    }

    /// Session sur un pilote déjà prêt.
    pub fn with_driver(driver: Driver) -> Session {
        Session {
            driver,
            follower: Follower::new(),
            next_id: 0,
            shown: Arc::new(Shown::empty()),
        }
    }

    pub fn driver(&self) -> &Driver {
        &self.driver
    }

    pub fn driver_mut(&mut self) -> &mut Driver {
        &mut self.driver
    }

    pub fn follower(&self) -> &Follower {
        &self.follower
    }

    /// Joue un pas : une image est d'abord observée par le suivi (comme par le fil de capture),
    /// puis passée au pilote avec son instantané ; chaque modèle publié est remis au suivi.
    pub fn feed(&mut self, step: &Step) -> TraceLine {
        let before = self.driver.analyses();
        let fx = match &step.kind {
            StepKind::Image(img) => {
                let gray = Arc::new(img.to_gray());
                self.follower.observe(&gray, (0, 0));
                self.next_id += 1;
                let shot = Shot {
                    id: self.next_id,
                    t: step.t,
                    img: img.clone(),
                    gray,
                    scroll: self.follower.snapshot(),
                };
                self.driver.on_shot(&shot, &mut ReplayIo(step.t))
            }
            StepKind::Event(ev) => self.driver.on_event(ev.clone(), step.t),
        };
        let mut line = TraceLine {
            t: step.t,
            phase: "",
            published: None,
            analyzed: self.driver.analyses() > before,
            logs: Vec::new(),
        };
        for e in fx {
            match e {
                Effect::Publish(m) => {
                    self.follower.set_model(&m);
                    line.published = Some((m.gen, m.shown.annotations.len()));
                }
                Effect::Log(l) => line.logs.push(l),
                _ => {}
            }
        }
        line.phase = self.driver.core().phase_name();
        line
    }

    /// Ce que l'overlay montrerait maintenant : cadres du dernier modèle, décalés du défilement
    /// suivi et coupés à leur fenêtre (`Follower::compose`).
    pub fn displayed(&mut self) -> Arc<Shown> {
        if let Some((_, s)) = self.follower.compose() {
            self.shown = s;
        }
        self.shown.clone()
    }
}

/// Rejoue une séquence entière et rend une ligne par pas.
pub fn replay(
    cat: Arc<Catalog>,
    settle: bool,
    steps: &[Step],
) -> rr_vision::Result<Vec<TraceLine>> {
    let mut s = Session::new(cat, settle)?;
    Ok(steps.iter().map(|st| s.feed(st)).collect())
}
