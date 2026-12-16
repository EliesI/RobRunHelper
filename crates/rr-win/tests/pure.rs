//! Tests Linux de la logique pure de `rr-win`.

use std::cell::Cell;
use std::rc::Rc;

use rr_vision::{Bgr, Gray};
use rr_win::capture::{
    bgra_to_bgr, bgra_to_gray, clamp_region, pick_primary, CaptureError, Grabber, Recovering,
};

// ---------- capture : reprise après panne ----------

/// Faux grabber 4x2 qui casse à sa `break_at`-ième capture (1 = la première).
struct Fake {
    calls: u32,
    break_at: u32,
}

impl Grabber for Fake {
    fn size(&self) -> (u32, u32) {
        (4, 2)
    }
    fn grab(&mut self) -> Result<Bgr, CaptureError> {
        self.calls += 1;
        if self.calls == self.break_at {
            return Err(CaptureError("accès perdu".into()));
        }
        Ok(Bgr::new(4, 2, vec![0; 24]))
    }
    fn grab_region(&mut self, _r: [i32; 4], _wait_ms: u32) -> Result<Option<Gray>, CaptureError> {
        Ok(None)
    }
    fn paced(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "faux"
    }
}

#[test]
fn recovering_recreates_after_failure() {
    let made = Rc::new(Cell::new(0));
    let m = made.clone();
    let mut g = Recovering::new(move || {
        m.set(m.get() + 1);
        Ok(Box::new(Fake {
            calls: 0,
            break_at: 2,
        }) as Box<dyn Grabber>)
    });
    assert!(g.grab().is_ok());
    assert_eq!(made.get(), 1);
    assert_eq!(g.size(), (4, 2));
    assert!(g.grab().is_err());
    assert_eq!(g.failures, 1);
    assert!(g.grab().is_ok());
    assert_eq!(made.get(), 2, "un second grabber a été créé");
    assert_eq!(g.failures, 0);
}

#[test]
fn failures_count_while_broken() {
    let mut g = Recovering::new(|| Err(CaptureError("pas de sortie".into())));
    for _ in 0..3 {
        assert!(g.grab_region([0, 0, 10, 10], 0).is_err());
    }
    assert_eq!(g.failures, 3);
}

// ---------- capture : écran principal ----------

#[test]
fn pick_primary_not_first() {
    let outs = [
        [-1920, 0, 0, 1080],
        [1920, 0, 3840, 1080],
        [0, 0, 1920, 1080],
    ];
    assert_eq!(pick_primary(&outs), Some(2));
}

#[test]
fn pick_primary_none() {
    assert_eq!(pick_primary(&[]), None);
    assert_eq!(pick_primary(&[[1920, 0, 3840, 1080]]), None);
}

// ---------- capture : conversions ----------

/// Générateur pseudo-aléatoire déterministe (LCG), sans dépendance.
fn lcg(seed: &mut u64) -> u8 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    (*seed >> 33) as u8
}

/// Tampon BGRA de `h` lignes de `stride` octets, aléatoire (bourrage compris).
fn random_bgra(h: u32, stride: usize, seed: u64) -> Vec<u8> {
    let mut s = seed;
    (0..stride * h as usize).map(|_| lcg(&mut s)).collect()
}

#[test]
fn bgra_to_gray_matches_to_gray() {
    let (w, h, stride) = (40u32, 25u32, 40 * 4 + 12);
    let src = random_bgra(h, stride, 7);
    let mut bgr = Vec::new();
    for y in 0..h as usize {
        for x in 0..w as usize {
            let p = &src[y * stride + 4 * x..];
            bgr.extend_from_slice(&p[..3]);
        }
    }
    let want = Bgr::new(w, h, bgr).to_gray();
    assert_eq!(bgra_to_gray(&src, w, h, stride), want);
}

#[test]
fn bgra_to_bgr_drops_alpha() {
    // 2x2, stride 12 (4 octets de bourrage par ligne).
    let src = [
        1, 2, 3, 255, 4, 5, 6, 0, 99, 99, 99, 99, //
        7, 8, 9, 10, 10, 11, 12, 13, 99, 99, 99, 99,
    ];
    let img = bgra_to_bgr(&src, 2, 2, 12);
    assert_eq!((img.w, img.h), (2, 2));
    assert_eq!(img.data, vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
}

#[test]
fn clamp_region_cases() {
    let s = (1440, 1080);
    assert_eq!(
        clamp_region([367, 254, 737, 814], s),
        Some([367, 254, 737, 814])
    );
    assert_eq!(
        clamp_region([1300, 1000, 1500, 1200], s),
        Some([1300, 1000, 1440, 1080])
    );
    assert_eq!(clamp_region([-10, -5, 20, 30], s), Some([0, 0, 20, 30]));
    assert_eq!(clamp_region([1500, 0, 1600, 100], s), None);
    assert_eq!(clamp_region([100, 100, 100, 200], s), None);
}

#[test]
fn capture_error_displays_in_french() {
    assert_eq!(
        CaptureError("accès perdu".into()).to_string(),
        "capture : accès perdu"
    );
}

// ---------- premier plan (portage de test_focus.py) ----------

use rr_win::focus::{covers, is_game, FgInfo, SHELL_CLASSES};
use rr_win::single::{is_python_exe, MUTEX_NAME};

const MON: [i32; 4] = [0, 0, 1920, 1080];

fn fg(pid: u32, class: &str, rect: [i32; 4]) -> FgInfo {
    FgInfo {
        pid,
        class: class.into(),
        title: String::new(),
        rect,
        monitor: MON,
    }
}

#[test]
fn covers_borderless() {
    assert!(covers([0, 0, 1920, 1080], MON));
}

#[test]
fn maximized_stops_at_taskbar() {
    assert!(!covers([-8, -8, 1928, 1040], MON)); // zone de travail + bordures
}

#[test]
fn small_window_does_not_cover() {
    assert!(!covers([100, 100, 900, 700], MON));
}

#[test]
fn covers_second_monitor_negative() {
    let mon = [-1920, 0, 0, 1080];
    assert!(covers([-1920, 0, 0, 1080], mon));
    assert!(!covers([0, 0, 1920, 1080], mon));
}

#[test]
fn is_game_none_false() {
    assert!(!is_game(None, 42));
}

#[test]
fn is_game_own_process_false() {
    assert!(!is_game(Some(&fg(42, "RobRunHelperOverlay", MON)), 42));
}

#[test]
fn is_game_shell_false() {
    assert_eq!(SHELL_CLASSES.len(), 4);
    for c in SHELL_CLASSES {
        assert!(!is_game(Some(&fg(7, c, MON)), 42), "{c}");
    }
}

#[test]
fn is_game_fullscreen_other_true() {
    assert!(is_game(Some(&fg(7, "UnityWndClass", MON)), 42));
    assert!(!is_game(
        Some(&fg(7, "UnityWndClass", [-8, -8, 1928, 1040])),
        42
    ));
}

// ---------- instance unique ----------

#[test]
fn is_python_exe_cases() {
    assert!(is_python_exe("RobRunHelper.exe"));
    assert!(is_python_exe("ROBRUNHELPER.EXE"));
    assert!(!is_python_exe("RobRunHelper-rs.exe"));
    assert!(!is_python_exe("rr-diag.exe"));
    assert!(!is_python_exe(""));
}

#[test]
fn mutex_name_is_local() {
    assert_eq!(MUTEX_NAME, r"Local\RobRunHelper-rs");
}

// ---------- dessin de l'overlay ----------

use std::path::PathBuf;

use rr_core::scene::{Prim, Rgba};
use rr_vision::Catalog;
use rr_win::paint::{Fonts, IconCache, Painter};

fn data_dir() -> PathBuf {
    std::env::var_os("RR_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("../../../data"))
}

fn real_catalog() -> Catalog {
    Catalog::load(data_dir()).expect("catalogue RR_DATA")
}

/// Pixel (B, G, R, A) du tampon.
fn px(p: &Painter, x: u32, y: u32) -> [u8; 4] {
    let w = p.size().0;
    let i = ((y * w + x) * 4) as usize;
    p.pixels()[i..i + 4].try_into().unwrap()
}

fn green_frame(x: f32, y: f32) -> Prim {
    Prim::RoundRect {
        rect: [x, y, 40.0, 30.0],
        radius: 5.0,
        fill: None,
        stroke: Some((Rgba(0x6D, 0xFF, 0x7E, 235), 2.0)),
    }
}

fn close(a: u8, b: f32) -> bool {
    (a as f32 - b).abs() <= 2.0
}

#[test]
fn paint_frame_pixels() {
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let mut p = Painter::new(200, 100);
    assert_eq!(p.size(), (200, 100));
    assert_eq!(p.pixels().len(), 200 * 100 * 4);
    p.update(&[green_frame(10.0, 10.0)], &fonts, &mut icons, &cat);
    // bord gauche, à mi-hauteur : le trait de 2 px centré sur x = 10 couvre les pixels 9 et 10
    let a = 235.0 / 255.0;
    let e = px(&p, 10, 25);
    assert!(
        close(e[0], 0x7E as f32 * a)
            && close(e[1], 0xFF as f32 * a)
            && close(e[2], 0x6D as f32 * a)
            && close(e[3], 235.0),
        "bord {e:?}"
    );
    assert_eq!(px(&p, 30, 25), [0, 0, 0, 0], "le centre reste transparent");
    assert_eq!(px(&p, 5, 25), [0, 0, 0, 0], "hors du cadre");
}

#[test]
fn paint_dirty_union() {
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let mut p = Painter::new(300, 200);
    // bornes du cadre A : [10-1, 10-1, 50+1, 40+1], plus 2 px de marge
    let a = p.update(&[green_frame(10.0, 10.0)], &fonts, &mut icons, &cat);
    assert_eq!(a, Some([7, 7, 53, 43]));
    p.presented();
    let ab = p.update(&[green_frame(100.0, 50.0)], &fonts, &mut icons, &cat);
    assert_eq!(ab, Some([7, 7, 143, 83]), "union de A et de B");
    p.presented();
    assert_eq!(px(&p, 10, 25), [0, 0, 0, 0], "A effacé");
    assert_ne!(px(&p, 100, 65), [0, 0, 0, 0], "B dessiné");
    let b = p.update(&[], &fonts, &mut icons, &cat);
    assert_eq!(b, Some([97, 47, 143, 83]), "zone de B seule");
    assert!(p.pixels().iter().all(|&v| v == 0), "B remis à 0");
}

#[test]
fn paint_dirty_clamped_to_buffer() {
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let mut p = Painter::new(60, 40);
    let d = p.update(&[green_frame(30.0, 20.0)], &fonts, &mut icons, &cat);
    assert_eq!(d, Some([27, 17, 60, 40]));
}

#[test]
fn paint_nothing_twice_is_none() {
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let mut p = Painter::new(100, 100);
    assert_eq!(p.update(&[], &fonts, &mut icons, &cat), None);
    assert_eq!(p.update(&[], &fonts, &mut icons, &cat), None);
    // même scène deux fois : rien à refaire
    assert!(p
        .update(&[green_frame(10.0, 10.0)], &fonts, &mut icons, &cat)
        .is_some());
    p.presented();
    assert_eq!(
        p.update(&[green_frame(10.0, 10.0)], &fonts, &mut icons, &cat),
        None
    );
}

#[test]
fn paint_dirty_kept_until_presented() {
    // zone non envoyée (overlay caché, present en échec) : jamais perdue
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let mut p = Painter::new(300, 200);
    let a = Some([7, 7, 53, 43]);
    let fa = [green_frame(10.0, 10.0)];
    let fb = [green_frame(100.0, 50.0)];
    assert_eq!(p.update(&fa, &fonts, &mut icons, &cat), a);
    // sans presented() : la zone de A reste due, même scène ou scène vide
    assert_eq!(p.update(&fa, &fonts, &mut icons, &cat), a);
    assert_eq!(p.update(&[], &fonts, &mut icons, &cat), a);
    assert_eq!(
        p.update(&fb, &fonts, &mut icons, &cat),
        Some([7, 7, 143, 83])
    );
    p.presented();
    assert_eq!(p.update(&fb, &fonts, &mut icons, &cat), None);
    assert_eq!(
        p.update(&[], &fonts, &mut icons, &cat),
        Some([97, 47, 143, 83])
    );
}

/// Bornes (gauche, haut, droite, bas exclus) des pixels non transparents.
fn ink_bounds(p: &Painter) -> Option<[u32; 4]> {
    let (w, h) = p.size();
    let mut b: Option<[u32; 4]> = None;
    for y in 0..h {
        for x in 0..w {
            if px(p, x, y)[3] != 0 {
                let v = b.get_or_insert([x, y, x + 1, y + 1]);
                *v = [v[0].min(x), v[1].min(y), v[2].max(x + 1), v[3].max(y + 1)];
            }
        }
    }
    b
}

#[test]
fn paint_badge_text_inside() {
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let badge = [50.0, 40.0, 24.0, 12.0];
    let text = Prim::Text {
        rect: badge,
        text: "12".into(),
        px: 7.0 * 96.0 / 72.0,
        bold: true,
        color: Rgba(20, 20, 20, 255),
        center: true,
    };
    // le texte seul : de l'encre, toute dans la pastille, à peu près centrée
    let mut p = Painter::new(120, 80);
    p.update(std::slice::from_ref(&text), &fonts, &mut icons, &cat);
    let b = ink_bounds(&p).expect("texte dessiné");
    assert!(
        b[0] >= 50 && b[1] >= 40 && b[2] <= 74 && b[3] <= 52,
        "{b:?}"
    );
    let (cx, cy) = ((b[0] + b[2]) as f32 / 2.0, (b[1] + b[3]) as f32 / 2.0);
    assert!(
        (cx - 62.0).abs() <= 1.5 && (cy - 46.0).abs() <= 1.5,
        "centre {cx},{cy}"
    );
    // pastille + texte : rien hors de la pastille, le texte assombrit l'intérieur
    let mut p = Painter::new(120, 80);
    let fill = Prim::RoundRect {
        rect: badge,
        radius: 6.0,
        fill: Some(Rgba(0x6D, 0xFF, 0x7E, 235)),
        stroke: None,
    };
    p.update(&[fill, text], &fonts, &mut icons, &cat);
    let b = ink_bounds(&p).unwrap();
    assert!(
        b[0] >= 50 && b[1] >= 40 && b[2] <= 74 && b[3] <= 52,
        "{b:?}"
    );
    let dark = (50..74)
        .flat_map(|x| (40..52).map(move |y| (x, y)))
        .filter(|&(x, y)| px(&p, x, y)[1] < 120)
        .count();
    assert!(dark >= 5, "pixels de texte : {dark}");
}

#[test]
fn paint_text_left_aligned() {
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let mut p = Painter::new(300, 60);
    let t = Prim::Text {
        rect: [20.0, 10.0, 250.0, 20.0],
        text: "Set n° 12 — 500 000 $ ×2".into(),
        px: 12.0,
        bold: true,
        color: Rgba(255, 255, 255, 255),
        center: false,
    };
    p.update(&[t], &fonts, &mut icons, &cat);
    let b = ink_bounds(&p).expect("texte dessiné");
    assert!(b[0] >= 20 && b[0] <= 22, "aligné à gauche : {b:?}");
    assert!(b[1] >= 10 && b[3] <= 30, "dans la hauteur du rect : {b:?}");
    assert!(b[2] > 150, "toute la ligne : {b:?}");
}

/// Dossier de données temporaire : `items.json` avec un objet `x` dont l'icône est `file`.
fn temp_data(name: &str, file: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rr-win-{}-{name}", std::process::id()));
    std::fs::create_dir_all(d.join("icons")).unwrap();
    std::fs::write(
        d.join("items.json"),
        format!(
            r#"{{"items":[{{"id":"x","name":"X","icon":"icons/{file}","iconSize":[2,1],"rarity":null}}]}}"#
        ),
    )
    .unwrap();
    std::fs::write(d.join("collections.json"), r#"{"collections":[]}"#).unwrap();
    d
}

#[test]
fn icon_cache_keeps_aspect() {
    let d = temp_data("aspect", "x.webp");
    image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 0, 0, 255]))
        .save(d.join("icons/x.webp"))
        .unwrap();
    let cat = Catalog::load(&d).unwrap();
    let mut icons = IconCache::new(24);
    let pm = icons.get(&cat, "x").expect("icône lue");
    assert_eq!((pm.width(), pm.height()), (24, 12));
    // dessinée calée en haut à gauche, à mi-opacité, en BGRA
    let fonts = Fonts::load(None);
    let mut p = Painter::new(60, 60);
    let icon = Prim::Icon {
        item_id: "x".into(),
        rect: [10.0, 10.0, 24.0, 24.0],
        opacity: 0.5,
    };
    p.update(&[icon], &fonts, &mut icons, &cat);
    let e = px(&p, 15, 15);
    assert!(
        e[0] == 0 && close(e[2], 127.5) && close(e[3], 127.5),
        "{e:?}"
    );
    assert_eq!(
        px(&p, 15, 25),
        [0, 0, 0, 0],
        "sous l'icône de 12 px de haut"
    );
    assert!(icons.take_warnings().is_empty());
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn icon_cache_scales_to_rect() {
    // icône en cache à 24 px, dessinée dans un rect de 48 : agrandie, proportions gardées
    let d = temp_data("scale", "x.webp");
    image::RgbaImage::from_pixel(2, 1, image::Rgba([255, 0, 0, 255]))
        .save(d.join("icons/x.webp"))
        .unwrap();
    let cat = Catalog::load(&d).unwrap();
    let (fonts, mut icons, mut p) = (Fonts::load(None), IconCache::new(24), Painter::new(80, 80));
    let icon = Prim::Icon {
        item_id: "x".into(),
        rect: [0.0, 0.0, 48.0, 48.0],
        opacity: 1.0,
    };
    p.update(&[icon], &fonts, &mut icons, &cat);
    assert_eq!(ink_bounds(&p), Some([0, 0, 48, 24]));
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn icon_cache_bad_file_warns_once() {
    let d = temp_data("bad", "x.webp");
    std::fs::write(d.join("icons/x.webp"), b"pas une image").unwrap();
    let cat = Catalog::load(&d).unwrap();
    let mut icons = IconCache::new(24);
    assert!(icons.get(&cat, "x").is_none());
    assert!(icons.get(&cat, "x").is_none());
    assert!(icons.get(&cat, "inconnu").is_none());
    let w = icons.take_warnings();
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w[0].contains('x'), "{w:?}");
    assert!(icons.get(&cat, "x").is_none());
    assert!(
        icons.take_warnings().is_empty(),
        "un seul message par icône"
    );
    std::fs::remove_dir_all(d).ok();
}

#[test]
fn icon_cache_real_icons_fit() {
    let cat = real_catalog();
    let mut icons = IconCache::new(24);
    for it in cat.items().iter().take(20) {
        let pm = icons.get(&cat, &it.id).expect("icône réelle lisible");
        assert_eq!(pm.width().max(pm.height()), 24, "{}", it.id);
    }
    assert!(icons.take_warnings().is_empty());
}

#[test]
fn fonts_embedded_and_system_fallback() {
    assert_eq!(Fonts::load(None).name(), "Liberation Sans");
    // dossier sans segoeuib.ttf : police embarquée
    assert_eq!(
        Fonts::load(Some(&std::env::temp_dir())).name(),
        "Liberation Sans"
    );
}

#[test]
fn paint_real_scene() {
    let (fonts, cat) = (Fonts::load(None), real_catalog());
    let mut icons = IconCache::new(24);
    let mut p = Painter::new(1440, 1080);
    let sc = rr_win::paint::demo_scene(&cat, (1440, 1080), 1.0);
    assert!(
        sc.iter().any(|p| matches!(p, Prim::Icon { .. })),
        "panneau avec icônes"
    );
    let t = std::time::Instant::now();
    let d = p.update(&sc, &fonts, &mut icons, &cat).expect("zone sale");
    eprintln!(
        "scène réelle : {} formes, {:?} (debug), zone {d:?}",
        sc.len(),
        t.elapsed()
    );
    assert!(icons.take_warnings().is_empty());
    assert!(ink_bounds(&p).is_some());
    // tout ce qui est dessiné est dans la zone sale
    let b = ink_bounds(&p).unwrap();
    assert!(
        b[0] as i32 >= d[0] && b[1] as i32 >= d[1] && b[2] as i32 <= d[2] && b[3] as i32 <= d[3]
    );
    // planche à l'œil : RR_PAINT_PNG=chemin.png (composée sur un fond gris)
    if let Some(out) = std::env::var_os("RR_PAINT_PNG") {
        let (w, h) = p.size();
        let mut img = image::RgbImage::new(w, h);
        for (i, px) in img.pixels_mut().enumerate() {
            let s = &p.pixels()[i * 4..i * 4 + 4];
            let bg = 90u32 * (255 - s[3] as u32) / 255;
            *px = image::Rgb([
                (s[2] as u32 + bg) as u8,
                (s[1] as u32 + bg) as u8,
                (s[0] as u32 + bg) as u8,
            ]);
        }
        img.save(out).unwrap();
    }
}

// ---------- surface de l'overlay ----------

use rr_win::surface::{exclusion_message, exclusion_supported, WDA_EXCLUDEFROMCAPTURE};

#[test]
fn exclusion_supported_from_19041() {
    assert!(!exclusion_supported(18363));
    assert!(!exclusion_supported(0), "build inconnu : pas d'exclusion");
    assert!(exclusion_supported(19041));
    assert!(exclusion_supported(22631));
    assert_eq!(WDA_EXCLUDEFROMCAPTURE, 0x11);
}

#[test]
fn exclusion_message_cases() {
    let old = exclusion_message(0, 18363);
    assert!(old.contains("18363") && old.contains("19041"), "{old}");
    let refused = exclusion_message(8, 19045);
    assert!(
        refused.contains("erreur 8") && refused.contains("19045"),
        "{refused}"
    );
    for m in [old, refused] {
        assert!(m.contains("jamais affiché"), "{m}");
    }
}
