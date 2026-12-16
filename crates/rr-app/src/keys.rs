//! Fil des touches (portage de `ui.KeyPoller`) : lit la touche de bascule et F8 toutes les
//! `KEY_POLL_MS` par une fonction injectée (`GetAsyncKeyState` sous Windows : lecture seule, sans
//! hook), seul propriétaire de l'état marche/pause (`Control`), qu'il diffuse à tous.

use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use rr_core::consts::KEY_POLL_MS;
use rr_core::keys::{Control, KeyPoller};

use crate::msg::{Ctl, DispMsg, KeyCmd, UiMsg, UiTx};

/// Ce dont le fil des touches a besoin.
pub struct KeysCtx {
    /// Touche (code virtuel) enfoncée ?
    pub read: Box<dyn Fn(u16) -> bool + Send>,
    /// Une fenêtre de l'appli est au premier plan (saisie d'un nom de poste…) : pas de bascule.
    pub own_front: Box<dyn Fn() -> bool + Send>,
    pub control: Control,
    pub rx: Receiver<KeyCmd>,
    pub ctl: Sender<Ctl>,
    pub disp: Sender<DispMsg>,
    pub ui: UiTx,
}

/// Overlay activé ou mis en pause : analyse, affichage (effacement immédiat) et interface.
fn broadcast(ctx: &KeysCtx, on: bool) {
    let _ = ctx.ctl.send(Ctl::Enabled(on));
    let _ = ctx.disp.send(DispMsg::Enabled(on));
    ctx.ui.send(UiMsg::Enabled(on));
    ctx.ui
        .log(if on { "Overlay activé." } else { "Overlay en pause." });
}

/// Boucle du fil des touches, jusqu'à `KeyCmd::Quit` (ou la fermeture du canal).
pub fn run(mut ctx: KeysCtx) {
    let mut poller = KeyPoller::new(ctx.control.vk);
    let tick = Duration::from_millis(KEY_POLL_MS);
    let mut next = Instant::now() + tick;
    loop {
        match ctx
            .rx
            .recv_timeout(next.saturating_duration_since(Instant::now()))
        {
            Ok(KeyCmd::SetVk(vk)) => {
                ctx.control.vk = vk;
                poller.set_vk(vk, &*ctx.read);
            }
            Ok(KeyCmd::SetEnabled(on)) => {
                if on != ctx.control.enabled {
                    ctx.control.set(on);
                    broadcast(&ctx, on);
                }
            }
            Ok(KeyCmd::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {
                next = Instant::now() + tick;
                let p = poller.poll(&*ctx.read, (ctx.own_front)());
                if p.report {
                    let _ = ctx.ctl.send(Ctl::Report);
                }
                if p.toggled {
                    let on = ctx.control.toggle();
                    broadcast(&ctx, on);
                }
            }
        }
    }
}
