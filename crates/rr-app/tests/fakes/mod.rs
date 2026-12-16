//! Faux écran et fausse fenêtre d'overlay pour les tests des fils, données réelles du banc.
#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rr_core::model::Pane;
use rr_vision::{Bgr, Catalog, Gray};
use rr_win::capture::{CaptureError, Grabber};
use rr_win::paint::Painter;
use rr_win::surface::Surface;

pub fn data_dir() -> PathBuf {
    std::env::var_os("RR_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../data"))
}

pub fn bench() -> PathBuf {
    std::env::var_os("RR_BENCH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../bench"))
}

pub fn catalog() -> Arc<Catalog> {
    static CAT: OnceLock<Arc<Catalog>> = OnceLock::new();
    CAT.get_or_init(|| Arc::new(Catalog::load(data_dir()).expect("catalogue")))
        .clone()
}

/// Capture du banc (`bench/images/<name>.png`).
pub fn fixture(name: &str) -> Bgr {
    Bgr::load(bench().join(format!("images/{name}.png"))).expect("image du banc")
}

pub fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rr-app-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Attend que `f` soit vrai, au plus `secs`.
pub fn wait_until(secs: f64, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    f()
}

/// État du faux écran, modifiable par le test pendant que le fil de capture tourne.
pub struct Screen {
    pub img: Bgr,
    /// Captures qui échouent encore (`usize::MAX` : toujours).
    pub fail: usize,
    /// Captures entières encore toutes noires.
    pub black: usize,
    /// Toute capture bloque tant que c'est vrai.
    pub block: bool,
    /// Appels reçus, dans l'ordre : « grab », « region WxH ».
    pub calls: Vec<String>,
}

/// Faux grabber : sert `Screen::img` (entière ou par régions), non cadencé.
#[derive(Clone)]
pub struct FakeGrabber {
    pub screen: Arc<Mutex<Screen>>,
    pub regions: Arc<AtomicUsize>,
    pub fulls: Arc<AtomicUsize>,
}

impl FakeGrabber {
    pub fn new(img: Bgr) -> FakeGrabber {
        FakeGrabber {
            screen: Arc::new(Mutex::new(Screen {
                img,
                fail: 0,
                black: 0,
                block: false,
                calls: Vec::new(),
            })),
            regions: Arc::new(AtomicUsize::new(0)),
            fulls: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Taille de l'image servie.
    pub fn size_of(&self) -> (u32, u32) {
        let s = self.screen.lock().unwrap();
        (s.img.w, s.img.h)
    }

    pub fn set_img(&self, img: Bgr) {
        self.screen.lock().unwrap().img = img;
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut Screen) -> T) -> T {
        f(&mut self.screen.lock().unwrap())
    }

    fn blocked(&self) {
        while self.screen.lock().unwrap().block {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn failing(&self) -> bool {
        let mut s = self.screen.lock().unwrap();
        if s.fail > 0 {
            if s.fail != usize::MAX {
                s.fail -= 1;
            }
            true
        } else {
            false
        }
    }
}

impl Grabber for FakeGrabber {
    fn size(&self) -> (u32, u32) {
        let s = self.screen.lock().unwrap();
        (s.img.w, s.img.h)
    }

    fn grab(&mut self) -> Result<Bgr, CaptureError> {
        self.blocked();
        self.screen.lock().unwrap().calls.push("grab".into());
        if self.failing() {
            return Err(CaptureError("écran perdu (faux)".into()));
        }
        self.fulls.fetch_add(1, Ordering::SeqCst);
        let mut s = self.screen.lock().unwrap();
        if s.black > 0 {
            s.black -= 1;
            return Ok(Bgr::new(s.img.w, s.img.h, vec![0; s.img.data.len()]));
        }
        Ok(s.img.clone())
    }

    fn grab_region(&mut self, r: [i32; 4], _wait_ms: u32) -> Result<Option<Gray>, CaptureError> {
        self.blocked();
        self.screen
            .lock()
            .unwrap()
            .calls
            .push(format!("region {}x{}", r[2] - r[0], r[3] - r[1]));
        if self.failing() {
            return Err(CaptureError("écran perdu (faux)".into()));
        }
        self.regions.fetch_add(1, Ordering::SeqCst);
        let s = self.screen.lock().unwrap();
        let (w, h) = ((r[2] - r[0]) as u32, (r[3] - r[1]) as u32);
        Ok(Some(s.img.crop(r[0] as u32, r[1] as u32, w, h).to_gray()))
    }

    fn paced(&self) -> bool {
        false
    }

    fn name(&self) -> &'static str {
        "faux"
    }
}

/// Ce que la fausse fenêtre a reçu.
#[derive(Default)]
pub struct SurfaceLog {
    /// Zones envoyées, avec le nombre de pixels non transparents du tampon à ce moment.
    pub presents: Vec<([i32; 4], usize)>,
    pub shows: Vec<bool>,
    pub pumps: usize,
    /// Si présent : chaque `present` échoue avec ce message.
    pub present_error: Option<String>,
    /// Remarques rendues au prochain `take_notes`.
    pub notes: Vec<String>,
}

/// Fausse fenêtre d'overlay.
pub struct FakeSurface {
    pub log: Arc<Mutex<SurfaceLog>>,
    pub excluded: bool,
}

impl FakeSurface {
    pub fn new(excluded: bool) -> (FakeSurface, Arc<Mutex<SurfaceLog>>) {
        let log = Arc::new(Mutex::new(SurfaceLog::default()));
        (
            FakeSurface {
                log: log.clone(),
                excluded,
            },
            log,
        )
    }
}

impl Surface for FakeSurface {
    fn present(&mut self, p: &Painter, dirty: [i32; 4]) -> Result<(), String> {
        let ink = p.pixels().as_chunks::<4>().0.iter().filter(|px| px[3] != 0).count();
        let mut log = self.log.lock().unwrap();
        if let Some(e) = &log.present_error {
            return Err(e.clone());
        }
        log.presents.push((dirty, ink));
        Ok(())
    }

    fn show(&mut self, on: bool) {
        self.log.lock().unwrap().shows.push(on && self.excluded);
    }

    fn excluded(&self) -> bool {
        self.excluded
    }

    fn pump(&mut self) {
        self.log.lock().unwrap().pumps += 1;
    }

    fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log.lock().unwrap().notes)
    }
}

/// Jeu au premier plan, réglable par le test.
pub fn focus_flag(on: bool) -> (Arc<AtomicBool>, Box<dyn FnMut() -> bool + Send>) {
    let f = Arc::new(AtomicBool::new(on));
    let g = f.clone();
    (f, Box::new(move || g.load(Ordering::SeqCst)))
}

/// Fenêtre de la grille `g` à l'échelle `scale` (travail / écran).
pub fn pane(g: &rr_vision::segment::Grid, scale: f32) -> Pane {
    rr_core::follow::pane_of(g, scale)
}
