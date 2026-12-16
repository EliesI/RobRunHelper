//! Scène de l'overlay (portage de `overlay.paintEvent`, `_paint_discard` et `_paint_panel`).

use std::path::PathBuf;
use std::sync::OnceLock;

use rr_core::annotate::{fmt_money, Annotation, PanelEntry, Shown, Tint};
use rr_core::scene::{
    scene, FrameStyle, Prim, Rgba, ViewOpts, BADGE_TEXT, BLUE, DISCARD, FRAME_ALPHA, GOLD,
    LISERE_ALPHA, OUTLINE, PANEL_BG, POINT_RING, WHITE,
};
use rr_vision::Catalog;

fn cat() -> &'static Catalog {
    static C: OnceLock<Catalog> = OnceLock::new();
    C.get_or_init(|| {
        let d = std::env::var_os("RR_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../data"));
        Catalog::load(d).unwrap()
    })
}

const ON: ViewOpts = ViewOpts {
    enabled: true,
    show_panel: false,
    inverse: false,
    style: FrameStyle::Lisere,
};

fn ann(rect: [i32; 4], set_ids: Vec<u32>, tint: Tint) -> Annotation {
    Annotation {
        rect,
        tint,
        set_ids,
        item_id: "x".into(),
    }
}

fn entry(k: usize) -> PanelEntry {
    let c = &cat().collections()[k];
    PanelEntry {
        set_id: c.id,
        crate_value: c.crate_value as u32,
        item_ids: c.items.clone(),
        found_ids: vec![c.items[0].clone()],
    }
}

fn with_frame() -> Shown {
    Shown {
        annotations: vec![ann([100, 100, 62, 62], vec![3, 12], Tint::Gold)],
        grid_left: 367.0,
        grids_right: 1100.0,
        ..Shown::empty()
    }
}

/// Champs d'un `RoundRect` : rect, rayon, remplissage, trait.
type Rr = ([f32; 4], f32, Option<Rgba>, Option<(Rgba, f32)>);

fn rrect(p: &Prim) -> Option<Rr> {
    match p {
        Prim::RoundRect {
            rect,
            radius,
            fill,
            stroke,
        } => Some((*rect, *radius, *fill, *stroke)),
        _ => None,
    }
}

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-3)
}

#[test]
fn scene_empty_when_disabled() {
    let mut s = with_frame();
    s.panel = vec![entry(0)];
    let off = ViewOpts {
        enabled: false,
        show_panel: true,
        ..ON
    };
    assert!(scene(&s, &off, (1440, 1080), 1.0, cat()).is_empty());
    // rien à montrer : rien à dessiner
    assert!(scene(&Shown::empty(), &ON, (1440, 1080), 1.0, cat()).is_empty());
}

/// Traits seuls (aucun remplissage), dans l'ordre : (rect, rayon, couleur, largeur).
fn strokes(p: &[Prim]) -> Vec<([f32; 4], f32, Rgba, f32)> {
    p.iter()
        .map(|q| {
            let (r, rad, fill, stroke) = rrect(q).expect("forme arrondie");
            assert_eq!(fill, None, "{q:?}");
            let (c, w) = stroke.unwrap();
            (r, rad, c, w)
        })
        .collect()
}

fn inside(r: [f32; 4], o: [f32; 4]) -> bool {
    r[0] >= o[0] && r[1] >= o[1] && r[0] + r[2] <= o[0] + o[2] && r[1] + r[3] <= o[1] + o[3]
}

fn same_rgb(a: Rgba, b: Rgba) -> bool {
    (a.0, a.1, a.2) == (b.0, b.1, b.2)
}

/// Cadre (le marquage d'origine) : contour sombre, trait coloré de 2 px, pastille du numéro de set.
#[test]
fn scene_cadre() {
    let opts = ViewOpts { style: FrameStyle::Cadre, ..ON };
    let p = scene(&with_frame(), &opts, (1440, 1080), 1.0, cat());
    assert_eq!(p.len(), 4, "{p:#?}");
    let (r, rad, fill, stroke) = rrect(&p[0]).unwrap();
    assert!(close(r, [103.0, 103.0, 56.0, 56.0]), "{r:?}");
    assert_eq!((rad, fill), (5.0, None));
    assert_eq!(stroke, Some((OUTLINE, 4.0)), "contour sombre d'abord");
    let (r2, _, fill2, stroke2) = rrect(&p[1]).unwrap();
    assert_eq!((r2, fill2), (r, None));
    assert_eq!(stroke2, Some((Rgba(GOLD.0, GOLD.1, GOLD.2, FRAME_ALPHA), 2.0)));
    let (b, brad, bfill, bstroke) = rrect(&p[2]).unwrap();
    assert!(close(b, [127.0, 105.0, 30.0, 12.0]), "{b:?}");
    assert_eq!((brad, bfill, bstroke), (6.0, Some(Rgba(GOLD.0, GOLD.1, GOLD.2, FRAME_ALPHA)), None));
    match &p[3] {
        Prim::Text { rect, text, px, bold, color, center } => {
            assert_eq!(text, "3/12");
            assert!(close(*rect, b));
            assert!((px - 7.0 * 96.0 / 72.0).abs() < 1e-3);
            assert!(*bold && *center);
            assert_eq!(*color, BADGE_TEXT);
        }
        o => panic!("{o:?}"),
    }
    // mode inverse : cadre rouge, sans pastille
    let mut s = with_frame();
    s.discard = vec![[200, 300, 62, 124]];
    let p = scene(&s, &ViewOpts { inverse: true, ..opts }, (1440, 1080), 1.0, cat());
    assert_eq!(p.len(), 2, "{p:#?}");
    assert_eq!(rrect(&p[1]).unwrap().3, Some((Rgba(DISCARD.0, DISCARD.1, DISCARD.2, FRAME_ALPHA), 2.0)));
}

/// Liseré fin (défaut) : trait de 1 px en retrait de 2,5, puis une lueur intérieure qui s'éteint ;
/// ni contour sombre, ni pastille, ni texte.
#[test]
fn scene_lisere() {
    assert_eq!(FrameStyle::default(), FrameStyle::Lisere);
    let p = scene(&with_frame(), &ON, (1440, 1080), 1.0, cat());
    let st = strokes(&p);
    assert!(st.len() >= 3, "{p:#?}");
    let (r, rad, c, w) = st[0];
    assert!(close(r, [102.5, 102.5, 57.0, 57.0]), "{r:?}");
    assert_eq!((rad, c, w), (6.0, Rgba(GOLD.0, GOLD.1, GOLD.2, LISERE_ALPHA), 1.0));
    let glow = &st[1..];
    for win in glow.windows(2) {
        assert!(win[1].2 .3 < win[0].2 .3, "lueur décroissante : {glow:?}");
    }
    assert!(glow[0].2 .3 < LISERE_ALPHA);
    for g in glow {
        assert!(same_rgb(g.2, GOLD) && inside(g.0, [100.0, 100.0, 62.0, 62.0]), "{g:?}");
    }
}

/// Halo intérieur : seulement des traits concentriques de la couleur du set, du bord vers le
/// centre, de plus en plus transparents.
#[test]
fn scene_halo() {
    let opts = ViewOpts { style: FrameStyle::Halo, ..ON };
    let p = scene(&with_frame(), &opts, (1440, 1080), 1.0, cat());
    let st = strokes(&p);
    assert!(st.len() >= 5, "{p:#?}");
    assert!(close(st[0].0, [101.0, 101.0, 60.0, 60.0]), "{:?}", st[0].0);
    assert_eq!(st[0].3, 2.0);
    for win in st.windows(2) {
        assert!(win[1].2 .3 < win[0].2 .3, "{st:?}");
        assert!(inside(win[1].0, win[0].0));
    }
    for g in &st {
        assert!(same_rgb(g.2, GOLD), "{g:?}");
    }
    // au moins la moitié du centre de la case reste libre
    let last = st.last().unwrap().0;
    assert!(last[2] >= 31.0, "{last:?}");
}

/// Point : un disque sombre puis le point de 9 px de la couleur du set, en haut à gauche.
#[test]
fn scene_point() {
    let opts = ViewOpts { style: FrameStyle::Point, ..ON };
    let p = scene(&with_frame(), &opts, (1440, 1080), 1.0, cat());
    assert_eq!(p.len(), 2, "{p:#?}");
    let (r, rad, fill, stroke) = rrect(&p[0]).unwrap();
    assert!(close(r, [104.5, 104.5, 12.0, 12.0]), "{r:?}");
    assert_eq!((rad, fill, stroke), (6.0, Some(POINT_RING), None));
    let (r, rad, fill, stroke) = rrect(&p[1]).unwrap();
    assert!(close(r, [106.0, 106.0, 9.0, 9.0]), "{r:?}");
    assert_eq!((rad, fill, stroke), (4.5, Some(GOLD), None));
}

#[test]
fn scene_colors_by_tint() {
    let mut s = with_frame();
    s.annotations[0].tint = Tint::Blue;
    for style in [FrameStyle::Lisere, FrameStyle::Halo] {
        let p = scene(&s, &ViewOpts { style, ..ON }, (1440, 1080), 1.0, cat());
        assert!(strokes(&p).iter().all(|g| same_rgb(g.2, BLUE)), "{style:?}");
    }
    let p = scene(&s, &ViewOpts { style: FrameStyle::Point, ..ON }, (1440, 1080), 1.0, cat());
    assert_eq!(rrect(&p[1]).unwrap().2, Some(BLUE));
}

#[test]
fn scene_inverse_only_discard() {
    let mut s = with_frame();
    s.panel = vec![entry(0)];
    s.discard = vec![[200, 300, 62, 124]];
    for style in [FrameStyle::Lisere, FrameStyle::Halo, FrameStyle::Point, FrameStyle::Cadre] {
        let inv = ViewOpts {
            show_panel: true,
            inverse: true,
            style,
            ..ON
        };
        let p = scene(&s, &inv, (1440, 1080), 1.0, cat());
        assert!(!p.is_empty());
        for q in &p {
            let (r, _, fill, stroke) = rrect(q).unwrap();
            assert!(inside(r, [200.0, 300.0, 62.0, 124.0]), "{style:?} {r:?}");
            let c = fill.or(stroke.map(|x| x.0)).unwrap();
            assert!(c == POINT_RING || c == OUTLINE || same_rgb(c, DISCARD), "{style:?} {c:?}");
        }
    }
    // mode inverse sans objet à jeter : rien
    s.discard.clear();
    let inv = ViewOpts { inverse: true, ..ON };
    assert!(scene(&s, &inv, (1440, 1080), 1.0, cat()).is_empty());
}

#[test]
fn scene_panel_layout() {
    let e = entry(0);
    let s = Shown {
        panel: vec![e.clone()],
        grid_left: 367.0,
        grids_right: 1100.0,
        ..Shown::empty()
    };
    let opts = ViewOpts {
        show_panel: true,
        ..ON
    };
    let p = scene(&s, &opts, (1440, 1080), 1.0, cat());
    let (bg, rad, fill, stroke) = rrect(&p[0]).unwrap();
    assert!(close(bg, [111.0, 497.0, 236.0, 86.0]), "{bg:?}");
    assert_eq!((rad, fill, stroke), (8.0, Some(PANEL_BG), None));
    let texts: Vec<(&String, [f32; 4], f32, Rgba)> = p
        .iter()
        .filter_map(|q| match q {
            Prim::Text {
                text,
                rect,
                px,
                color,
                ..
            } => Some((text, *rect, *px, *color)),
            _ => None,
        })
        .collect();
    let want = format!("Set n° {} — {}", e.set_id, fmt_money(e.crate_value));
    assert_eq!(texts[0].0, &want);
    assert!((texts[0].2 - 12.0).abs() < 1e-3);
    assert_eq!(texts[0].3, GOLD);
    assert!(
        close(texts[0].1, [121.0, 507.0, 216.0, 20.0]),
        "{:?}",
        texts[0].1
    );
    let icons: Vec<(&String, [f32; 4], f32)> = p
        .iter()
        .filter_map(|q| match q {
            Prim::Icon {
                item_id,
                rect,
                opacity,
            } => Some((item_id, *rect, *opacity)),
            _ => None,
        })
        .collect();
    assert_eq!(icons.len(), e.item_ids.len());
    assert!(
        close(icons[0].1, [121.0, 529.0, 24.0, 24.0]),
        "{:?}",
        icons[0].1
    );
    assert!(close(icons[1].1, [175.0, 529.0, 24.0, 24.0]));
    assert_eq!((icons[0].2, icons[1].2), (1.0, 0.35));
    assert_eq!(icons[0].0, &e.item_ids[0]);
}

/// « ×n » blanc 8 pt gras à droite de l'icône d'un objet demandé plusieurs fois.
#[test]
fn scene_panel_quantity() {
    let c = cat()
        .collections()
        .iter()
        .position(|c| c.quantities.iter().any(|&q| q > 1))
        .unwrap();
    let set = &cat().collections()[c];
    let s = Shown {
        panel: vec![entry(c)],
        grid_left: 367.0,
        ..Shown::empty()
    };
    let opts = ViewOpts {
        show_panel: true,
        ..ON
    };
    let p = scene(&s, &opts, (1440, 1080), 1.0, cat());
    let q: Vec<(&String, f32, Rgba, bool)> = p
        .iter()
        .filter_map(|x| match x {
            Prim::Text {
                text,
                px,
                color,
                bold,
                ..
            } if text.starts_with('×') => Some((text, *px, *color, *bold)),
            _ => None,
        })
        .collect();
    let want: Vec<String> = set
        .quantities
        .iter()
        .filter(|&&n| n > 1)
        .map(|n| format!("×{n}"))
        .collect();
    assert_eq!(q.iter().map(|x| x.0.clone()).collect::<Vec<_>>(), want);
    assert!((q[0].1 - 8.0 * 96.0 / 72.0).abs() < 1e-3);
    assert_eq!((q[0].2, q[0].3), (WHITE, true));
}

/// Beaucoup de sets : plusieurs colonnes de `per_col` blocs ; sans grille, contre le bord droit.
#[test]
fn scene_panel_columns_and_right_edge() {
    let n = cat().collections().len().min(20);
    assert!(n > 15);
    let s = Shown {
        panel: (0..n).map(entry).collect(),
        ..Shown::empty()
    };
    let opts = ViewOpts {
        show_panel: true,
        ..ON
    };
    let p = scene(&s, &opts, (1440, 1080), 1.0, cat());
    let (bg, ..) = rrect(&p[0]).unwrap();
    // per_col = (1080 − 40 − 20) / 66 = 15 → 2 colonnes, 15 rangées
    assert!(
        close(bg, [1440.0 - 472.0 - 20.0, 35.0, 472.0, 20.0 + 15.0 * 66.0]),
        "{bg:?}"
    );
}

#[test]
fn scene_panel_hidden_unless_asked() {
    let mut s = with_frame();
    s.panel = vec![entry(0)];
    let p = scene(&s, &ON, (1440, 1080), 1.0, cat());
    assert!(!p.is_empty());
    assert!(p.iter().all(|q| matches!(q, Prim::RoundRect { fill: None, .. })), "{p:#?}");
}

#[test]
fn scene_scales_with_dpi() {
    let mut s = with_frame();
    s.panel = vec![entry(0)];
    let opts = ViewOpts {
        show_panel: true,
        ..ON
    };
    let k = 1.5;
    let p = scene(&s, &opts, (1440, 1080), k, cat());
    // liseré : même objet encadré (rect en pixels physiques), retrait et trait × 1,5
    let (r, rad, _, stroke) = rrect(&p[0]).unwrap();
    assert!(close(r, [103.75, 103.75, 54.5, 54.5]), "{r:?}");
    assert_eq!((rad, stroke.unwrap().1), (9.0, 1.5));
    // point : retrait et taille × 1,5
    let pt = scene(&with_frame(), &ViewOpts { style: FrameStyle::Point, ..ON }, (1440, 1080), k, cat());
    assert!(close(rrect(&pt[1]).unwrap().0, [109.0, 109.0, 13.5, 13.5]));
    // panneau : colonne de 236 × 1,5 = 354, calculé en pixels logiques comme Qt
    let (bg, rad, ..) = p.iter().filter_map(rrect).find(|x| x.2 == Some(PANEL_BG)).unwrap();
    assert!((bg[2] - 354.0).abs() < 1e-3, "{bg:?}");
    assert_eq!(rad, 12.0);
    // 367 / 1,5 = 244 (tronqué) − 236 − 20 = −12 < 10 : contre le bord droit (960 − 256 = 704)
    assert!((bg[0] - 704.0 * 1.5).abs() < 1e-3, "{bg:?}");
    let title_px = p.iter().find_map(|q| match q {
        Prim::Text { text, px, .. } if text.starts_with("Set") => Some(*px),
        _ => None,
    });
    assert!((title_px.unwrap() - 18.0).abs() < 1e-3);
}
