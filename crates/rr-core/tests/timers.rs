use std::collections::BTreeMap;
use std::path::PathBuf;

use indexmap::IndexMap;
use rr_core::timers::{
    card_view, default_kinds, duration_s, fmt_duration, overrides_from, Board, KindSpec, StationState, UpgradeSpec,
};

fn data() -> PathBuf {
    std::env::var_os("RR_DATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("../../../data"))
}

fn kinds() -> IndexMap<String, KindSpec> {
    default_kinds(&data()).unwrap()
}

fn ups(pairs: &[(&str, u32)]) -> BTreeMap<String, u32> {
    pairs.iter().map(|(k, n)| (k.to_string(), *n)).collect()
}

#[test]
fn weed_durations_match_grow_room() {
    let k = kinds();
    let w = &k["weed"];
    assert_eq!(w.label, "Table weed");
    assert_eq!(duration_s(w, &ups(&[])), 3600.0);
    assert_eq!(duration_s(w, &ups(&[("fan", 1)])), 3168.0);
    assert_eq!(duration_s(w, &ups(&[("fan", 1), ("waterPump", 1), ("uvLamp", 1)])), 1800.0);
    let keys: Vec<_> = w.upgrades.iter().map(|u| (u.key.as_str(), u.name.as_str(), u.max)).collect();
    assert_eq!(keys, [("fan", "Fan", 1), ("waterPump", "Water Pump", 1), ("uvLamp", "UV Lamp", 1)]);
    assert_eq!(k.keys().collect::<Vec<_>>(), ["weed", "contraband"]);
}

#[test]
fn contraband_label_printer() {
    let k = kinds();
    let c = &k["contraband"];
    assert_eq!(c.label, "Établi contrebande");
    assert_eq!(duration_s(c, &ups(&[])), 1800.0);
    assert_eq!(duration_s(c, &ups(&[("labelPrinter", 1)])), 1530.0);
    assert_eq!(duration_s(c, &ups(&[("labelPrinter", 2)])), 1260.0);
}

#[test]
fn duration_never_below_one_second() {
    let spec = KindSpec {
        label: "x".into(),
        base_s: 10.0,
        upgrades: vec![UpgradeSpec { key: "a".into(), name: "A".into(), pct: 150.0, max: 1 }],
    };
    assert_eq!(duration_s(&spec, &ups(&[("a", 1)])), 1.0);
}

#[test]
fn start_tick_notifies_once() {
    let mut b = Board::new(kinds(), vec![]);
    let id = b.add("weed").id.clone();
    b.start(&id, 0.0);
    assert_eq!(b.state(&id, 100.0), StationState::Running);
    assert!(b.tick(100.0).is_empty());
    assert_eq!(b.tick(3600.0), vec![id.clone()]);
    assert!(b.tick(3700.0).is_empty());
    assert_eq!(b.state(&id, 3700.0), StationState::Ready);
}

#[test]
fn two_finish_same_second() {
    let mut b = Board::new(kinds(), vec![]);
    let a = b.add("weed").id.clone();
    let c = b.add("weed").id.clone();
    b.start(&a, 0.0);
    b.start(&c, 0.0);
    assert_eq!(b.tick(3600.0).len(), 2);
}

#[test]
fn upgrade_change_does_not_alter_running_timer() {
    let mut b = Board::new(kinds(), vec![]);
    let s = b.add("weed").id.clone();
    b.start(&s, 0.0);
    b.set_upgrade_count(&s, "uvLamp", 1);
    assert_eq!(b.remaining(&s, 0.0), 3600.0);
    b.reset(&s);
    b.start(&s, 0.0);
    assert_eq!(b.remaining(&s, 0.0), 2736.0);
}

#[test]
fn finished_while_closed_is_silent() {
    let mut b = Board::new(kinds(), vec![]);
    let s = b.add("weed").id.clone();
    b.start(&s, 0.0);
    b.mark_finished_silently(7200.0);
    assert!(b.tick(7200.0).is_empty());
    assert_eq!(b.state(&s, 7200.0), StationState::Ready);
}

#[test]
fn default_names_increment() {
    let mut b = Board::new(kinds(), vec![]);
    let names = [b.add("weed").name.clone(), b.add("weed").name.clone(), b.add("contraband").name.clone()];
    assert_eq!(names, ["Table weed 1", "Table weed 2", "Établi contrebande 1"]);
}

#[test]
fn default_name_fills_first_gap() {
    let mut b = Board::new(kinds(), vec![]);
    let first = b.add("weed").id.clone();
    b.add("weed");
    b.remove(&first);
    assert_eq!(b.add("weed").name, "Table weed 1");
}

#[test]
fn reset_remove_rename() {
    let mut b = Board::new(kinds(), vec![]);
    let s = b.add("contraband").id.clone();
    b.rename(&s, "Établi garage");
    b.start(&s, 0.0);
    b.reset(&s);
    assert_eq!(b.state(&s, 10.0), StationState::Idle);
    assert_eq!(b.stations[0].name, "Établi garage");
    b.remove(&s);
    assert!(b.stations.is_empty());
}

#[test]
fn cycle_and_bounds() {
    let mut b = Board::new(kinds(), vec![]);
    let c = b.add("contraband").id.clone();
    let w = b.add("weed").id.clone();
    let cyc: Vec<u32> = (0..3).map(|_| b.cycle_upgrade(&c, "labelPrinter")).collect();
    assert_eq!(cyc, [1, 2, 0]);
    let cyc: Vec<u32> = (0..2).map(|_| b.cycle_upgrade(&w, "fan")).collect();
    assert_eq!(cyc, [1, 0]);
    assert_eq!(b.set_upgrade_count(&c, "labelPrinter", 5), 2);
    assert_eq!(b.set_upgrade_count(&c, "labelPrinter", -1), 0);
    assert!(b.stations[0].upgrades.is_empty());
    assert_eq!(b.duration(&c), 1800.0);
}

#[test]
fn station_id_is_8_hex() {
    let mut b = Board::new(kinds(), vec![]);
    let a = b.add("weed").id.clone();
    let c = b.add("weed").id.clone();
    for id in [&a, &c] {
        assert_eq!(id.len(), 8);
        assert!(id.chars().all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase()), "{id}");
    }
    assert_ne!(a, c);
}

#[test]
fn fmt_duration_cases() {
    assert_eq!(fmt_duration(59.0), "00:59");
    assert_eq!(fmt_duration(3600.0), "1:00:00");
    assert_eq!(fmt_duration(3725.4), "1:02:05");
    assert_eq!(fmt_duration(0.0), "00:00");
}

#[test]
fn card_view_states() {
    let mut b = Board::new(kinds(), vec![]);
    let s = b.add("weed").id.clone();
    let v = card_view(&b, &s, 0.0);
    assert_eq!((v.duration.as_str(), v.status.as_str(), v.progress, v.ready), ("1:00:00", "—", 0.0, false));
    b.start(&s, 0.0);
    let v = card_view(&b, &s, 1800.0);
    assert_eq!((v.status.as_str(), v.ready), ("30:00", false));
    assert!((v.progress - 0.5).abs() < 1e-6);
    let v = card_view(&b, &s, 3600.0);
    assert_eq!((v.status.as_str(), v.progress, v.ready), ("PRÊT", 1.0, true));
    // durée raccourcie après le départ : la part écoulée reste bornée
    b.reset(&s);
    b.start(&s, 0.0);
    b.set_upgrade_count(&s, "fan", 1);
    b.set_upgrade_count(&s, "waterPump", 1);
    b.set_upgrade_count(&s, "uvLamp", 1);
    // restant 3500 s pour une durée de 1800 s : la part écoulée serait négative, bornée à 0
    let v = card_view(&b, &s, 100.0);
    assert_eq!(v.duration, "30:00");
    assert_eq!(v.progress, 0.0);
    assert!(!v.ready);
}

#[test]
fn overrides_only_differences() {
    let k = kinds();
    let none: IndexMap<(String, String), f64> = IndexMap::new();
    let base = |m: f64| IndexMap::from([("weed".to_string(), m), ("contraband".to_string(), 30.0)]);
    let (b, p) = overrides_from(&k, &base(60.0), &none);
    assert!(b.is_empty() && p.is_empty());
    let (b, _) = overrides_from(&k, &base(50.0), &none);
    assert_eq!(b, IndexMap::from([("weed".to_string(), 3000.0)]));
    let pct = |f: f64| IndexMap::from([(("weed".to_string(), "fan".to_string()), f)]);
    let (b, p) = overrides_from(&k, &base(60.0), &pct(12.0));
    assert!(b.is_empty() && p.is_empty());
    let (_, p) = overrides_from(&k, &base(60.0), &pct(20.0));
    assert_eq!(p, IndexMap::from([("weed".to_string(), IndexMap::from([("fan".to_string(), 20.0)]))]));
}
