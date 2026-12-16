//! Fil d'analyse (portage de `app.Worker.run`) : seul propriétaire du `Driver` (machine à états,
//! catalogue, reconnaissance). Il demande les images entières au fil de capture, les passe au
//! pilote, publie les modèles d'affichage (vers le fil de capture, qui les suit au défilement),
//! le résultat de l'onglet Sets et le journal ; il fait aussi les signalements F8 et l'aperçu.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use rr_core::consts::{
    CAPTURE_RETRY_S, GRAB_TIMEOUT_S, OPEN_CHECK_S, PAUSED_WAIT_S, PREVIEW_EVERY_S,
    SCAN_INTERVAL_MS,
};
use rr_core::driver::{Driver, DriverIo};
use rr_core::follow::shift_shown;
use rr_core::machine::{Effect, Event, Secs};
use rr_core::model::{DisplayModel, Pane, Shot};
use rr_core::preview::PreviewTap;
use rr_core::report::save_report;
use rr_vision::Catalog;

use crate::msg::{CapMsg, CaptureClient, Clock, Ctl, DispMsg, UiMsg, UiTx};
use crate::perf::{PerfTx, PHASE};

/// Ce dont le fil d'analyse a besoin.
pub struct AnalysisCtx {
    pub cat: Arc<Catalog>,
    /// Dossier des signalements F8 (`captures/` à côté de l'exe).
    pub captures_dir: PathBuf,
    pub ctl: Receiver<Ctl>,
    /// Demandes d'images entières au fil de capture.
    pub cap: CaptureClient,
    /// Modèles publiés, vers le fil de capture.
    pub cap_tx: Sender<CapMsg>,
    /// Fil d'affichage (même canal que le fil de capture) : les modèles vides y vont aussi
    /// directement, pour effacer les cadres même si la capture est bloquée.
    pub disp: Sender<DispMsg>,
    pub ui: UiTx,
    pub clock: Clock,
    /// Horodatage des fichiers de signalement (« AAAAMMJJ-HHMMSS »).
    pub stamp: Arc<dyn Fn() -> String + Send + Sync>,
    pub perf: PerfTx,
}

/// Messages reçus qui ne sont pas des événements de la machine, et événements en attente.
struct Inbox {
    events: Vec<Event>,
    report: bool,
    quit: bool,
    /// Prochaine capture à demander « fraîche » (reprise après pause, Alt-Tab ou panne).
    fresh: bool,
    tap: PreviewTap,
}

impl Inbox {
    fn take(&mut self, m: Ctl) {
        match m {
            Ctl::Enabled(on) => {
                self.fresh |= on;
                self.events.push(Event::Enabled(on));
            }
            Ctl::Focus(on) => {
                self.fresh |= on;
                self.events.push(Event::Focus(on));
            }
            Ctl::Report => self.report = true,
            Ctl::Preview(on) => self.tap.wanted = on,
            Ctl::Quit => self.quit = true,
        }
    }

    /// Lit les messages en attente sans bloquer ; vrai si le canal est fermé.
    fn drain(&mut self, rx: &Receiver<Ctl>) -> bool {
        loop {
            match rx.try_recv() {
                Ok(m) => self.take(m),
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => return true,
            }
        }
    }
}

/// Entrées-sorties du pilote pendant une analyse : dernière image, messages arrivés entre-temps.
struct ThreadIo<'a> {
    rx: &'a Receiver<Ctl>,
    cap: &'a CaptureClient,
    inbox: &'a mut Inbox,
    clock: &'a Clock,
}

impl DriverIo for ThreadIo<'_> {
    fn latest(&mut self) -> Option<Shot> {
        self.cap.full(GRAB_TIMEOUT_S).ok()
    }

    fn events(&mut self) -> Vec<Event> {
        if self.inbox.drain(self.rx) {
            self.inbox.quit = true;
        }
        std::mem::take(&mut self.inbox.events)
    }

    fn now(&self) -> Secs {
        (self.clock)()
    }
}

/// Le fil, avec son pilote et le dernier modèle publié.
struct Worker {
    ctx: AnalysisCtx,
    driver: Driver,
    model: Arc<DisplayModel>,
    inbox: Inbox,
}

impl Worker {
    /// Applique les effets rendus par le pilote ; vrai si un modèle a été publié.
    fn apply(&mut self, fx: Vec<Effect>) -> bool {
        let mut published = false;
        for e in fx {
            match e {
                Effect::Publish(m) => {
                    self.model = m.clone();
                    if m.shown.annotations.is_empty() {
                        // rien à suivre : effacement immédiat, sans dépendre du fil de capture
                        let _ = self.ctx.disp.send(DispMsg::Paint {
                            gen: m.gen,
                            shown: m.shown.clone(),
                            captured_at: (self.ctx.clock)(),
                        });
                    }
                    let _ = self.ctx.cap_tx.send(CapMsg::Model(m));
                    published = true;
                }
                Effect::Sets(s) => self.ctx.ui.send(UiMsg::Sets(s)),
                Effect::Log(l) => self.ctx.ui.log(l),
                // faits par le pilote lui-même
                Effect::Analyze(_) | Effect::ClearCache => {}
            }
        }
        published
    }

    /// Événements reçus (pause, focus) appliqués à la machine.
    fn apply_events(&mut self) {
        for ev in std::mem::take(&mut self.inbox.events) {
            let fx = self.driver.on_event(ev, (self.ctx.clock)());
            self.apply(fx);
        }
    }

    /// Signalement F8 sur l'image `shot` (PNG, JSON de détection et trace de la machine).
    fn report(&mut self, shot: &Shot) {
        let trace: Vec<String> = self
            .driver
            .core()
            .trace()
            .iter()
            .map(|t| t.to_string())
            .collect();
        let cat = self.ctx.cat.clone();
        let stamp = (self.ctx.stamp)();
        let res = save_report(
            &shot.img,
            &cat,
            self.driver.matcher_mut(),
            &self.ctx.captures_dir,
            &stamp,
            &trace,
        );
        match res {
            Ok((png, _)) => self
                .ctx
                .ui
                .log(format!("Signalement enregistré : {}", png.display())),
            Err(e) => self.ctx.ui.log(format!("Signalement impossible : {e}")),
        }
    }

    /// Aperçu : l'image et les cadres affichés pour elle (modèle décalé de son défilement).
    fn preview(&mut self, shot: &Shot, new_model: bool) {
        if !self.inbox.tap.wanted {
            return;
        }
        let m = &self.model;
        let shown = if !new_model && shot.scroll.model_gen == m.gen && !m.panes.is_empty() {
            let offsets: Vec<(Pane, Option<i32>)> = m
                .panes
                .iter()
                .map(|p| {
                    let d = shot.scroll.move_of(p);
                    (*p, d.map(|d| d.round_ties_even() as i32))
                })
                .collect();
            Arc::new(shift_shown(&m.shown, &offsets))
        } else {
            m.shown.clone()
        };
        if let Some(img) = self
            .inbox
            .tap
            .offer(&shot.img, &shown.annotations, shot.t, new_model)
        {
            self.ctx.ui.send(UiMsg::Preview(img));
        }
    }

    /// [`Self::on_shot`] protégé : une panique (hors de l'analyse, que le pilote protège déjà)
    /// est journalisée par la machine, qui efface les cadres ; le fil continue (comme le Python).
    fn on_shot_safe(&mut self, shot: &Shot) {
        if let Err(p) = catch_unwind(AssertUnwindSafe(|| self.on_shot(shot))) {
            let msg = crate::startup::payload_text(p.as_ref()).to_string();
            self.driver.matcher_mut().clear_cache();
            let fx = self.driver.on_event(Event::Failed(msg), (self.ctx.clock)());
            self.apply(fx);
            self.inbox.fresh = true;
        }
    }

    /// Une image entière : signalement, machine à états (et analyse), aperçu.
    fn on_shot(&mut self, shot: &Shot) {
        if std::mem::take(&mut self.inbox.report) {
            self.report(shot);
        }
        let mut new_model = false;
        if self.driver.core().active() {
            let was_showing = self.driver.core().showing();
            let before = self.driver.analyses();
            let t0 = Instant::now();
            let fx = {
                let mut io = ThreadIo {
                    rx: &self.ctx.ctl,
                    cap: &self.ctx.cap,
                    inbox: &mut self.inbox,
                    clock: &self.ctx.clock,
                };
                self.driver.on_shot(shot, &mut io)
            };
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            let name = if self.driver.analyses() == before {
                "glance"
            } else if was_showing {
                "analyse.suivante"
            } else {
                "analyse.premiere"
            };
            self.ctx.perf.record(name, ms);
            new_model = self.apply(fx);
        }
        let showing = self.driver.core().showing();
        self.ctx.perf.record(PHASE, if showing { 1.0 } else { 0.0 });
        self.preview(shot, new_model);
    }
}

/// Boucle du fil d'analyse, jusqu'à `Ctl::Quit` (ou la fermeture du canal).
pub fn run(ctx: AnalysisCtx) {
    let driver = match Driver::new(ctx.cat.clone(), true) {
        Ok(d) => d,
        Err(e) => {
            ctx.ui.log(format!(
                "Overlay arrêté : impossible de charger les icônes ({e})."
            ));
            // plus rien à faire qu'attendre la fermeture
            while !matches!(ctx.ctl.recv(), Ok(Ctl::Quit) | Err(_)) {}
            return;
        }
    };
    let mut w = Worker {
        driver,
        model: Arc::new(DisplayModel::empty(0)),
        inbox: Inbox {
            events: Vec::new(),
            report: false,
            quit: false,
            fresh: true,
            tap: PreviewTap::new(PREVIEW_EVERY_S),
        },
        ctx,
    };
    let scan_s = SCAN_INTERVAL_MS as f64 / 1000.0;
    let mut next = f64::NEG_INFINITY;
    loop {
        if w.inbox.drain(&w.ctx.ctl) {
            return;
        }
        w.apply_events();
        if w.inbox.quit {
            return;
        }
        let idle = !w.driver.core().active() && !w.inbox.report;
        let now = (w.ctx.clock)();
        if idle || now < next {
            // en pause (F8 reste réactif) ou avant la prochaine image : attente d'un message
            let wait = if idle { PAUSED_WAIT_S } else { next - now };
            match w
                .ctx
                .ctl
                .recv_timeout(Duration::from_secs_f64(wait.clamp(0.0, 1.0)))
            {
                Ok(m) => w.inbox.take(m),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            continue;
        }
        let t0 = (w.ctx.clock)();
        let fresh = std::mem::take(&mut w.inbox.fresh);
        match w.ctx.cap.request(GRAB_TIMEOUT_S, fresh) {
            Err(e) => {
                let fx = w
                    .driver
                    .on_event(Event::CaptureFailed(e.0), (w.ctx.clock)());
                w.apply(fx);
                w.inbox.fresh = true;
                next = (w.ctx.clock)() + CAPTURE_RETRY_S;
            }
            Ok(shot) => {
                w.on_shot_safe(&shot);
                next = t0
                    + if w.driver.core().showing() {
                        OPEN_CHECK_S
                    } else {
                        scan_s
                    };
            }
        }
    }
}
