//! Cycle de vie des fils : `capture`, `analyse`, `affichage` et `touches`, reliés par des canaux ;
//! l'interface leur parle par le [`Hub`].

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Sender};
use rr_core::keys::Control;
use rr_core::paths::Dirs;
use rr_core::scene::{ViewOpts, ICON_PX};
use rr_core::settings::{vk_of, Settings};
use rr_vision::Catalog;
use rr_win::capture::Grabber;
use rr_win::paint::{Fonts, IconCache, Painter};

use crate::analysis::{self, AnalysisCtx};
use crate::display::{self, DisplayCtx, SurfaceFactory};
use crate::keys::{self, KeysCtx};
use crate::msg::{CapMsg, CaptureClient, Clock, Ctl, DispMsg, Hub, KeyCmd, UiTx};
use crate::perf::{spawn_measured, PerfTx};
use rr_win::sys;
use crate::capture;

/// F9 : touche de bascule si celle des réglages est inconnue.
const VK_F9: u16 = 0x78;

/// Ce qui touche au système, injecté (fabriques Win32 dans l'exe, faux en test).
pub struct Parts {
    /// Grabber, créé dans le fil de capture.
    pub grabber: Box<dyn FnOnce() -> Box<dyn Grabber> + Send>,
    /// Fenêtre de l'overlay, créée dans le fil d'affichage.
    pub surface: SurfaceFactory,
    /// Le jeu est-il au premier plan ?
    pub focus: Box<dyn FnMut() -> bool + Send>,
    /// Touche (code virtuel) enfoncée ?
    pub read_key: Box<dyn Fn(u16) -> bool + Send>,
    /// Une fenêtre de l'appli est-elle au premier plan ?
    pub own_front: Box<dyn Fn() -> bool + Send>,
    /// Taille de l'écran principal (px physiques).
    pub screen: (i32, i32),
    /// Échelle DPI si la fenêtre de l'overlay ne la donne pas.
    pub dpi_scale: f32,
    /// Dossier des polices du système (Segoe UI).
    pub system_fonts: Option<PathBuf>,
}

/// Les fils de l'appli et les canaux pour leur parler.
pub struct Runtime {
    pub hub: Hub,
    /// Vers le fil de capture (seulement pour l'arrêter).
    cap: Option<Sender<CapMsg>>,
    threads: Vec<JoinHandle<()>>,
}

/// Horodatage des signalements F8 (« AAAAMMJJ-HHMMSS », heure locale).
pub fn report_stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

/// Fils de reconnaissance (pool `rayon`) pour une machine de `cores` cœurs : la moitié au plus,
/// 4 au plus, 1 au moins. Le reste est au jeu.
pub fn analysis_threads(cores: usize) -> usize {
    (cores / 2).clamp(1, 4)
}

/// Fils du pool de reconnaissance (identifiants Windows), pour `--perf`.
pub static RECOGNITION_THREADS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// CPU (ms) consommé par les fils du pool de reconnaissance.
pub fn recognition_cpu_ms() -> f32 {
    let ids = RECOGNITION_THREADS.lock().map(|v| v.clone()).unwrap_or_default();
    ids.iter().map(|&t| sys::thread_cpu_seconds_of(t)).sum::<f64>() as f32 * 1000.0
}

/// Règle le pool de reconnaissance (une fois, avant toute analyse) ; faux s'il existait déjà.
pub fn limit_analysis_threads() -> bool {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    rayon::ThreadPoolBuilder::new()
        .num_threads(analysis_threads(cores))
        .thread_name(|i| format!("reconnaissance-{i}"))
        .start_handler(|_| {
            if let Ok(mut v) = RECOGNITION_THREADS.lock() {
                v.push(sys::current_thread_id());
            }
        })
        .build_global()
        .is_ok()
}

impl Runtime {
    /// Lance les quatre fils. L'overlay démarre actif, avec le panneau et le mode inverse des
    /// réglages ; la touche de bascule est celle des réglages (F9 si inconnue).
    pub fn start(
        cat: Arc<Catalog>,
        dirs: &Dirs,
        settings: &Settings,
        parts: Parts,
        ui: UiTx,
        perf: PerfTx,
    ) -> Runtime {
        let (hub, rx) = Hub::channels();
        let (cap_tx, cap_rx) = unbounded();
        let t0 = Instant::now();
        let clock: Clock = Arc::new(move || t0.elapsed().as_secs_f64());
        let mut threads = Vec::new();

        let Parts {
            grabber,
            surface,
            focus,
            read_key,
            own_front,
            screen,
            dpi_scale,
            system_fonts,
        } = parts;

        {
            let (disp, clock, perf) = (hub.disp.clone(), clock.clone(), perf.clone());
            threads.extend(spawn_measured("fil.capture", perf.clone(), sys::thread_cpu_seconds, move || {
                capture::run(grabber(), cap_rx, disp, clock, perf)
            }));
        }
        {
            let ctx = AnalysisCtx {
                cat: cat.clone(),
                captures_dir: dirs.app.join("captures"),
                ctl: rx.ctl,
                cap: CaptureClient::new(cap_tx.clone()),
                cap_tx: cap_tx.clone(),
                disp: hub.disp.clone(),
                ui: ui.clone(),
                clock: clock.clone(),
                stamp: Arc::new(report_stamp),
                perf: perf.clone(),
            };
            threads.extend(spawn_measured("fil.analyse", perf.clone(), sys::thread_cpu_seconds, move || analysis::run(ctx)));
        }
        {
            let opts = ViewOpts {
                enabled: true,
                show_panel: settings.show_panel,
                inverse: settings.inverse,
                style: settings.frame_style,
            };
            let (cat, ctl, ui, clock, perf) = (
                cat.clone(),
                hub.ctl.clone(),
                ui.clone(),
                clock.clone(),
                perf.clone(),
            );
            let disp_rx = rx.disp;
            threads.extend(spawn_measured("fil.affichage", perf.clone(), sys::thread_cpu_seconds, move || {
                let ctx = DisplayCtx {
                    surface,
                    painter: Painter::new(screen.0.max(1) as u32, screen.1.max(1) as u32),
                    fonts: Fonts::load(system_fonts.as_deref()),
                    icons: IconCache::new((ICON_PX * dpi_scale).round().max(1.0) as u32),
                    cat,
                    screen,
                    dpi_scale,
                    opts,
                    rx: disp_rx,
                    ctl,
                    ui,
                    focus,
                    clock,
                    perf,
                };
                display::run(ctx)
            }));
        }
        {
            let ctx = KeysCtx {
                read: read_key,
                own_front,
                control: Control::new(vk_of(&settings.toggle_key).unwrap_or(VK_F9)),
                rx: rx.keys,
                ctl: hub.ctl.clone(),
                disp: hub.disp.clone(),
                ui,
            };
            threads.extend(spawn_measured("fil.touches", perf.clone(), sys::thread_cpu_seconds, move || keys::run(ctx)));
        }
        Runtime {
            hub,
            cap: Some(cap_tx),
            threads,
        }
    }

    /// Fils déjà lancés (tests de l'interface, ou aucun fil : `--interface-seule`).
    pub fn from_threads(hub: Hub, threads: Vec<JoinHandle<()>>) -> Runtime {
        Runtime {
            hub,
            cap: None,
            threads,
        }
    }

    /// Envoie `Quit` à chaque fil puis les attend au plus `timeout` ; vrai s'ils ont tous fini à
    /// temps. Un fil qui ne finit pas est abandonné (il mourra avec le processus).
    pub fn stop(self, timeout: Duration) -> bool {
        let _ = self.hub.ctl.send(Ctl::Quit);
        let _ = self.hub.disp.send(DispMsg::Quit);
        let _ = self.hub.keys.send(KeyCmd::Quit);
        if let Some(cap) = &self.cap {
            let _ = cap.send(CapMsg::Quit);
        }
        let end = Instant::now() + timeout;
        let mut left = self.threads;
        loop {
            let (done, running): (Vec<_>, Vec<_>) =
                left.into_iter().partition(|h| h.is_finished());
            for h in done {
                let _ = h.join();
            }
            if running.is_empty() {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            left = running;
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
