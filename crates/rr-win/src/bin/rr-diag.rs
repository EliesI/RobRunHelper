//! Diagnostic Windows de `rr-win`, lancé depuis WSL par `scripts/diag_rs.sh`.
//! Une ligne `OK` ou `ÉCHEC` par contrôle ; code de sortie 1 si un contrôle échoue.
//!
//! Sous-commandes : `build`, `capture`, `overlay [--voir] [--data <dossier>]`,
//! `system [--attendre <s>] [--bip]`, `all` (toutes à la suite, avec un bilan).

#[cfg(not(windows))]
fn main() {
    eprintln!("rr-diag : Windows uniquement");
    std::process::exit(2);
}

#[cfg(windows)]
fn main() {
    std::process::exit(win::run());
}

#[cfg(windows)]
mod win {
    use std::cell::Cell;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::{Duration, Instant};

    use rr_core::scene::{Prim, Rgba};
    use rr_vision::{Bgr, Catalog, Gray};
    use rr_win::capture::{CaptureError, Grabber, Recovering};
    use rr_win::capture_win::{make_grabber, DxgiGrabber, GdiGrabber};
    use rr_win::overlay_win::OverlayWindow;
    use rr_win::paint::{demo_scene, Fonts, IconCache, Painter};
    use rr_win::single::{self, SingleInstance, MUTEX_NAME};
    use rr_win::surface::{Surface, WDA_EXCLUDEFROMCAPTURE};
    use rr_win::{focus, sys};

    /// Compte des contrôles réussis et ratés.
    #[derive(Default)]
    pub struct Report {
        pub ok: u32,
        pub fail: u32,
    }

    impl Report {
        pub fn check(&mut self, pass: bool, msg: impl AsRef<str>) {
            if pass {
                self.ok += 1;
                println!("OK {}", msg.as_ref());
            } else {
                self.fail += 1;
                println!("ÉCHEC {}", msg.as_ref());
            }
        }
    }

    /// Options des sous-commandes.
    #[derive(Default)]
    pub struct Opts {
        /// `--attendre <s>` : attente avant de lire le premier plan (le temps de cliquer le jeu).
        pub wait_s: Option<u64>,
        /// `--bip` : joue un bip.
        pub bip: bool,
        /// `--voir` : cadres de démonstration affichés 3 s (overlay).
        pub voir: bool,
        /// `--data <dossier>` : données (catalogue, icônes) pour la mesure du dessin (overlay).
        pub data: Option<PathBuf>,
    }

    fn parse_opts(args: &[String]) -> Result<Opts, String> {
        let mut o = Opts::default();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--attendre" => {
                    let v = it.next().ok_or("--attendre : durée en secondes attendue")?;
                    o.wait_s = Some(v.parse().map_err(|_| format!("--attendre : {v} ?"))?);
                }
                "--bip" => o.bip = true,
                "--voir" => o.voir = true,
                "--data" => {
                    let v = it.next().ok_or("--data : dossier attendu")?;
                    o.data = Some(PathBuf::from(v));
                }
                other => return Err(format!("option inconnue : {other}")),
            }
        }
        Ok(o)
    }

    type Section = fn(&mut Report, &Opts);

    /// Sections de `all`, dans l'ordre.
    const SECTIONS: &[(&str, Section)] = &[
        ("build", build),
        ("capture", capture),
        ("overlay", overlay),
        ("system", system),
        ("reprise", reprise),
    ];

    pub fn run() -> i32 {
        sys::make_dpi_aware();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let sub = args.first().map(String::as_str).unwrap_or("build");
        let opts = match parse_opts(args.get(1..).unwrap_or(&[])) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("{e}");
                return 2;
            }
        };
        let mut r = Report::default();
        if sub == "all" {
            for (name, f) in SECTIONS {
                println!("== {name} ==");
                f(&mut r, &opts);
            }
            println!("BILAN : {} OK, {} ÉCHEC", r.ok, r.fail);
        } else if let Some((_, f)) = SECTIONS.iter().find(|(n, _)| *n == sub) {
            f(&mut r, &opts);
        } else {
            let names: Vec<&str> = SECTIONS.iter().map(|(n, _)| *n).collect();
            eprintln!("sous-commande inconnue : {sub} ({}, all)", names.join(", "));
            return 2;
        }
        i32::from(r.fail > 0)
    }

    fn build(r: &mut Report, _: &Opts) {
        r.check(true, format!("version {}", env!("CARGO_PKG_VERSION")));
        let b = sys::windows_build();
        r.check(b > 0, format!("windows build {b}"));
        let (w, h) = sys::screen_size();
        r.check(w > 0 && h > 0, format!("écran {w}x{h} (physique)"));
    }

    /// Région du coffre en 1440x1080 (cible de vitesse du spec) : 370x560 en (367, 254).
    const REGION: [i32; 4] = [367, 254, 367 + 370, 254 + 560];

    fn ms(t: Instant) -> f64 {
        t.elapsed().as_secs_f64() * 1000.0
    }

    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    fn exe_dir() -> PathBuf {
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."))
    }

    fn save_png(r: &mut Report, img: &Bgr, name: &str) {
        let mut rgb = img.data.clone();
        for p in rgb.as_chunks_mut::<3>().0 {
            p.swap(0, 2);
        }
        let path = exe_dir().join(name);
        let res = image::save_buffer(&path, &rgb, img.w, img.h, image::ExtendedColorType::Rgb8);
        r.check(
            res.is_ok(),
            format!(
                "image {} écrite ({}x{}){}",
                path.display(),
                img.w,
                img.h,
                match res {
                    Ok(()) => String::new(),
                    Err(e) => format!(" : {e}"),
                }
            ),
        );
    }

    /// Écart absolu moyen entre `a` et `b` sur les seuls pixels immobiles, ceux où `a` (DXGI
    /// avant) et `c` (DXGI après) sont égaux ; avec le nombre de ces pixels. `None` si les tailles
    /// diffèrent.
    fn masked_diff(a: &Gray, b: &Gray, c: &Gray) -> Option<(f64, usize)> {
        if (a.w, a.h) != (b.w, b.h) || (a.w, a.h) != (c.w, c.h) {
            return None;
        }
        let (mut sum, mut n) = (0u64, 0usize);
        for ((&x, &y), &z) in a.data.iter().zip(&b.data).zip(&c.data) {
            if x == z {
                sum += u64::from(x.abs_diff(y));
                n += 1;
            }
        }
        Some((if n == 0 { 0.0 } else { sum as f64 / n as f64 }, n))
    }

    /// Région DXGI la plus récente : image nouvelle si elle est là, sinon la dernière.
    fn dxgi_region(d: &mut DxgiGrabber) -> Result<Gray, CaptureError> {
        match d.grab_region(REGION, 0)? {
            Some(g) => Ok(g),
            None => d.region_now(REGION),
        }
    }

    /// Même image par DXGI et par BitBlt : DXGI, BitBlt, DXGI de suite, comparés sur les pixels
    /// restés immobiles (sur un bureau immobile : toute l'image ; jeu lancé : son interface fixe).
    /// Région du coffre d'abord ; si elle bouge presque entièrement, l'écran entier.
    fn compare_dxgi_gdi(r: &mut Report, d: &mut DxgiGrabber, g: &mut GdiGrabber) {
        const MIN_STILL: usize = 2000;
        let region = (|| -> Result<_, CaptureError> {
            let a = dxgi_region(d)?;
            let b = g
                .grab_region(REGION, 0)?
                .ok_or_else(|| CaptureError("BitBlt sans image".into()))?;
            let c = dxgi_region(d)?;
            Ok((a, b, c))
        })();
        let mut full = || -> Result<_, CaptureError> {
            let a = d.grab()?.to_gray();
            let b = g.grab()?.to_gray();
            let c = d.grab()?.to_gray();
            Ok((a, b, c))
        };
        let mut what = "région 370x560";
        let mut res = region.map(|(a, b, c)| (masked_diff(&a, &b, &c), a.data.len()));
        if matches!(res, Ok((Some((_, n)), _)) if n < MIN_STILL) {
            what = "écran entier";
            res = full().map(|(a, b, c)| (masked_diff(&a, &b, &c), a.data.len()));
        }
        match res {
            Ok((Some((m, n)), total)) => r.check(
                m <= 2.0 && n >= MIN_STILL,
                format!(
                    "même image DXGI et BitBlt ({what}) : écart moyen {m:.3} (≤ 2) sur {n} pixels immobiles ({:.0} %)",
                    100.0 * n as f64 / total as f64
                ),
            ),
            Ok((None, _)) => r.check(false, "même image DXGI et BitBlt : tailles différentes"),
            Err(e) => r.check(false, format!("même image DXGI et BitBlt : {e}")),
        }
    }

    /// Grabber réel qui échoue une capture sur deux : force `Recovering` à recréer la capture.
    struct Saboteur {
        g: Box<dyn Grabber>,
        calls: u32,
    }

    impl Grabber for Saboteur {
        fn size(&self) -> (u32, u32) {
            self.g.size()
        }
        fn grab(&mut self) -> Result<Bgr, CaptureError> {
            self.calls += 1;
            if self.calls == 2 {
                return Err(CaptureError("panne simulée".into()));
            }
            self.g.grab()
        }
        fn grab_region(&mut self, r: [i32; 4], w: u32) -> Result<Option<Gray>, CaptureError> {
            self.g.grab_region(r, w)
        }
        fn paced(&self) -> bool {
            self.g.paced()
        }
        fn name(&self) -> &'static str {
            self.g.name()
        }
    }

    fn capture(r: &mut Report, _: &Opts) {
        let (sw, sh) = sys::screen_size();
        let screen = (sw as u32, sh as u32);

        let mut dxgi = match DxgiGrabber::new() {
            Ok(g) => {
                r.check(true, "DXGI créé");
                Some(g)
            }
            Err(e) => {
                r.check(false, format!("DXGI non créé : {e}"));
                None
            }
        };
        let mut gdi = match GdiGrabber::new() {
            Ok(g) => {
                r.check(true, "BitBlt créé");
                Some(g)
            }
            Err(e) => {
                r.check(false, format!("BitBlt non créé : {e}"));
                None
            }
        };
        for (name, size) in [
            ("DXGI", dxgi.as_ref().map(|g| g.size())),
            ("BitBlt", gdi.as_ref().map(|g| g.size())),
        ] {
            if let Some(s) = size {
                r.check(
                    s == screen,
                    format!("{name} taille {}x{} = écran {sw}x{sh}", s.0, s.1),
                );
            }
        }

        if let Some(g) = dxgi.as_mut() {
            let mut t = Vec::new();
            let mut last = None;
            for _ in 0..30 {
                let t0 = Instant::now();
                match g.grab() {
                    Ok(img) => {
                        t.push(ms(t0));
                        last = Some(img);
                    }
                    Err(e) => {
                        r.check(false, format!("DXGI capture entière : {e}"));
                        break;
                    }
                }
            }
            if t.len() == 30 {
                let (first, m) = (t[0], median(t));
                r.check(
                    m <= 8.0,
                    format!(
                        "DXGI 30 captures entières : médiane {m:.2} ms (≤ 8 ; 1re {first:.1} ms)"
                    ),
                );
            }

            let mut t = Vec::new();
            for _ in 0..100 {
                let t0 = Instant::now();
                match g.region_now(REGION) {
                    Ok(_) => t.push(ms(t0)),
                    Err(e) => {
                        r.check(false, format!("DXGI région : {e}"));
                        break;
                    }
                }
            }
            if t.len() == 100 {
                let m = median(t);
                r.check(
                    m <= 3.0,
                    format!("DXGI 100 régions 370x560 en (367, 254) : médiane {m:.2} ms (≤ 3)"),
                );
            }
            // Coût d'un appel cadencé sans attente (image nouvelle ou non), pour information.
            let (mut t, mut fresh) = (Vec::new(), 0);
            for _ in 0..100 {
                let t0 = Instant::now();
                if let Ok(Some(_)) = g.grab_region(REGION, 0) {
                    fresh += 1;
                }
                t.push(ms(t0));
            }
            println!(
                "INFO DXGI grab_region(attente 0) : médiane {:.2} ms, {fresh}/100 images nouvelles",
                median(t)
            );
            if let Some(img) = last {
                save_png(r, &img, "capture-dxgi.png");
            }
        }

        if let Some(g) = gdi.as_mut() {
            let mut t = Vec::new();
            let mut last = None;
            for _ in 0..30 {
                let t0 = Instant::now();
                if let Ok(img) = g.grab() {
                    t.push(ms(t0));
                    last = Some(img);
                }
            }
            let mut tr = Vec::new();
            for _ in 0..100 {
                let t0 = Instant::now();
                if let Ok(Some(_)) = g.grab_region(REGION, 0) {
                    tr.push(ms(t0));
                }
            }
            if !t.is_empty() && !tr.is_empty() {
                println!(
                    "INFO BitBlt : écran entier médiane {:.2} ms, région 370x560 médiane {:.2} ms",
                    median(t),
                    median(tr)
                );
            }
            match last {
                Some(img) => save_png(r, &img, "capture-gdi.png"),
                None => r.check(false, "BitBlt capture entière"),
            }
        }

        if let (Some(d), Some(g)) = (dxgi.as_mut(), gdi.as_mut()) {
            compare_dxgi_gdi(r, d, g);
        }
        drop(dxgi);
        drop(gdi);

        // Une panne sur deux captures : chaque fois, `Recovering` jette la capture et la recrée.
        let made = Rc::new(Cell::new(0u32));
        let m = made.clone();
        let mut rec = Recovering::new(move || {
            m.set(m.get() + 1);
            make_grabber().map(|g| Box::new(Saboteur { g, calls: 0 }) as Box<dyn Grabber>)
        });
        let mut real_errors = Vec::new();
        for i in 0..21 {
            let res = rec.grab();
            let sabotaged = i % 2 == 1;
            match res {
                Ok(_) if !sabotaged => {}
                Err(e) if !sabotaged => real_errors.push(e.to_string()),
                Ok(_) => real_errors.push("panne simulée non vue".into()),
                Err(_) => {}
            }
        }
        let ok = real_errors.is_empty() && made.get() == 11 && rec.name() == "DXGI";
        r.check(
            ok,
            format!(
                "recréation x10 via Recovering ({} créations, {}){}",
                made.get(),
                rec.name(),
                if real_errors.is_empty() {
                    String::new()
                } else {
                    format!(" : {}", real_errors.join(" ; "))
                }
            ),
        );
    }

    const VK_F9: u16 = 0x78;

    /// Exe du jeu : seulement pour fixer l'attente du diagnostic (l'appli n'en dépend pas).
    const GAME_EXE: &str = "ROB RUN.exe";

    /// Classes des fenêtres de terminal (Windows Terminal, console classique).
    const TERMINAL_CLASSES: &[&str] = &["CASCADIA_HOSTING_WINDOW_CLASS", "ConsoleWindowClass"];

    fn system(r: &mut Report, o: &Opts) {
        if let Some(s) = o.wait_s {
            println!("INFO attente {s} s : cliquer dans le jeu");
            std::thread::sleep(Duration::from_secs(s));
        }
        let own = std::process::id();
        let names = single::process_names();
        let exe = |pid: u32| {
            names
                .iter()
                .find(|(p, _)| *p == pid)
                .map_or("?", |(_, n)| n.as_str())
        };

        let fg = focus::foreground();
        match &fg {
            Some(f) => println!(
                "INFO premier plan : {} (pid {}), classe {}, titre « {} », fenêtre {:?}, écran {:?}, couvre l'écran : {}",
                exe(f.pid),
                f.pid,
                f.class,
                f.title,
                f.rect,
                f.monitor,
                focus::covers(f.rect, f.monitor)
            ),
            None => println!("INFO premier plan : aucune fenêtre"),
        }
        // Attente fixée sans `is_game` : par le nom d'exe du premier plan (instantané des
        // processus) ou par la classe d'un terminal. Ailleurs, rien à attendre.
        let game = focus::game_in_front();
        let want = match &fg {
            Some(f) if exe(f.pid).eq_ignore_ascii_case(GAME_EXE) => Some((true, "jeu devant")),
            Some(f) if TERMINAL_CLASSES.contains(&f.class.as_str()) => {
                Some((false, "terminal devant"))
            }
            None => Some((false, "aucune fenêtre")),
            Some(_) => None,
        };
        match want {
            Some((w, why)) => r.check(
                game == w,
                format!("game_in_front = {game} (attendu {w} : {why})"),
            ),
            None => println!(
                "INFO game_in_front = {game} (non vérifié : ni le jeu ni un terminal devant)"
            ),
        }
        let own_front = focus::own_window_in_front();
        r.check(
            !own_front,
            format!(
                "own_window_in_front = {own_front} (attendu false : rr-diag n'a pas de fenêtre)"
            ),
        );
        let f9 = sys::read_key(VK_F9);
        r.check(
            true,
            format!("F9 lue : {}", if f9 { "enfoncée" } else { "relâchée" }),
        );

        match SingleInstance::acquire(MUTEX_NAME) {
            Ok(first) => {
                r.check(true, format!("mutex {MUTEX_NAME} pris"));
                let second = SingleInstance::acquire(MUTEX_NAME);
                r.check(
                    second.is_err(),
                    match &second {
                        Err(e) => format!("seconde prise refusée : {e}"),
                        Ok(_) => "seconde prise acceptée".into(),
                    },
                );
                drop(second);
                drop(first);
                r.check(
                    SingleInstance::acquire(MUTEX_NAME).is_ok(),
                    "mutex repris après libération",
                );
            }
            Err(e) => r.check(
                false,
                format!("mutex {MUTEX_NAME} non pris : {e} (une instance tourne ?)"),
            ),
        }

        r.check(
            names.iter().any(|(p, _)| *p == own),
            format!(
                "instantané des processus : {} processus, rr-diag (pid {own}) vu sous le nom {}",
                names.len(),
                exe(own)
            ),
        );
        let py = single::python_running();
        r.check(
            true,
            format!(
                "python_running = {py} ({} {})",
                single::PYTHON_EXE,
                if py { "lancé" } else { "absent" }
            ),
        );

        // Minuteur fin : le fil de capture dort par petits pas. Des sommeils enchaînés repartent
        // d'un tic et se réveillent au tic suivant les 4 ms : ~5 ms avec des tics de 1 ms,
        // ~15,6 ms avec le minuteur par défaut. Le seuil sépare ces deux cas.
        let mut t = Vec::new();
        for _ in 0..100 {
            let t0 = Instant::now();
            std::thread::sleep(Duration::from_millis(4));
            t.push(ms(t0));
        }
        let max = t.iter().copied().fold(0.0, f64::max);
        let m = median(t);
        r.check(
            m <= 6.0,
            format!("sleep(4 ms) x100 : médiane {m:.2} ms (≤ 6 ; max {max:.1} ms)"),
        );

        let c0 = sys::process_cpu_seconds();
        let t0 = Instant::now();
        let mut x = 0u64;
        while t0.elapsed() < Duration::from_millis(100) {
            x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(1));
        }
        let c1 = sys::process_cpu_seconds();
        r.check(
            c1 > c0,
            format!("process_cpu_seconds croissant : {c0:.3} s → {c1:.3} s après 100 ms de calcul"),
        );

        if o.bip {
            sys::beep();
            r.check(true, "bip joué (à entendre)");
        }
    }

    // ---------- overlay ----------

    /// Carré de test : petit, dans le coin haut gauche, jamais plein écran.
    const SQUARE: [i32; 4] = [100, 100, 300, 300];
    const MAGENTA: Rgba = Rgba(255, 0, 255, 255);
    const GREEN: Rgba = rr_core::scene::GREEN;

    fn is_magenta(b: u8, g: u8, r: u8) -> bool {
        r > 200 && g < 60 && b > 200
    }

    fn is_black(b: u8, g: u8, r: u8) -> bool {
        r < 16 && g < 16 && b < 16
    }

    /// Pixels magenta et noirs d'une région capturée.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    struct Px {
        magenta: usize,
        black: usize,
    }

    impl Px {
        fn add(&mut self, b: u8, g: u8, r: u8) {
            self.magenta += usize::from(is_magenta(b, g, r));
            self.black += usize::from(is_black(b, g, r));
        }
    }

    /// Pixels magenta et noirs de `img` (BGR) dans la région `r`.
    fn px_in_bgr(img: &Bgr, r: [i32; 4]) -> Px {
        let mut n = Px::default();
        for y in r[1].max(0) as u32..(r[3] as u32).min(img.h) {
            for x in r[0].max(0) as u32..(r[2] as u32).min(img.w) {
                let p = img.pixel(x, y);
                n.add(p[0], p[1], p[2]);
            }
        }
        n
    }

    /// Pixels magenta et noirs d'un tampon BGRA.
    fn px_in_bgra(px: &[u8]) -> Px {
        let mut n = Px::default();
        for p in px.as_chunks::<4>().0 {
            n.add(p[0], p[1], p[2]);
        }
        n
    }

    /// BitBlt `SRCCOPY | CAPTUREBLT` de la région `r` (ce qu'utilisent mss, donc l'appli Python, et
    /// bien des outils de capture : inclut les fenêtres en couches), en BGRA.
    fn bitblt_captureblt(r: [i32; 4]) -> Result<Vec<u8>, String> {
        use windows::Win32::Graphics::Gdi::{
            BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
            ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT,
            DIB_RGB_COLORS, ROP_CODE, SRCCOPY,
        };
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        // SAFETY : objets GDI locaux, tous libérés avant de rendre la main.
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let res = match CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) if !bits.is_null() => {
                    let old = SelectObject(mem, bmp.into());
                    let rop = ROP_CODE(SRCCOPY.0 | CAPTUREBLT.0);
                    let res = BitBlt(mem, 0, 0, w, h, Some(screen), r[0], r[1], rop)
                        .map_err(|e| format!("BitBlt CAPTUREBLT : {e}"))
                        .map(|()| {
                            let _ = GdiFlush();
                            std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize)
                                .to_vec()
                        });
                    SelectObject(mem, old);
                    let _ = DeleteObject(bmp.into());
                    res
                }
                _ => Err("CreateDIBSection a échoué".into()),
            };
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            res
        }
    }

    const SEEN_BY: [&str; 3] = ["DXGI", "BitBlt (grabber, SRCCOPY)", "BitBlt CAPTUREBLT"];

    /// Seuil d'une vue franche du carré de 200x200 (40 000 pixels).
    const SEEN: usize = 30_000;

    /// Hausse du noir tolérée sous le carré exclu (sur 40 000 pixels) : au-delà, c'est un pavé
    /// noir (`WDA_MONITOR`, ou fenêtre opaque), pas le jeu.
    const BLACK_TOL: usize = 20_000;

    fn magenta_seen(n: Px) -> bool {
        n.magenta >= SEEN
    }

    /// Durée d'observation du carré exclu ; le contrôle doit le voir avant.
    const WATCH_MS: u64 = 500;

    /// Ce qu'une méthode de capture a vu pendant une observation.
    struct Seen {
        /// Maximum de pixels magenta et de pixels noirs vus dans la région.
        max: Px,
        /// Délai de la première capture qui remplit le critère de l'observation, en ms.
        first_ms: Option<f64>,
        err: Option<String>,
    }

    /// Les trois méthodes de capture, ouvertes une fois (une duplication DXGI neuve ne voit pas
    /// tout de suite une fenêtre qui vient d'apparaître : on observe en boucle).
    struct Watchers {
        dxgi: Result<DxgiGrabber, String>,
        gdi: Result<GdiGrabber, String>,
    }

    impl Watchers {
        fn new() -> Watchers {
            Watchers {
                dxgi: DxgiGrabber::new().map_err(|e| e.to_string()),
                gdi: GdiGrabber::new().map_err(|e| e.to_string()),
            }
        }

        /// Pixels magenta et noirs de `region` vus maintenant par chaque méthode.
        fn counts(&mut self, region: [i32; 4]) -> [Result<Px, String>; 3] {
            let grab = |g: Result<&mut dyn Grabber, &mut String>| -> Result<Px, String> {
                let img = g
                    .map_err(|e| e.clone())?
                    .grab()
                    .map_err(|e| e.to_string())?;
                Ok(px_in_bgr(&img, region))
            };
            [
                grab(self.dxgi.as_mut().map(|g| g as &mut dyn Grabber)),
                grab(self.gdi.as_mut().map(|g| g as &mut dyn Grabber)),
                bitblt_captureblt(region).map(|px| px_in_bgra(&px)),
            ]
        }

        /// Observe `region` pendant `d` ; note quand chaque méthode remplit `hit` ; si
        /// `until_hit`, s'arrête dès que les trois l'ont rempli.
        fn watch(
            &mut self,
            ov: &mut OverlayWindow,
            region: [i32; 4],
            d: Duration,
            hit: &dyn Fn(Px) -> bool,
            until_hit: bool,
        ) -> [Seen; 3] {
            let mut out = [0, 1, 2].map(|_| Seen {
                max: Px::default(),
                first_ms: None,
                err: None,
            });
            let t0 = Instant::now();
            while t0.elapsed() < d {
                ov.pump();
                for (o, c) in out.iter_mut().zip(self.counts(region)) {
                    match c {
                        Ok(n) => {
                            o.max = Px {
                                magenta: o.max.magenta.max(n.magenta),
                                black: o.max.black.max(n.black),
                            };
                            if hit(n) && o.first_ms.is_none() {
                                o.first_ms = Some(ms(t0));
                            }
                        }
                        Err(e) => o.err = Some(e),
                    }
                }
                if until_hit && out.iter().all(|o| o.first_ms.is_some() || o.err.is_some()) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            out
        }
    }

    /// Envoie la zone `d` du `Painter` ; sur un succès, elle n'est plus due.
    fn send(ov: &mut OverlayWindow, p: &mut Painter, d: [i32; 4]) -> Result<(), String> {
        ov.present(p, d).inspect(|()| p.presented())
    }

    /// Pompe les messages de l'overlay pendant `d`.
    fn pump_for(ov: &mut OverlayWindow, d: Duration) {
        let t0 = Instant::now();
        while t0.elapsed() < d {
            ov.pump();
            std::thread::sleep(Duration::from_millis(10));
        }
        ov.pump();
    }

    fn fonts_dir() -> PathBuf {
        let win = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        PathBuf::from(win).join("Fonts")
    }

    /// Catalogue pour la mesure du dessin : `--data`, sinon un catalogue vide (cadres sans panneau).
    fn diag_catalog(r: &mut Report, o: &Opts) -> Option<Catalog> {
        if let Some(d) = &o.data {
            let c = Catalog::load(d);
            r.check(
                c.is_ok(),
                format!(
                    "catalogue {} : {}",
                    d.display(),
                    match &c {
                        Ok(c) => format!("{} objets", c.items().len()),
                        Err(e) => e.to_string(),
                    }
                ),
            );
            return c.ok();
        }
        let d = std::env::temp_dir().join("rr-diag-catalogue-vide");
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join("items.json"), r#"{"items":[]}"#);
        let _ = std::fs::write(d.join("collections.json"), r#"{"collections":[]}"#);
        println!("INFO sans --data : catalogue vide, dessin mesuré sans panneau ni icônes");
        Catalog::load(&d).ok()
    }

    /// Fenêtre abîmée (style « en couches » retiré) : le `present` suivant la recrée et réussit.
    fn reprise(r: &mut Report, o: &Opts) {
        let Some(cat) = diag_catalog(r, o) else {
            r.check(false, "catalogue de diagnostic illisible");
            return;
        };
        let (sw, sh) = sys::screen_size();
        let mut ov = match OverlayWindow::create(sw, sh) {
            Ok(ov) => ov,
            Err(e) => {
                r.check(false, format!("overlay non créé : {e}"));
                return;
            }
        };
        let fonts = Fonts::load(Some(&fonts_dir()));
        let mut icons = IconCache::new(24);
        let mut p = Painter::new(sw as u32, sh as u32);
        let sq = |y: f32| {
            vec![Prim::RoundRect {
                rect: [100.0, y, 50.0, 50.0],
                radius: 0.0,
                fill: Some(MAGENTA),
                stroke: None,
            }]
        };
        let d = p.update(&sq(100.0), &fonts, &mut icons, &cat).unwrap();
        r.check(send(&mut ov, &mut p, d).is_ok(), "premier present");
        let h0 = ov.hwnd_raw();
        ov.break_for_test();
        let d = p.update(&sq(200.0), &fonts, &mut icons, &cat).unwrap();
        let res = send(&mut ov, &mut p, d);
        let notes = ov.take_notes();
        r.check(res.is_ok(), format!("present après la casse : {res:?}"));
        r.check(ov.hwnd_raw() != h0, "fenêtre recréée");
        r.check(notes.len() == 1, format!("remarque : {notes:?}"));
        let d = p.update(&sq(300.0), &fonts, &mut icons, &cat).unwrap();
        r.check(send(&mut ov, &mut p, d).is_ok(), "present suivant (zone)");
    }

    fn overlay(r: &mut Report, o: &Opts) {
        use windows::Win32::Foundation::{HWND, POINT, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetWindowDisplayAffinity, GetWindowRect, IsWindowVisible,
            SetWindowDisplayAffinity, SetWindowLongPtrW, WindowFromPoint, GWL_EXSTYLE, WDA_MONITOR,
            WDA_NONE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
            WS_EX_TRANSPARENT,
        };

        let (sw, sh) = sys::screen_size();
        let gsize = match make_grabber() {
            Ok(g) => g.size(),
            Err(e) => {
                r.check(false, format!("aucun grabber pour la taille : {e}"));
                return;
            }
        };
        r.check(
            gsize == (sw as u32, sh as u32),
            format!(
                "tailles égales : capture {}x{} = écran {sw}x{sh}",
                gsize.0, gsize.1
            ),
        );
        let (gw, gh) = (gsize.0 as i32, gsize.1 as i32);
        let t0 = Instant::now();
        let mut ov = match OverlayWindow::create(gw, gh) {
            Ok(ov) => ov,
            Err(e) => {
                r.check(false, format!("overlay non créé : {e}"));
                return;
            }
        };
        r.check(
            true,
            format!(
                "overlay créé en {:.1} ms, échelle DPI {:.2}, build {}",
                ms(t0),
                ov.dpi_scale(),
                sys::windows_build()
            ),
        );
        let hwnd = HWND(ov.hwnd_raw() as *mut _);
        let mut aff = 0u32;
        // SAFETY : fenêtre vivante, `aff` local.
        let read = unsafe { GetWindowDisplayAffinity(hwnd, &mut aff) };
        r.check(
            read.is_ok() && aff == WDA_EXCLUDEFROMCAPTURE && ov.excluded(),
            format!(
                "affinité relue {aff:#x} (attendu {WDA_EXCLUDEFROMCAPTURE:#x}), excluded() = {}",
                ov.excluded()
            ),
        );
        if let Some(m) = ov.exclusion_message() {
            println!("INFO {m}");
        }
        let ex = ov.ex_style();
        let flags = [
            ("TOPMOST", WS_EX_TOPMOST.0),
            ("TOOLWINDOW", WS_EX_TOOLWINDOW.0),
            ("TRANSPARENT", WS_EX_TRANSPARENT.0),
            ("LAYERED", WS_EX_LAYERED.0),
            ("NOACTIVATE", WS_EX_NOACTIVATE.0),
        ];
        let missing: Vec<&str> = flags
            .iter()
            .filter(|(_, f)| ex & f == 0)
            .map(|(n, _)| *n)
            .collect();
        r.check(
            missing.is_empty(),
            format!("styles étendus {ex:#010x} : manquants {missing:?}"),
        );
        let mut rc = RECT::default();
        // SAFETY : fenêtre vivante, `rc` local.
        let _ = unsafe { GetWindowRect(hwnd, &mut rc) };
        let (ww, wh) = (rc.right - rc.left, rc.bottom - rc.top);
        r.check(
            (rc.left, rc.top) == (0, 0) && ww == gw && wh == sh - 1,
            format!(
                "fenêtre {ww}x{wh} en ({}, {}) : largeur = capture {gw}, hauteur = écran − 1 = {}",
                rc.left,
                rc.top,
                sh - 1
            ),
        );
        if !ov.excluded() {
            println!("INFO pas d'exclusion : l'overlay n'est jamais affiché, contrôles d'affichage sautés");
            return;
        }

        let fonts = Fonts::load(Some(&fonts_dir()));
        r.check(true, format!("police {}", fonts.name()));
        let Some(cat) = diag_catalog(r, o) else {
            r.check(false, "catalogue de diagnostic illisible");
            return;
        };
        let mut icons = IconCache::new((24.0 * ov.dpi_scale()).round() as u32);
        let mut p = Painter::new(gsize.0, gsize.1);

        // 1. carré magenta affiché : absent des captures, souris traversante
        let square = vec![Prim::RoundRect {
            rect: [SQUARE[0] as f32, SQUARE[1] as f32, 200.0, 200.0],
            radius: 0.0,
            fill: Some(MAGENTA),
            stroke: None,
        }];
        let d = p.update(&square, &fonts, &mut icons, &cat);
        let res = d.map_or(Err("zone sale vide".to_string()), |d| {
            send(&mut ov, &mut p, d)
        });
        r.check(res.is_ok(), format!("present du carré : {res:?}"));
        let mut watch = Watchers::new();
        // avant l'affichage : noir déjà présent sous les carrés, minimum de 4 captures (la 1re
        // image d'une duplication DXGI neuve peut être toute noire)
        let moved = [SQUARE[2], SQUARE[1], SQUARE[2] + 200, SQUARE[3]];
        let (mut before_sq, mut before_mv) = ([usize::MAX; 3], [usize::MAX; 3]);
        for _ in 0..4 {
            for (region, min) in [(SQUARE, &mut before_sq), (moved, &mut before_mv)] {
                for (m, c) in min.iter_mut().zip(watch.counts(region)) {
                    *m = (*m).min(c.map_or(usize::MAX, |n| n.black));
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let shown = Instant::now();
        ov.show(true);
        pump_for(&mut ov, Duration::from_millis(50));
        // SAFETY : fenêtre vivante.
        let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
        r.check(visible, "overlay visible (IsWindowVisible)");
        // SAFETY : lecture de la fenêtre sous un point, puis de sa classe dans un tampon local.
        let (under, class) = unsafe {
            let u = WindowFromPoint(POINT { x: 200, y: 200 });
            let mut buf = [0u16; 128];
            let n = GetClassNameW(u, &mut buf);
            (u, String::from_utf16_lossy(&buf[..n.max(0) as usize]))
        };
        r.check(
            under != hwnd,
            format!("souris traversante : fenêtre sous (200, 200) = « {class} », pas l'overlay"),
        );
        let seen = watch.watch(
            &mut ov,
            SQUARE,
            Duration::from_millis(WATCH_MS),
            &magenta_seen,
            false,
        );
        for ((name, o), b0) in SEEN_BY.iter().zip(seen).zip(before_sq) {
            match o.err {
                None => r.check(
                    o.max.magenta == 0 && o.max.black <= b0.saturating_add(BLACK_TOL),
                    format!(
                        "{name} : en {WATCH_MS} ms, au plus {} pixel magenta et {} noirs (avant : {b0}) : carré exclu, fond vu",
                        o.max.magenta, o.max.black
                    ),
                ),
                Some(e) => r.check(false, format!("{name} : capture impossible : {e}")),
            }
        }

        // 2. temps de dessin et d'envoi
        let frame = |x: f32| {
            vec![Prim::RoundRect {
                rect: [x, 100.0, 400.0, 600.0],
                radius: 5.0,
                fill: None,
                stroke: Some((GREEN, 2.0)),
            }]
        };
        let (fa, fb) = (frame(100.0), frame(101.0));
        if let Some(d) = p.update(&fa, &fonts, &mut icons, &cat) {
            let _ = send(&mut ov, &mut p, d);
        }
        let (mut upd, mut pres, mut area, mut errs) = (Vec::new(), Vec::new(), 0, 0);
        for i in 0..100 {
            let t0 = Instant::now();
            let d = p.update(if i % 2 == 0 { &fb } else { &fa }, &fonts, &mut icons, &cat);
            upd.push(ms(t0));
            let Some(d) = d else { continue };
            area = (d[2] - d[0]) * (d[3] - d[1]);
            let t0 = Instant::now();
            errs += usize::from(send(&mut ov, &mut p, d).is_err());
            pres.push(ms(t0));
            ov.pump();
        }
        let n = pres.len();
        let (pmax, pm) = (pres.iter().copied().fold(0.0, f64::max), median(pres));
        r.check(
            n == 100 && errs == 0 && pm <= 2.0,
            format!(
                "{n} present d'une zone de {area} px (~405x605) : médiane {pm:.3} ms (≤ 2 ; max {pmax:.2}), {errs} erreur"
            ),
        );
        r.check(
            true,
            format!("update d'un cadre 400x600 : médiane {:.3} ms", median(upd)),
        );
        // caché pendant la mesure hors écran (le 1er décodage des icônes peut être long)
        ov.show(false);
        ov.pump();
        let shown_ms = ms(shown);
        // scène réaliste (12 cadres + panneau avec icônes si --data), dessinée hors écran
        let s = ov.dpi_scale();
        let demo = demo_scene(&cat, (gw, gh), s);
        let mut q = Painter::new(gsize.0, gsize.1);
        let mut t = Vec::new();
        let mut first = 0.0;
        for i in 0..21 {
            let t0 = Instant::now();
            let d = q.update(&demo, &fonts, &mut icons, &cat);
            let dt = ms(t0);
            if i == 0 {
                first = dt;
            } else {
                t.push(dt);
            }
            q.update(&[], &fonts, &mut icons, &cat);
            if i == 0 {
                r.check(
                    d.is_some(),
                    format!("scène de démo : {} formes, zone {d:?}", demo.len()),
                );
            }
        }
        let m = median(t);
        r.check(
            m <= 8.0,
            format!(
                "dessin de la scène de démo : médiane {m:.2} ms (≤ 8 ; 1re, icônes décodées : {first:.1} ms)"
            ),
        );
        for w in icons.take_warnings() {
            println!("INFO {w}");
        }

        if o.voir {
            if let Some(d) = p.update(&demo, &fonts, &mut icons, &cat) {
                let _ = send(&mut ov, &mut p, d);
            }
            println!("INFO cadres de démonstration affichés 3 s (absents des captures)");
            ov.show(true);
            pump_for(&mut ov, Duration::from_secs(3));
            ov.show(false);
            ov.pump();
        }

        // 3. contrôle : sans exclusion, le même carré est bien vu (sinon le 1. ne prouve rien).
        // Windows 10 refuse aussi WDA_NONE sur une fenêtre en couches (erreur 8) : on retire
        // WS_EX_LAYERED le temps du changement, puis la fenêtre entière est renvoyée.
        p.update(&square, &fonts, &mut icons, &cat);
        // SAFETY : fenêtre vivante ; styles remis tels quels.
        let unset = unsafe {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as isize);
            let res = SetWindowDisplayAffinity(hwnd, WDA_NONE);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
            res
        };
        let res = send(&mut ov, &mut p, [0, 0, gw, gh]);
        r.check(
            res.is_ok(),
            format!("contrôle : present de toute la fenêtre : {res:?}"),
        );
        let shown = Instant::now();
        ov.show(true);
        match unset {
            Err(e) => r.check(
                false,
                format!("contrôle impossible : WDA_NONE refusé : {e}"),
            ),
            Ok(()) => {
                let seen =
                    watch.watch(&mut ov, SQUARE, Duration::from_secs(1), &magenta_seen, true);
                for (name, o) in SEEN_BY.iter().zip(seen) {
                    match (o.err, o.first_ms) {
                        (Some(e), _) => {
                            r.check(false, format!("contrôle {name} : capture impossible : {e}"))
                        }
                        (None, t) => r.check(
                            t.is_some_and(|t| t < WATCH_MS as f64),
                            format!(
                                "contrôle {name} : sans exclusion, carré vu ({} px) après {} (< {WATCH_MS} ms d'observation du carré exclu)",
                                o.max.magenta,
                                t.map_or("jamais".into(), |t| format!("{t:.0} ms"))
                            ),
                        ),
                    }
                }
                // envoi partiel : le carré glisse de 200 px à droite, seule la zone sale part
                let sq2 = vec![Prim::RoundRect {
                    rect: [moved[0] as f32, moved[1] as f32, 200.0, 200.0],
                    radius: 0.0,
                    fill: Some(MAGENTA),
                    stroke: None,
                }];
                let d = p.update(&sq2, &fonts, &mut icons, &cat);
                let res = d.map_or(Err("zone sale vide".to_string()), |d| {
                    send(&mut ov, &mut p, d)
                });
                let seen = watch.watch(&mut ov, moved, Duration::from_secs(1), &magenta_seen, true);
                let old = watch.counts(SQUARE);
                for ((name, o), old) in SEEN_BY.iter().zip(seen).zip(old) {
                    let old = old.map(|n| n.magenta);
                    r.check(
                        res.is_ok() && o.first_ms.is_some() && old == Ok(0),
                        format!(
                            "envoi partiel {d:?} vu par {name} : nouvelle place {} px, ancienne {old:?}",
                            o.max.magenta
                        ),
                    );
                }
                // contrôle du fond : en WDA_MONITOR (le sens de 0x11 avant le build 19041), le
                // carré devient un pavé noir dans les captures ; le contrôle du 1. doit le voir
                // SAFETY : fenêtre vivante ; styles remis tels quels.
                let mon = unsafe {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex & !WS_EX_LAYERED.0) as isize);
                    let res = SetWindowDisplayAffinity(hwnd, WDA_MONITOR);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
                    res
                };
                let res = send(&mut ov, &mut p, [0, 0, gw, gh]);
                match mon.map_err(|e| e.to_string()).and(res) {
                    Err(e) => r.check(false, format!("contrôle du fond impossible : {e}")),
                    Ok(()) => {
                        let seen = watch.watch(
                            &mut ov,
                            moved,
                            Duration::from_secs(1),
                            &|n: Px| n.black >= SEEN,
                            true,
                        );
                        for ((name, o), b0) in SEEN_BY.iter().zip(seen).zip(before_mv) {
                            r.check(
                                o.err.is_none() && o.max.black > b0.saturating_add(BLACK_TOL),
                                format!(
                                    "contrôle du fond {name} : en WDA_MONITOR, pavé noir détecté ({} noirs, avant {b0}) après {}",
                                    o.max.black,
                                    o.first_ms.map_or("jamais".into(), |t| format!("{t:.0} ms"))
                                ),
                            );
                        }
                    }
                }
            }
        }
        ov.show(false);
        ov.pump();
        println!(
            "INFO overlay affiché {:.0} ms au total (hors --voir : carré magenta 200x200 en (100, 100) puis (300, 100), cadre 400x600)",
            shown_ms + ms(shown)
        );
    }
}
