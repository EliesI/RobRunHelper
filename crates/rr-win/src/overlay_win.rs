//! Fenêtre overlay Win32 : en couches (alpha par pixel), toujours devant, traversable à la souris,
//! sans bouton dans la barre des tâches, et exclue des captures. Toute décision testable est dans
//! `surface` ; le tampon vient du `Painter`.
//!
//! À créer et utiliser dans un seul fil (celui qui pompe ses messages).

use std::time::{Duration, Instant};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{
    GetLastError, COLORREF, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT,
    RECT, SIZE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, SelectObject,
    AC_SRC_ALPHA, AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
    HBITMAP, HDC, HGDIOBJ,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetLayeredWindowAttributes,
    GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect, IsIconic, IsWindowVisible,
    PeekMessageW, RegisterClassExW, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, UpdateLayeredWindowIndirect, GWL_EXSTYLE, HTTRANSPARENT,
    HWND_TOPMOST, MSG, PM_REMOVE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, UPDATELAYEREDWINDOWINFO, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_EX_STYLE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::paint::Painter;
use crate::surface::{exclusion_message, exclusion_supported, Surface};
use crate::sys::windows_build;

const CLASS: PCWSTR = w!("RobRunHelperOverlay");

/// Styles étendus de l'overlay, sans `WS_EX_LAYERED` (ajouté après l'exclusion des captures).
pub const EX_STYLE: WINDOW_EX_STYLE = WINDOW_EX_STYLE(
    WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0,
);

/// Écart minimal entre deux recréations de la fenêtre après un refus de Windows.
const REBUILD_EVERY: Duration = Duration::from_secs(2);

/// Clics et survol traversent la fenêtre.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    // SAFETY : traitement par défaut des autres messages de notre fenêtre.
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Code Win32 d'une erreur `windows` (HRESULT `0x8007xxxx`), sinon le HRESULT entier.
fn win32_code(e: &windows::core::Error) -> u32 {
    let hr = e.code().0 as u32;
    if hr & 0xFFFF_0000 == 0x8007_0000 {
        hr & 0xFFFF
    } else {
        hr
    }
}

/// Enregistre la classe de la fenêtre (sans effet si elle l'est déjà).
unsafe fn register_class() -> Result<HINSTANCE, String> {
    // SAFETY : appels Win32 sur des structures locales.
    unsafe {
        let inst: HINSTANCE = GetModuleHandleW(None)
            .map_err(|e| format!("GetModuleHandleW : {e}"))?
            .into();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(format!(
                "RegisterClassExW : {}",
                windows::core::Error::from_thread()
            ));
        }
        Ok(inst)
    }
}

/// Fenêtre neuve : (poignée, exclue des captures, erreur d'exclusion).
type Made = (HWND, bool, Option<(u32, u32)>);

/// Fenêtre (cachée) de `size` en (0, 0) : exclusion des captures posée avant `WS_EX_LAYERED`
/// (Windows 10 la refuse sur une fenêtre déjà en couches, erreur 8), puis relue. Rend (fenêtre,
/// exclue, erreur d'exclusion).
unsafe fn make_window(
    inst: HINSTANCE,
    size: (i32, i32),
) -> Result<Made, String> {
    // SAFETY : fenêtre de notre classe, détruite par l'appelant.
    unsafe {
        let hwnd = CreateWindowExW(
            EX_STYLE,
            CLASS,
            w!("ROB RUN Helper (overlay)"),
            WS_POPUP,
            0,
            0,
            size.0,
            size.1,
            None,
            None,
            Some(inst),
            None,
        )
        .map_err(|e| format!("CreateWindowExW : {e}"))?;

        let build = windows_build();
        let mut exclusion_error = None;
        if !exclusion_supported(build) {
            exclusion_error = Some((0, build));
        } else if let Err(e) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) {
            exclusion_error = Some((win32_code(&e), build));
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (EX_STYLE.0 | WS_EX_LAYERED.0) as isize);
        let mut excluded = false;
        if exclusion_error.is_none() {
            let mut cur = 0u32;
            match GetWindowDisplayAffinity(hwnd, &mut cur) {
                Ok(()) if cur == WDA_EXCLUDEFROMCAPTURE.0 => excluded = true,
                Ok(()) => exclusion_error = Some((0, build)),
                Err(e) => exclusion_error = Some((win32_code(&e), build)),
            }
        }
        Ok((hwnd, excluded, exclusion_error))
    }
}

/// L'overlay plein écran, en (0, 0).
pub struct OverlayWindow {
    hwnd: HWND,
    inst: HINSTANCE,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    /// Pixels du DIB (BGRA prémultiplié, de haut en bas), `size.0 × size.1 × 4` octets.
    bits: *mut u8,
    /// Taille de la fenêtre (et du DIB) : `w × (h − 1)`.
    size: (i32, i32),
    excluded: bool,
    exclusion_error: Option<(u32, u32)>,
    /// Aucun `present` encore : le premier envoie toute la fenêtre.
    first: bool,
    /// Dernier `show` demandé : une fenêtre recréée est remise dans cet état.
    shown: bool,
    /// Dernière recréation de la fenêtre après un refus de Windows.
    last_rebuild: Option<Instant>,
    /// Remarques pour le journal ([`Surface::take_notes`]).
    notes: Vec<String>,
}

impl OverlayWindow {
    /// Crée la fenêtre (cachée) pour un écran de `w × h` pixels physiques. Elle fait 1 px de moins
    /// en hauteur : sinon Windows la prend pour une appli plein écran.
    pub fn create(w: i32, h: i32) -> Result<OverlayWindow, String> {
        if w <= 0 || h <= 1 {
            return Err(format!("taille d'overlay invalide {w}x{h}"));
        }
        let size = (w, h - 1);
        // SAFETY : classe, fenêtre, contexte et DIB libérés dans `Drop` (ou ici en cas d'échec).
        unsafe {
            let inst = register_class()?;
            let (hwnd, excluded, exclusion_error) = make_window(inst, size)?;
            let mem = CreateCompatibleDC(None);
            if mem.is_invalid() {
                let _ = DestroyWindow(hwnd);
                return Err("CreateCompatibleDC a échoué".into());
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: size.0,
                    biHeight: -size.1, // lignes de haut en bas, comme le Painter
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let bmp = match CreateDIBSection(Some(mem), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) if !bits.is_null() => b,
                r => {
                    if let Ok(b) = r {
                        let _ = DeleteObject(b.into());
                    }
                    let _ = DeleteDC(mem);
                    let _ = DestroyWindow(hwnd);
                    return Err("CreateDIBSection a échoué".into());
                }
            };
            let old = SelectObject(mem, bmp.into());
            Ok(OverlayWindow {
                hwnd,
                inst,
                mem,
                bmp,
                old,
                bits: bits as *mut u8,
                size,
                excluded,
                exclusion_error,
                first: true,
                shown: false,
                last_rebuild: None,
                notes: Vec::new(),
            })
        }
    }

    /// Poignée de la fenêtre (diagnostic, comparaisons avec `WindowFromPoint`).
    pub fn hwnd_raw(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Taille de la fenêtre : `w × (h − 1)`.
    pub fn size(&self) -> (i32, i32) {
        self.size
    }

    /// Échelle DPI de l'écran de la fenêtre (`dpi / 96`, 1 si inconnu).
    pub fn dpi_scale(&self) -> f32 {
        // SAFETY : fenêtre valide tant que `self` vit.
        let dpi = unsafe { GetDpiForWindow(self.hwnd) };
        if dpi == 0 {
            1.0
        } else {
            dpi as f32 / 96.0
        }
    }

    /// Si l'exclusion a échoué : (code d'erreur Win32, 0 si non tentée ou relue différente ; build).
    pub fn exclusion_error(&self) -> Option<(u32, u32)> {
        self.exclusion_error
    }

    /// Message pour l'utilisateur si l'overlay ne sera jamais affiché.
    pub fn exclusion_message(&self) -> Option<String> {
        self.exclusion_error
            .map(|(code, build)| exclusion_message(code, build))
    }

    /// Styles étendus actuels (diagnostic).
    pub fn ex_style(&self) -> u32 {
        // SAFETY : fenêtre valide tant que `self` vit.
        unsafe { GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) as u32 }
    }

    /// Diagnostic : la fenêtre perd son style « en couches », comme si Windows le lui retirait.
    pub fn break_for_test(&mut self) {
        // SAFETY : fenêtre valide tant que `self` vit.
        unsafe { SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, EX_STYLE.0 as isize) };
    }

    fn dib(&mut self) -> &mut [u8] {
        let n = self.size.0 as usize * self.size.1 as usize * 4;
        // SAFETY : le DIB fait `w × h × 4` octets et vit tant que `self`.
        unsafe { std::slice::from_raw_parts_mut(self.bits, n) }
    }

    /// Copie la zone `r` du tampon du `Painter` dans le DIB.
    fn copy(&mut self, p: &Painter, r: [i32; 4]) {
        let (ww, pw) = (self.size.0 as usize, p.size().0 as usize);
        let src = p.pixels();
        let (x0, x1) = (r[0] as usize * 4, r[2] as usize * 4);
        let (sw, dw) = (pw * 4, ww * 4);
        let dib = self.dib();
        for y in r[1] as usize..r[3] as usize {
            dib[y * dw + x0..y * dw + x1].copy_from_slice(&src[y * sw + x0..y * sw + x1]);
        }
    }

    /// Envoie le DIB à la fenêtre : la zone `dirty`, ou toute la fenêtre si `None`.
    fn update(&self, dirty: Option<[i32; 4]>) -> Result<(), String> {
        let (ww, wh) = self.size;
        let origin = POINT { x: 0, y: 0 };
        let sz = SIZE { cx: ww, cy: wh };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let rect = dirty.map(|r| RECT {
            left: r[0],
            top: r[1],
            right: r[2],
            bottom: r[3],
        });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: std::mem::size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: HDC::default(),
            pptDst: &origin,
            psize: &sz,
            hdcSrc: self.mem,
            pptSrc: &origin,
            crKey: COLORREF(0),
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: rect.as_ref().map_or(std::ptr::null(), |r| r as *const RECT),
        };
        // SAFETY : structures locales valides pendant l'appel ; DIB sélectionné dans `mem`.
        unsafe {
            let _ = GdiFlush();
            if UpdateLayeredWindowIndirect(self.hwnd, &info).as_bool() {
                Ok(())
            } else {
                Err(format!(
                    "UpdateLayeredWindowIndirect : {}",
                    windows::core::Error::from_thread()
                ))
            }
        }
    }

    /// État de la fenêtre, pour comprendre un refus de Windows.
    fn diagnose(&self) -> String {
        // SAFETY : fenêtre valide tant que `self` vit ; structures locales.
        unsafe {
            let mut rc = RECT::default();
            let _ = GetWindowRect(self.hwnd, &mut rc);
            let mut aff = 0u32;
            let aff_ok = GetWindowDisplayAffinity(self.hwnd, &mut aff).is_ok();
            let lwa = GetLayeredWindowAttributes(self.hwnd, None, None, None).is_ok();
            format!(
                "styles {:#010x}, visible {}, réduite {}, rect ({}, {}, {}, {}), affinité {}, \
                 attributs en couches {}, DPI {}",
                self.ex_style(),
                IsWindowVisible(self.hwnd).as_bool(),
                IsIconic(self.hwnd).as_bool(),
                rc.left,
                rc.top,
                rc.right,
                rc.bottom,
                if aff_ok { format!("{aff:#x}") } else { "illisible".into() },
                lwa,
                GetDpiForWindow(self.hwnd),
            )
        }
    }

    /// Remplace la fenêtre par une neuve (même taille, même état affiché) ; le DIB est gardé.
    fn rebuild(&mut self) -> Result<(), String> {
        // SAFETY : l'ancienne fenêtre est à nous ; la nouvelle la remplace.
        let (hwnd, excluded, exclusion_error) = unsafe {
            let made = make_window(self.inst, self.size)?;
            let _ = DestroyWindow(self.hwnd);
            made
        };
        self.hwnd = hwnd;
        self.excluded = excluded;
        self.exclusion_error = exclusion_error;
        self.first = true;
        let on = self.shown;
        self.show(on);
        Ok(())
    }
}

impl Surface for OverlayWindow {
    fn present(&mut self, p: &Painter, dirty: [i32; 4]) -> Result<(), String> {
        let (ww, wh) = self.size;
        let (pw, ph) = (p.size().0 as i32, p.size().1 as i32);
        let whole = [0, 0, ww.min(pw), wh.min(ph)];
        let full = self.first;
        let r = if full {
            whole
        } else {
            [
                dirty[0].max(0),
                dirty[1].max(0),
                dirty[2].min(ww).min(pw),
                dirty[3].min(wh).min(ph),
            ]
        };
        if r[0] >= r[2] || r[1] >= r[3] {
            if !full {
                return Ok(());
            }
        } else {
            self.copy(p, r);
        }
        let first_err = match self.update(if full { None } else { Some(r) }) {
            Ok(()) => {
                self.first = false;
                return Ok(());
            }
            Err(e) => e,
        };
        // refus : état noté, puis fenêtre neuve (au plus une toutes les REBUILD_EVERY) et
        // envoi de tout le tampon
        self.first = true;
        let diag = self.diagnose();
        if self.last_rebuild.is_some_and(|t| t.elapsed() < REBUILD_EVERY) {
            return Err(format!("{first_err} ({diag})"));
        }
        self.last_rebuild = Some(Instant::now());
        if let Err(e) = self.rebuild() {
            return Err(format!("{first_err} ({diag}) ; fenêtre non recréée : {e}"));
        }
        if !self.excluded {
            return Err(format!(
                "{first_err} ({diag}) ; fenêtre recréée mais plus exclue des captures"
            ));
        }
        self.copy(p, whole);
        match self.update(None) {
            Ok(()) => {
                self.first = false;
                self.notes.push(format!(
                    "Overlay recréé : Windows refusait l'affichage ({first_err} ; {diag})."
                ));
                Ok(())
            }
            Err(e) => Err(format!(
                "{first_err} ({diag}) ; fenêtre recréée, nouveau refus : {e}"
            )),
        }
    }

    fn show(&mut self, on: bool) {
        self.shown = on;
        // SAFETY : fenêtre valide tant que `self` vit.
        unsafe {
            if !on {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            } else if self.excluded {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn excluded(&self) -> bool {
        self.excluded
    }

    fn dpi_scale(&self) -> Option<f32> {
        Some(OverlayWindow::dpi_scale(self))
    }

    fn exclusion_error(&self) -> Option<(u32, u32)> {
        self.exclusion_error
    }

    fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    fn pump(&mut self) {
        let mut msg = MSG::default();
        // SAFETY : file de messages du fil courant, `msg` local.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        // SAFETY : objets créés dans `create`, libérés une seule fois.
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
