//! Fil d'affichage de l'overlay (portage de `overlay.OverlayWindow`) : seul propriétaire de la
//! fenêtre (non `Send` sous Windows : créée ici), du tampon et des icônes. Il dessine les cadres
//! reçus du fil de capture, suit le premier plan (overlay caché hors du jeu) et n'affiche jamais une
//! fenêtre qui n'est pas exclue des captures.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use rr_core::annotate::Shown;
use rr_core::consts::FOCUS_POLL_MS;
use rr_core::scene::{scene, ViewOpts, ICON_PX};
use rr_vision::Catalog;
use rr_win::paint::{Fonts, IconCache, Painter};
use rr_win::surface::{exclusion_message, exclusion_supported, Surface};

use crate::msg::{Clock, Ctl, DispMsg, UiMsg, UiTx};
use crate::perf::PerfTx;

/// Crée la fenêtre de l'overlay (dans le fil d'affichage).
pub type SurfaceFactory = Box<dyn FnOnce() -> Result<Box<dyn Surface>, String> + Send>;

/// Ce dont le fil d'affichage a besoin.
pub struct DisplayCtx {
    pub surface: SurfaceFactory,
    pub painter: Painter,
    pub fonts: Fonts,
    /// Icônes du panneau ; recréées à `round(24·s)` si l'échelle de la fenêtre diffère.
    pub icons: IconCache,
    pub cat: Arc<Catalog>,
    /// Taille de l'écran (px physiques).
    pub screen: (i32, i32),
    /// Échelle DPI, si la fenêtre ne la donne pas.
    pub dpi_scale: f32,
    pub opts: ViewOpts,
    pub rx: Receiver<DispMsg>,
    pub ctl: Sender<Ctl>,
    pub ui: UiTx,
    /// Le jeu est-il au premier plan ?
    pub focus: Box<dyn FnMut() -> bool + Send>,
    pub clock: Clock,
    pub perf: PerfTx,
}

/// Messages d'icônes illisibles écrits au journal, au plus.
const ICON_WARNINGS: usize = 5;

/// Message pour l'utilisateur quand la fenêtre n'est pas exclue des captures.
pub fn exclusion_warning(err: Option<(u32, u32)>) -> String {
    match err {
        Some((code, build)) if !exclusion_supported(build) => exclusion_message(code, build),
        Some((code, build)) => format!(
            "Attention : exclusion des captures refusée par Windows (erreur {code}, Windows build \
             {build}). Les cadres ne seront pas affichés (ils seraient visibles dans OBS)."
        ),
        None => "Attention : exclusion des captures refusée par Windows. Les cadres ne seront pas \
                 affichés (ils seraient visibles dans OBS)."
            .to_string(),
    }
}

fn log_warnings(ui: &UiTx, icons: &mut IconCache) {
    let w = icons.take_warnings();
    for l in w.iter().take(ICON_WARNINGS) {
        ui.log(l.clone());
    }
    if w.len() > ICON_WARNINGS {
        ui.log(format!("… et {} autres icônes illisibles.", w.len() - ICON_WARNINGS));
    }
}

struct View {
    surface: Box<dyn Surface>,
    painter: Painter,
    fonts: Fonts,
    icons: IconCache,
    cat: Arc<Catalog>,
    screen: (i32, i32),
    scale: f32,
    opts: ViewOpts,
    content: Arc<Shown>,
    gen: u64,
    captured_at: Option<f64>,
    ui: UiTx,
    clock: Clock,
    perf: PerfTx,
    /// Dernière erreur d'envoi écrite au journal (une seule fois par message différent).
    last_error: Option<String>,
}

impl View {
    /// Un message ; faux s'il faut s'arrêter, sinon vrai si l'affichage a changé.
    fn handle(&mut self, m: DispMsg) -> Option<bool> {
        Some(match m {
            DispMsg::Paint {
                gen,
                shown,
                captured_at,
            } => {
                if gen < self.gen {
                    false // message d'une génération plus ancienne : jeté
                } else {
                    self.gen = gen;
                    self.content = shown;
                    self.captured_at = Some(captured_at);
                    true
                }
            }
            DispMsg::Enabled(on) => {
                if !on {
                    // à la reprise, rien d'ancien ne revient avant la prochaine analyse
                    self.content = Arc::new(Shown::empty());
                }
                let changed = on != self.opts.enabled;
                self.opts.enabled = on;
                changed || !on
            }
            DispMsg::Panel(on) => std::mem::replace(&mut self.opts.show_panel, on) != on,
            DispMsg::Inverse(on) => std::mem::replace(&mut self.opts.inverse, on) != on,
            DispMsg::Style(st) => std::mem::replace(&mut self.opts.style, st) != st,
            DispMsg::Quit => return None,
        })
    }

    /// Redessine et envoie la zone changée (rien si la scène est identique).
    fn redraw(&mut self) {
        let t0 = Instant::now();
        let prims = scene(
            &self.content,
            &self.opts,
            self.screen,
            self.scale,
            &self.cat,
        );
        let dirty = self
            .painter
            .update(&prims, &self.fonts, &mut self.icons, &self.cat);
        log_warnings(&self.ui, &mut self.icons);
        let Some(d) = dirty else { return };
        self.perf
            .record("affichage.dessin", t0.elapsed().as_secs_f32() * 1000.0);
        let t1 = Instant::now();
        // en échec, le Painter garde la zone : elle repartira au prochain changement
        let res = self.surface.present(&self.painter, d);
        for n in self.surface.take_notes() {
            self.ui.log(n);
        }
        if let Err(e) = &res {
            if self.last_error.as_ref() != Some(e) {
                self.ui.log(format!("Affichage des cadres impossible : {e}"));
                self.last_error = Some(e.clone());
            }
        }
        if res.is_ok() {
            self.painter.presented();
            self.perf
                .record("affichage.present", t1.elapsed().as_secs_f32() * 1000.0);
            if let Some(t) = self.captured_at.take() {
                self.perf
                    .record("latence.suivi", (((self.clock)() - t) * 1000.0) as f32);
            }
        }
    }
}

/// Boucle du fil d'affichage, jusqu'à `DispMsg::Quit` (ou la fermeture du canal).
pub fn run(ctx: DisplayCtx) {
    let DisplayCtx {
        surface,
        painter,
        fonts,
        mut icons,
        cat,
        screen,
        dpi_scale,
        opts,
        rx,
        ctl,
        ui,
        mut focus,
        clock,
        perf,
    } = ctx;
    let surface = match surface() {
        Ok(s) => s,
        Err(e) => {
            ui.log(format!(
                "Overlay impossible à créer ({e}) : les cadres ne seront pas affichés."
            ));
            ui.send(UiMsg::Excluded(false));
            while !matches!(rx.recv(), Ok(DispMsg::Quit) | Err(_)) {}
            return;
        }
    };
    let excluded = surface.excluded();
    if excluded {
        ui.log("Overlay exclu des captures (invisible dans OBS).");
    } else {
        ui.log(exclusion_warning(surface.exclusion_error()));
        ui.send(UiMsg::Excluded(false));
    }
    let scale = surface.dpi_scale().unwrap_or(dpi_scale);
    let px = (ICON_PX * scale).round().max(1.0) as u32;
    if icons.px() != px {
        icons = IconCache::new(px);
    }
    // icônes du panneau décodées d'avance, une à la fois quand aucun message n'attend : sinon le
    // premier panneau attendrait leur décodage (jusqu'à une seconde)
    let mut preload: VecDeque<String> = cat
        .collections()
        .iter()
        .flat_map(|s| s.items.iter().cloned())
        .collect();

    let mut v = View {
        surface,
        painter,
        fonts,
        icons,
        cat,
        screen,
        scale,
        opts,
        content: Arc::new(Shown::empty()),
        gen: 0,
        captured_at: None,
        ui,
        clock,
        perf,
        last_error: None,
    };
    let poll = Duration::from_millis(FOCUS_POLL_MS);
    let mut next_focus = Instant::now();
    let mut in_front: Option<bool> = None;
    loop {
        v.surface.pump();
        let now = Instant::now();
        if now >= next_focus {
            next_focus = now + poll;
            let f = focus();
            if in_front != Some(f) {
                in_front = Some(f);
                v.surface.show(f && excluded);
                let _ = ctl.send(Ctl::Focus(f));
            }
        }
        let m = if let Some(id) = preload.front().cloned() {
            match rx.try_recv() {
                Ok(m) => m,
                Err(TryRecvError::Empty) => {
                    preload.pop_front();
                    v.icons.get(&v.cat, &id);
                    if preload.is_empty() {
                        log_warnings(&v.ui, &mut v.icons);
                    }
                    continue;
                }
                Err(TryRecvError::Disconnected) => break,
            }
        } else {
            match rx.recv_timeout(next_focus.saturating_duration_since(Instant::now())) {
                Ok(m) => m,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        };
        // le message reçu et tous ceux en attente, puis un seul dessin
        let mut changed = false;
        for m in std::iter::once(m).chain(rx.try_iter()) {
            match v.handle(m) {
                Some(c) => changed |= c,
                None => {
                    v.surface.show(false);
                    return;
                }
            }
        }
        if changed {
            v.redraw();
        }
    }
    v.surface.show(false);
}
