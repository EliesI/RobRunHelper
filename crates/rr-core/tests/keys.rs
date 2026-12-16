use std::cell::RefCell;
use std::collections::HashSet;

use rr_core::keys::{Capture, Control, KeyCapture, KeyEdge, KeyPoller, Poll, VK_ESCAPE, VK_F8};

const F9: u16 = 0x78;
const F10: u16 = 0x79;

/// Clavier simulé : ensemble des touches enfoncées.
struct Keys(RefCell<HashSet<u16>>);

impl Keys {
    fn new() -> Keys {
        Keys(RefCell::new(HashSet::new()))
    }
    fn set(&self, down: &[u16]) {
        *self.0.borrow_mut() = down.iter().copied().collect();
    }
    fn read(&self) -> impl Fn(u16) -> bool + '_ {
        move |vk| self.0.borrow().contains(&vk)
    }
}

#[test]
fn toggle_and_set() {
    let mut c = Control::new(F9);
    assert!(c.enabled);
    assert!(!c.toggle());
    assert!(!c.enabled);
    c.set(true);
    assert!(c.enabled);
    assert_eq!(c.vk, F9);
}

#[test]
fn held_key_fires_once() {
    let mut e = KeyEdge::new();
    let got: Vec<bool> = [true, true, true, false, true].iter().map(|&d| e.pressed(d, false)).collect();
    assert_eq!(got, [true, false, false, false, true]);
}

#[test]
fn suppressed_press_never_fires() {
    let mut e = KeyEdge::new();
    assert!(!e.pressed(true, true));
    assert!(!e.pressed(true, false)); // toujours le même appui, commencé pendant la saisie
    assert!(!e.pressed(false, false)); // relâché : rien
    assert!(e.pressed(true, false)); // nouvel appui
}

fn run(p: &mut KeyPoller, k: &Keys, down: &[u16], suppressed: bool) -> Poll {
    k.set(down);
    p.poll(&k.read(), suppressed)
}

#[test]
fn poller_toggle_once_per_press() {
    let k = Keys::new();
    let mut p = KeyPoller::new(F9);
    let got: Vec<bool> = [&[F9][..], &[F9], &[], &[F9]].iter().map(|d| run(&mut p, &k, d, false).toggled).collect();
    assert_eq!(got, [true, false, false, true]);
}

#[test]
fn poller_ignored_when_app_focused() {
    let k = Keys::new();
    let mut p = KeyPoller::new(F9);
    assert!(!run(&mut p, &k, &[F9], true).toggled);
    assert!(!run(&mut p, &k, &[], true).toggled);
}

#[test]
fn poller_f8_request_taken_once() {
    let k = Keys::new();
    let mut p = KeyPoller::new(F9);
    let reports: Vec<bool> = [&[VK_F8][..], &[VK_F8], &[]].iter().map(|d| run(&mut p, &k, d, false).report).collect();
    assert_eq!(reports, [true, false, false]);
}

#[test]
fn poller_f8_never_suppressed() {
    let k = Keys::new();
    let mut p = KeyPoller::new(F9);
    let r = run(&mut p, &k, &[VK_F8], true);
    assert!(r.report && !r.toggled);
}

#[test]
fn poller_key_change_does_not_toggle_on_held_key() {
    // touche choisie dans « Changer… » encore enfoncée quand elle devient la touche de bascule
    let k = Keys::new();
    let mut p = KeyPoller::new(F9);
    assert!(!run(&mut p, &k, &[F10], false).toggled);
    p.set_vk(F10, &k.read());
    assert!(!run(&mut p, &k, &[F10], false).toggled);
    assert!(!run(&mut p, &k, &[], false).toggled);
    assert!(run(&mut p, &k, &[F10], false).toggled);
}

#[test]
fn capture_ignores_keys_held_at_open() {
    let k = Keys::new();
    k.set(&[0x41, F9]);
    let mut cap = KeyCapture::new(&k.read());
    assert_eq!(cap.poll(&k.read()), None);
    k.set(&[]);
    assert_eq!(cap.poll(&k.read()), None);
    k.set(&[0x41]);
    assert_eq!(cap.poll(&k.read()), Some(Capture::Key("A")));
}

#[test]
fn capture_f8_refused() {
    let k = Keys::new();
    let mut cap = KeyCapture::new(&k.read());
    k.set(&[VK_F8]);
    assert_eq!(cap.poll(&k.read()), Some(Capture::Refused));
    assert_eq!(cap.poll(&k.read()), None); // tenue : refusée une seule fois
    k.set(&[VK_F8, F10]);
    assert_eq!(cap.poll(&k.read()), Some(Capture::Key("F10")));
}

#[test]
fn capture_escape_cancels() {
    let k = Keys::new();
    let mut cap = KeyCapture::new(&k.read());
    k.set(&[VK_ESCAPE]);
    assert_eq!(cap.poll(&k.read()), Some(Capture::Cancelled));
}

#[test]
fn capture_letter() {
    let k = Keys::new();
    let mut cap = KeyCapture::new(&k.read());
    assert_eq!(cap.poll(&k.read()), None);
    k.set(&[0x41]);
    assert_eq!(cap.poll(&k.read()), Some(Capture::Key("A")));
}

#[test]
fn capture_ignores_unlisted_keys() {
    let k = Keys::new();
    let mut cap = KeyCapture::new(&k.read());
    k.set(&[0x10, 0x20]); // Maj, Espace : pas dans KEY_NAMES
    assert_eq!(cap.poll(&k.read()), None);
}
