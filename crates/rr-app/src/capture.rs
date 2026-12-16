//! Fil de capture (portage de `follow.FrameSource`) : seul fil qui capture l'écran. Une demande
//! d'image entière du fil d'analyse passe en premier ; entre deux, il capture la seule zone des
//! grilles affichées, aussi vite que l'écran change, et suit leur défilement (`Follower`, dont il
//! est le seul propriétaire). Chaque changement des cadres à l'écran part vers le fil d'affichage.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rr_core::consts::MIN_PERIOD_S;
use rr_core::follow::Follower;
use rr_core::model::Shot;
use rr_vision::Bgr;
use rr_win::capture::{clamp_region, CaptureError, Grabber};

use crate::msg::{CapMsg, Clock, DispMsg, FullReply};
use crate::perf::PerfTx;

/// Attente d'une image nouvelle pour une région (ms) : borne aussi le délai de réaction aux messages.
pub const REGION_WAIT_MS: u32 = 8;
/// Captures de suivi par seconde pendant un défilement (et juste après un nouveau modèle).
pub const TRACK_ACTIVE_HZ: f64 = 60.0;
/// Captures de suivi par seconde quand rien ne bouge : chaque capture coûte au jeu (copie GPU).
pub const TRACK_IDLE_HZ: f64 = 12.0;
/// Durée (s) de la cadence vive après le dernier mouvement vu.
pub const TRACK_ACTIVE_S: f64 = 0.6;
/// Sans rien à suivre ni à servir : attente d'un message (s).
pub const IDLE_WAIT_S: f64 = 0.05;
/// Pause après une panne de capture (s).
pub const ERROR_PAUSE_S: f64 = 0.05;
/// Demande « fraîche » : attente au plus de cette durée d'une image produite après elle (ms).
pub const FRESH_WAIT_MS: u32 = 100;
/// Image entière toute noire (duplication neuve) : nouvelles tentatives au plus, une image
/// nouvelle attendue avant chacune.
pub const BLACK_RETRIES: usize = 3;

/// Tout est-il noir (aucun octet non nul) ? Une vraie image de jeu ne l'est jamais : c'est la
/// première image d'une duplication DXGI neuve, avant que l'écran n'y soit copié.
fn all_black(img: &Bgr) -> bool {
    img.data.iter().all(|&b| b == 0)
}

struct Source {
    grabber: Box<dyn Grabber>,
    follower: Follower,
    disp: Sender<DispMsg>,
    clock: Clock,
    perf: PerfTx,
    next_id: u64,
    /// Fin de la dernière capture (cadence des grabbers non cadencés).
    last: Option<Instant>,
    /// Prochaine capture de suivi permise.
    next_track: Instant,
    /// Cadence vive jusqu'à cet instant (défilement récent, modèle neuf).
    active_until: Instant,
}

impl Source {
    /// Respecte `MIN_PERIOD_S` entre deux captures si le grabber ne s'en charge pas.
    fn pace(&mut self) {
        if self.grabber.paced() {
            return;
        }
        if let Some(last) = self.last {
            let rest = Duration::from_secs_f64(MIN_PERIOD_S).saturating_sub(last.elapsed());
            if !rest.is_zero() {
                std::thread::sleep(rest);
            }
        }
    }

    /// Cadres décalés du défilement, s'ils ont changé, vers l'affichage.
    fn paint(&mut self, captured_at: f64) {
        if let Some((gen, shown)) = self.follower.compose() {
            let _ = self.disp.send(DispMsg::Paint {
                gen,
                shown,
                captured_at,
            });
        }
    }

    /// Attend au plus `ms` une image nouvelle (région d'un pixel, lue puis jetée).
    fn wait_new(&mut self, ms: u32) -> Result<(), CaptureError> {
        self.grabber.grab_region([0, 0, 1, 1], ms).map(|_| ())
    }

    /// Image entière : une panne est réessayée une fois (le grabber se recrée), une image toute
    /// noire jusqu'à [`BLACK_RETRIES`] fois après une image nouvelle.
    fn grab_full(&mut self, fresh: bool) -> Result<Bgr, CaptureError> {
        if fresh {
            // une panne ici se reverra (et sera réessayée) à la capture entière
            let _ = self.wait_new(FRESH_WAIT_MS);
        }
        let img = match self.grabber.grab() {
            Ok(img) => img,
            Err(_) => self.grabber.grab()?,
        };
        let mut img = img;
        for _ in 0..BLACK_RETRIES {
            if !all_black(&img) {
                break;
            }
            let _ = self.wait_new(FRESH_WAIT_MS);
            img = self.grabber.grab()?;
        }
        Ok(img)
    }

    /// Sert les demandes d'image entière en attente (toutes avec la même image).
    fn serve(&mut self, wants: Vec<(FullReply, bool)>) {
        self.pace();
        let fresh = wants.iter().any(|(_, f)| *f);
        let t = (self.clock)();
        let t0 = Instant::now();
        let res = self.grab_full(fresh);
        self.last = Some(Instant::now());
        let res = res.map(|img| {
            self.perf
                .record("capture.entiere", t0.elapsed().as_secs_f32() * 1000.0);
            let gray = Arc::new(img.to_gray());
            let t1 = Instant::now();
            self.follower.observe(&gray, (0, 0));
            self.perf
                .record("suivi.observe", t1.elapsed().as_secs_f32() * 1000.0);
            self.next_id += 1;
            Shot {
                id: self.next_id,
                t,
                img: Arc::new(img),
                gray,
                scroll: self.follower.snapshot(),
            }
        });
        let failed = res.is_err();
        for (reply, _) in wants {
            let _ = reply.send(res.clone());
        }
        if failed {
            std::thread::sleep(Duration::from_secs_f64(ERROR_PAUSE_S));
        } else {
            self.paint(t);
        }
    }

    /// Une capture de la zone des grilles affichées, si elle a changé.
    fn track(&mut self, r: [i32; 4]) {
        let Some(r) = clamp_region(r, self.grabber.size()) else {
            // fenêtres hors de l'écran : rien à suivre, on attend un message
            std::thread::sleep(Duration::from_millis(REGION_WAIT_MS as u64));
            return;
        };
        self.pace();
        let t = (self.clock)();
        let t0 = Instant::now();
        let res = self.grabber.grab_region(r, REGION_WAIT_MS);
        let now = Instant::now();
        self.last = Some(now);
        match res {
            Ok(Some(g)) => {
                self.perf
                    .record("capture.region", t0.elapsed().as_secs_f32() * 1000.0);
                let t1 = Instant::now();
                let before = self.follower.snapshot();
                self.follower.observe(&g, (r[0], r[1]));
                if self.follower.snapshot() != before {
                    self.active_until = now + Duration::from_secs_f64(TRACK_ACTIVE_S);
                }
                let hz = if now < self.active_until {
                    TRACK_ACTIVE_HZ
                } else {
                    TRACK_IDLE_HZ
                };
                self.next_track = t0 + Duration::from_secs_f64(1.0 / hz);
                self.perf
                    .record("suivi.observe", t1.elapsed().as_secs_f32() * 1000.0);
                self.paint(t);
            }
            Ok(None) => {}
            Err(_) => std::thread::sleep(Duration::from_secs_f64(ERROR_PAUSE_S)),
        }
    }
}

/// Boucle du fil de capture, jusqu'à `CapMsg::Quit` (ou la fermeture du canal). Aucune panique ne
/// sort de la boucle : une capture qui panique vaut une panne.
pub fn run(
    grabber: Box<dyn Grabber>,
    rx: Receiver<CapMsg>,
    disp: Sender<DispMsg>,
    clock: Clock,
    perf: PerfTx,
) {
    let mut src = Source {
        grabber,
        follower: Follower::new(),
        disp,
        clock,
        perf,
        next_id: 0,
        last: None,
        next_track: Instant::now(),
        active_until: Instant::now(),
    };
    let mut wants: Vec<(FullReply, bool)> = Vec::new();
    loop {
        // messages en attente, sans bloquer
        loop {
            match rx.try_recv() {
                Ok(m) => {
                    if !handle(&mut src, m, &mut wants) {
                        return;
                    }
                }
                Err(crossbeam_channel::TryRecvError::Empty) => break,
                Err(crossbeam_channel::TryRecvError::Disconnected) => return,
            }
        }
        if !wants.is_empty() {
            let w = std::mem::take(&mut wants);
            let replies: Vec<FullReply> = w.iter().map(|(r, _)| r.clone()).collect();
            if catch_unwind(AssertUnwindSafe(|| src.serve(w))).is_err() {
                for r in replies {
                    let _ = r.send(Err(CaptureError("erreur interne de capture".into())));
                }
                std::thread::sleep(Duration::from_secs_f64(ERROR_PAUSE_S));
            }
            continue;
        }
        if let Some(r) = src.follower.region() {
            let wait = src.next_track.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                // cadence du suivi : on attend en restant à l'écoute des demandes
                match rx.recv_timeout(wait) {
                    Ok(m) => {
                        if !handle(&mut src, m, &mut wants) {
                            return;
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                continue;
            }
            if catch_unwind(AssertUnwindSafe(|| src.track(r))).is_err() {
                std::thread::sleep(Duration::from_secs_f64(ERROR_PAUSE_S));
            }
            continue;
        }
        match rx.recv_timeout(Duration::from_secs_f64(IDLE_WAIT_S)) {
            Ok(m) => {
                if !handle(&mut src, m, &mut wants) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// Un message ; faux s'il faut s'arrêter.
fn handle(src: &mut Source, m: CapMsg, wants: &mut Vec<(FullReply, bool)>) -> bool {
    match m {
        CapMsg::Full { reply, fresh } => wants.push((reply, fresh)),
        CapMsg::Model(m) => {
            src.follower.set_model(&m);
            src.active_until = Instant::now() + Duration::from_secs_f64(TRACK_ACTIVE_S);
            let t = (src.clock)();
            src.paint(t);
        }
        CapMsg::Quit => return false,
    }
    true
}
