//! Point d'entrée de `RobRunHelper-rs.exe` (sans console sous Windows).
//!
//! `--selftest` : charge tout sans rien afficher et écrit `selftest.txt` à côté de l'exe (code 0 si
//! la ligne commence par `ok`).
//!
//! `--perf` : l'appli normale, plus les mesures de performance (durées par étape, CPU chaque
//! seconde), écrites dans `perf.txt` à côté de l'exe à la fermeture, avec les seuils de la spec.
//!
//! Options de vérification, sans effet sur l'usage normal :
//! - `--sans-boite` : les messages d'erreur vont sur la sortie d'erreur au lieu d'une boîte ;
//! - `--test-panique` : un fil nommé `analyse` panique, ce qui doit remplir `erreur.txt` (code 1) ;
//! - `--interface-seule` : ouvre la fenêtre sans les contrôles préalables (version Python ouverte,
//!   deuxième lancement) ni mutex, pour regarder l'interface à côté de la version Python ;
//! - `--captures-ui <dossier>` : comme `--interface-seule`, avec des réglages de démonstration
//!   (`<dossier>/settings.json`, réécrit) ; enregistre une image PNG de chaque onglet et des boîtes
//!   de dialogue dans `<dossier>`, puis se ferme ;
//! - `--essai <secondes>` : l'appli complète (capture, analyse, overlay) sans les contrôles
//!   préalables ni mutex et **sans lire le clavier** (F9 et F8 restent à la version Python ouverte),
//!   fermée au bout de `<secondes>` ; sa fenêtre s'ouvre hors de l'écran, sans prendre le premier
//!   plan au jeu ;
//! - `--essai-signalements` (avec `--essai`) : un signalement F8 chaque seconde (images analysées) ;
//! - `--journal <fichier>` : le journal de l'onglet Overlay y est écrit à la fermeture (avec, pour
//!   `--essai`, le résumé des mesures : nombre de captures, d'analyses, durées).
//!
//! Avec `--interface-seule` et `--captures-ui`, aucun fil n'est lancé (ni capture ni overlay).
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    std::process::exit(app::main());
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ROB RUN Helper : Windows uniquement.");
    std::process::exit(1);
}

#[cfg(windows)]
mod app {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use rr_app::msg::{Hub, UiTx};
    use rr_app::perf::{self, PerfTx};
    use std::time::Duration;
    use rr_app::runtime::{Parts, Runtime};
    use rr_app::startup::{
        install_panic_hook, now_stamp, preflight, report_startup_error, set_panic_ui,
    };
    use rr_app::ui::{demo, AppCfg, HelperApp, Tab};
    use rr_core::origins::load_origins;
    use rr_core::paths::{locate, Dirs};
    use rr_core::settings::{import_once, legacy_candidates, load_settings, save_settings, ImportOutcome};
    use rr_core::timers::{default_kinds, Board};
    use rr_vision::Catalog;
    use rr_win::capture::{Grabber, Recovering};
    use rr_win::capture_win::make_grabber;
    use rr_win::focus::{game_in_front, own_window_in_front};
    use rr_win::overlay_win::OverlayWindow;
    use rr_win::single::{python_running, SingleInstance, MUTEX_NAME};
    use rr_win::surface::Surface;
    use rr_win::sys;

    /// La fenêtre est ouverte : une panique ensuite n'est plus un échec du démarrage.
    static UI_STARTED: AtomicBool = AtomicBool::new(false);

    struct Opts {
        quiet: bool,
        /// Fenêtre seule, sans aucun fil.
        ui_only: bool,
        captures: Option<PathBuf>,
        /// Essai : appli complète sans contrôles préalables ni clavier, fermée après ce délai (s).
        essai: Option<f64>,
        journal: Option<PathBuf>,
        perf: bool,
        /// `--essai-signalements` : un signalement (PNG et JSON dans `captures\`) chaque seconde.
        reports: bool,
        /// Dossier de l'exe (réglages de l'ancienne version cherchés à côté).
        exe_dir: PathBuf,
    }

    /// Valeur qui suit l'option `name`.
    fn arg_after<'a>(args: &'a [String], name: &str) -> Option<&'a String> {
        args.iter().position(|a| a == name).and_then(|i| args.get(i + 1))
    }

    pub fn main() -> i32 {
        sys::make_dpi_aware();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let quiet = args.iter().any(|a| a == "--sans-boite");
        let alert = move |text: &str| {
            if quiet {
                eprintln!("ROB RUN Helper : {text}");
            } else {
                sys::alert(text);
            }
        };
        let exe = match std::env::current_exe() {
            Ok(p) => p,
            Err(e) => {
                alert(&format!("ROB RUN Helper n'a pas pu démarrer :\nchemin de l'exe introuvable ({e})"));
                return 1;
            }
        };
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let loc = locate(
            &exe,
            std::env::var_os("RR_DATA_DIR").as_deref(),
            local.as_deref(),
            rr_app::embedded::HASH,
        );
        let dirs = loc.dirs.clone();
        if let Err(e) = std::fs::create_dir_all(&dirs.app) {
            alert(&format!("ROB RUN Helper n'a pas pu démarrer :\ndossier {} impossible à créer ({e})", dirs.app.display()));
            return 1;
        }
        install_panic_hook(dirs.app.clone(), None);
        if loc.unpack {
            if let Err(e) = rr_app::embedded::unpack(&dirs.data) {
                report_startup_error(&dirs.app, &now_stamp(), &e, &alert);
                alert(&format!("ROB RUN Helper n'a pas pu démarrer :\n{e}"));
                return 1;
            }
        }

        if args.iter().any(|a| a == "--test-panique") {
            return test_panic();
        }
        if args.iter().any(|a| a == "--selftest") {
            return run_selftest(&dirs, &loc.exe_dir, quiet);
        }
        let captures = arg_after(&args, "--captures-ui").map(PathBuf::from);
        let opts = Opts {
            quiet,
            ui_only: captures.is_some() || args.iter().any(|a| a == "--interface-seule"),
            captures,
            essai: arg_after(&args, "--essai").and_then(|s| s.parse().ok()),
            journal: arg_after(&args, "--journal").map(PathBuf::from),
            perf: args.iter().any(|a| a == "--perf"),
            reports: args.iter().any(|a| a == "--essai-signalements"),
            exe_dir: loc.exe_dir.clone(),
        };

        match catch_unwind(AssertUnwindSafe(|| run(&dirs, &opts, &alert))) {
            Ok(Ok(code)) => code,
            Ok(Err(e)) => {
                report_startup_error(&dirs.app, &now_stamp(), &e, &alert);
                1
            }
            // panique de l'interface après son ouverture : le crochet l'a déjà consignée
            Err(_) if UI_STARTED.load(Ordering::SeqCst) => 1,
            Err(_) => {
                // Le crochet de panique a déjà écrit le détail ; on signale l'échec comme les autres.
                report_startup_error(
                    &dirs.app,
                    &now_stamp(),
                    "Erreur interne (panique) : détails juste au-dessus.",
                    &alert,
                );
                1
            }
        }
    }

    /// Heure murale (secondes Unix).
    fn wall() -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
    }

    /// Dossier des polices de Windows.
    fn fonts_dir() -> Option<PathBuf> {
        let win = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        Some(win.join("Fonts")).filter(|d| d.is_dir())
    }

    /// Icône de la fenêtre (celle de l'exe).
    fn icon() -> Option<egui::IconData> {
        let img = image::load_from_memory_with_format(include_bytes!("../res/icon.ico"), image::ImageFormat::Ico).ok()?;
        let rgba = img.to_rgba8();
        Some(egui::IconData { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
    }

    /// Contrôles préalables puis fenêtre. `Ok(code)` : sortie normale ou refus déjà annoncé ;
    /// `Err` : échec du démarrage, consigné dans `erreur.txt`.
    fn run(dirs: &Dirs, opts: &Opts, alert: &dyn Fn(&str)) -> Result<i32, String> {
        let instance = if opts.ui_only || opts.essai.is_some() {
            None
        } else {
            let instance = SingleInstance::acquire(MUTEX_NAME);
            if let Err(msg) = preflight(python_running(), instance.is_ok()) {
                alert(&msg);
                return Ok(1);
            }
            Some(instance)
        };

        let data = &dirs.data;
        let cat = Catalog::load(data).map_err(|e| format!("Données illisibles dans {} : {e}", data.display()))?;
        let kinds = default_kinds(data).map_err(|e| format!("Données illisibles dans {} : {e}", data.display()))?;
        let origins = load_origins(data);
        let n_sets = cat.collections().len();

        let (settings_path, imported) = match &opts.captures {
            Some(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| format!("{} : {e}", dir.display()))?;
                let p = dir.join("settings.json");
                save_settings(&p, &demo::settings(wall())).map_err(|e| format!("{} : {e}", p.display()))?;
                (p, ImportOutcome::Fresh)
            }
            None => {
                let p = dirs.app.join("settings.json");
                let imported = import_once(&p, &legacy_candidates(&opts.exe_dir));
                (p, imported)
            }
        };
        let settings = load_settings(&settings_path);
        let mut board = Board::new(kinds.clone(), settings.stations.clone());
        board.mark_finished_silently(wall()); // finis pendant l'absence : « Prêt », sans bip
        let toggle = settings.toggle_key.clone();

        let cat = Arc::new(cat);
        let mut start_log = vec![format!(
            "Overlay collections actif ({n_sets} sets). {toggle} pour le mettre en pause depuis le jeu."
        )];
        if let ImportOutcome::Imported(p) = &imported {
            start_log.push(format!("Réglages repris de {}.", p.display()));
        }
        if let Some(s) = opts.essai {
            start_log.push(format!("Essai : clavier non lu, fermeture dans {s} s."));
        }
        if !opts.ui_only {
            rr_app::runtime::limit_analysis_threads();
            if sys::lower_priority() {
                start_log.push("Priorité basse : le jeu passe toujours avant.".into());
            }
        }
        // fils lancés avec la fenêtre (il leur faut le rafraîchissement d'egui) ; aucun en mode
        // « interface seule »
        let parts = (!opts.ui_only).then(|| win_parts(opts.essai.is_some()));
        let threads_settings = settings.clone();
        let dirs = dirs.clone();
        let captures = opts.captures.clone();
        let essai = opts.essai;
        let journal = opts.journal.clone();
        // mesures : --perf (perf.txt), et l'essai (résumé dans son journal)
        let measure = (opts.perf || opts.essai.is_some()) && !opts.ui_only;
        let perf_file = opts.perf.then(|| dirs.app.join("perf.txt"));
        let reports = opts.reports && opts.essai.is_some();
        let setup = move |ctx: &egui::Context| {
            let (perf_tx, perf_run) = if measure {
                let (t, r) = perf::start(Box::new(sys::process_cpu_seconds), Duration::from_secs(1));
                (t, Some(r))
            } else {
                (PerfTx::off(), None)
            };
            let (tx, rx) = crossbeam_channel::unbounded();
            let rctx = ctx.clone();
            let ui = UiTx::new(tx, Arc::new(move || rctx.request_repaint()));
            set_panic_ui(ui.clone());
            let rt = match parts {
                Some(p) => Runtime::start(cat.clone(), &dirs, &threads_settings, p, ui, perf_tx),
                None => Runtime::from_threads(Hub::channels().0, Vec::new()),
            };
            if reports {
                let ctl = rt.hub.ctl.clone();
                std::thread::spawn(move || {
                    while ctl.send(rr_app::msg::Ctl::Report).is_ok() {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                });
            }
            let mut app = HelperApp::new(AppCfg {
                hub: rt.hub.clone(),
                rx,
                settings,
                settings_path,
                kinds,
                board,
                cat,
                origins: Arc::new(origins),
                system_fonts: fonts_dir(),
                beep: Arc::new(sys::beep),
                read_key: Arc::new(sys::read_key),
                wall: Arc::new(wall),
            });
            for l in &start_log {
                app.log(l);
            }
            let shots = captures.map(|dir| shots::Shots::new(dir, &mut app));
            Shell { app, rt: Some(rt), shots, essai, journal, perf: perf_run, perf_file }
        };

        let options = eframe::NativeOptions {
            viewport: {
                let mut vp = egui::ViewportBuilder::default().with_title("ROB RUN Helper").with_inner_size([960.0, 700.0]).with_min_inner_size([860.0, 620.0]);
                if opts.essai.is_some() {
                    // essai à côté du jeu : fenêtre hors de l'écran et sans prendre le premier plan
                    vp = vp.with_active(false).with_position([-32000.0, -32000.0]);
                }
                match icon() {
                    Some(i) => vp.with_icon(i),
                    None => vp,
                }
            },
            renderer: eframe::Renderer::Glow,
            ..Default::default()
        };
        let res = eframe::run_native(
            "ROB RUN Helper",
            options,
            Box::new(move |cc| {
                let mut shell = setup(&cc.egui_ctx);
                shell.app.apply_theme(&cc.egui_ctx);
                UI_STARTED.store(true, Ordering::SeqCst);
                Ok(Box::new(shell))
            }),
        );
        drop(instance);
        if opts.quiet {
            eprintln!("ROB RUN Helper : fenêtre fermée.");
        }
        res.map(|_| 0).map_err(|e| format!("Fenêtre impossible à ouvrir : {e}"))
    }

    /// Fabriques Win32 des fils. `essai` : clavier jamais lu.
    fn win_parts(essai: bool) -> Parts {
        let (w, h) = sys::screen_size();
        Parts {
            grabber: Box::new(|| Box::new(Recovering::new(make_grabber)) as Box<dyn Grabber>),
            surface: Box::new(move || {
                OverlayWindow::create(w, h).map(|o| Box::new(o) as Box<dyn Surface>)
            }),
            focus: Box::new(game_in_front),
            read_key: if essai { Box::new(|_| false) } else { Box::new(sys::read_key) },
            own_front: Box::new(own_window_in_front),
            screen: (w, h),
            dpi_scale: 1.0,
            system_fonts: fonts_dir(),
        }
    }

    /// La fenêtre eframe autour de l'interface.
    struct Shell {
        app: HelperApp,
        rt: Option<Runtime>,
        shots: Option<shots::Shots>,
        /// `--essai` : fermeture après ce délai (s).
        essai: Option<f64>,
        journal: Option<PathBuf>,
        perf: Option<perf::PerfRun>,
        /// `--perf` : fichier des mesures.
        perf_file: Option<PathBuf>,
    }

    impl eframe::App for Shell {
        fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
            self.app.ui(ui);
            if let Some(s) = &mut self.shots {
                s.step(&mut self.app, ui.ctx());
            }
            if let Some(end) = self.essai {
                let now = ui.ctx().input(|i| i.time);
                if now >= end {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(end - now));
                }
            }
        }

        fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
            if let Some(rt) = self.rt.take() {
                let t = std::time::Instant::now();
                let ok = self.app.on_close(rt);
                if self.journal.is_some() {
                    self.app.log(&format!(
                        "Fils arrêtés : {} en {} ms.",
                        if ok { "oui" } else { "non" },
                        t.elapsed().as_millis()
                    ));
                }
            }
            if let Some(run) = self.perf.take() {
                let mut stats = run.finish();
                stats.push("fil.interface", (sys::thread_cpu_seconds() * 1000.0) as f32);
                stats.push("fil.reconnaissance", rr_app::runtime::recognition_cpu_ms());
                let (w, h) = sys::screen_size();
                let report = format!(
                    "ROB RUN Helper — mesures du {}\nécran {w}x{h}, Windows build {}\n\n{}\nSeuils :\n{}",
                    now_stamp(),
                    sys::windows_build(),
                    stats.summary(),
                    perf::verdicts(&stats)
                );
                if let Some(p) = &self.perf_file {
                    if let Err(e) = std::fs::write(p, &report) {
                        self.app.log(&format!("{} non écrit : {e}", p.display()));
                    }
                }
                if self.journal.is_some() {
                    for l in report.lines() {
                        self.app.log(l);
                    }
                }
            }
            if let Some(p) = &self.journal {
                let mut text = self.app.log_lines().join("\n");
                text.push('\n');
                if let Err(e) = std::fs::write(p, text) {
                    eprintln!("{} : {e}", p.display());
                }
            }
        }
    }

    /// `--captures-ui` : une image par vue, puis fermeture.
    mod shots {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::sync::Arc;

        use super::*;

        const VIEWS: [&str; 5] = ["overlay", "timers", "durees", "sets", "touche"];
        /// Délai avant la capture d'une vue (fondus d'egui terminés), en secondes.
        const SETTLE_S: f64 = 0.8;

        pub struct Shots {
            dir: PathBuf,
            view: usize,
            /// Heure egui de la mise en place de la vue en cours.
            since: Option<f64>,
            saved: Option<Arc<AtomicBool>>,
        }

        impl Shots {
            pub fn new(dir: PathBuf, app: &mut HelperApp) -> Shots {
                for line in [
                    "Overlay exclu des captures (invisible dans OBS).",
                    "Coffre ouvert : 2 grilles, 31 objets, 4 de collection.",
                    "Coffre fermé (écart 58.3).",
                ] {
                    app.log(line);
                }
                Shots { dir, view: 0, since: None, saved: None }
            }

            fn setup(app: &mut HelperApp, view: &str, ctx: &egui::Context) {
                app.durations_cancel();
                match view {
                    "overlay" => app.select_tab(Tab::Overlay),
                    "timers" => app.select_tab(Tab::Timers),
                    "durees" => app.open_durations(),
                    "sets" => {
                        app.offer_sets(Arc::new(demo::shown(app.catalog())));
                        app.select_tab(Tab::Sets);
                    }
                    "touche" => {
                        app.select_tab(Tab::Overlay);
                        app.open_key_dialog();
                    }
                    _ => {}
                }
                ctx.request_repaint();
            }

            pub fn step(&mut self, app: &mut HelperApp, ctx: &egui::Context) {
                ctx.request_repaint();
                if let Some(flag) = &self.saved {
                    if !flag.load(Ordering::SeqCst) {
                        return;
                    }
                    self.saved = None;
                    self.view += 1;
                    self.since = None;
                }
                let Some(view) = VIEWS.get(self.view).copied() else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    return;
                };
                let now = ctx.input(|i| i.time);
                let since = *self.since.get_or_insert_with(|| {
                    Self::setup(app, view, ctx);
                    now
                });
                if now - since < SETTLE_S {
                    return;
                }
                let flag = Arc::new(AtomicBool::new(false));
                self.saved = Some(flag.clone());
                let path = self.dir.join(format!("{view}.png"));
                ctx.request_screenshot(move |img| {
                    save_png(&path, &img);
                    flag.store(true, Ordering::SeqCst);
                });
            }
        }

        fn save_png(path: &std::path::Path, img: &egui::ColorImage) {
            let data: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
            let (w, h) = (img.width() as u32, img.height() as u32);
            if let Err(e) = image::save_buffer(path, &data, w, h, image::ExtendedColorType::Rgba8) {
                eprintln!("{} : {e}", path.display());
            }
        }
    }

    /// `--selftest` : `selftest.txt` à côté de l'exe (pas dans le dossier des données) ; 0 si tout va bien. Sans contrôle préalable
    /// (la version Python peut être ouverte) : rien n'est affiché ni lu au clavier.
    fn run_selftest(dirs: &Dirs, exe_dir: &std::path::Path, quiet: bool) -> i32 {
        let (w, h) = sys::screen_size();
        let probe = move || {
            let o = OverlayWindow::create(w, h)?;
            if o.excluded() {
                Ok(true)
            } else {
                Err(o.exclusion_message().unwrap_or_else(|| "exclusion des captures refusée".into()))
            }
        };
        let s = rr_app::selftest::selftest(dirs, &probe);
        if quiet {
            eprintln!("{s}");
        }
        let path = exe_dir.join("selftest.txt");
        let written = std::fs::write(&path, format!("{s}\n")).is_ok();
        if written && s.starts_with("ok") {
            0
        } else {
            1
        }
    }

    fn test_panic() -> i32 {
        let h = std::thread::Builder::new()
            .name("analyse".into())
            .spawn(|| panic!("panique de test (--test-panique)"));
        match h {
            Ok(h) => {
                let _ = h.join();
            }
            Err(e) => eprintln!("fil de test non créé : {e}"),
        }
        1
    }
}
