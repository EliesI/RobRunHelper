//! Grabbers Windows : DXGI Desktop Duplication (rapide, cadencé par les images de l'écran) et
//! BitBlt en secours. Toute décision testable est dans `capture`.

use rr_vision::{Bgr, Gray};
use windows::core::Interface;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D, D3D11_BOX,
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_FLAG, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_NOT_FOUND, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_DESC, DXGI_OUTDUPL_FRAME_INFO,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    HGDIOBJ, SRCCOPY,
};

use crate::capture::{
    bgra_to_bgr, bgra_to_gray, clamp_region, pick_primary, CaptureError, Grabber,
};
use crate::sys::screen_size;

fn err(what: &str, e: windows::core::Error) -> CaptureError {
    CaptureError(format!("{what} : {e} ({:#010x})", e.code().0 as u32))
}

/// Description d'une texture 2D BGRA de `w`×`h`, en mémoire GPU ou de lecture.
fn tex_desc(w: u32, h: u32, staging: bool, like: &D3D11_TEXTURE2D_DESC) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: like.Format,
        SampleDesc: like.SampleDesc,
        Usage: if staging {
            D3D11_USAGE_STAGING
        } else {
            D3D11_USAGE_DEFAULT
        },
        BindFlags: 0,
        CPUAccessFlags: if staging {
            D3D11_CPU_ACCESS_READ.0 as u32
        } else {
            0
        },
        MiscFlags: 0,
    }
}

/// Capture DXGI Desktop Duplication de l'écran principal.
///
/// Chaque image acquise est copiée (GPU → GPU, coût négligeable) dans `latest`, puis relâchée
/// aussitôt : `grab` et `grab_region` lisent toujours la dernière image de l'écran, même quand
/// l'autre méthode a consommé les images entre-temps.
pub struct DxgiGrabber {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    size: (u32, u32),
    /// Dernière image de l'écran (GPU), avec sa description ; `None` avant la première.
    latest: Option<(ID3D11Texture2D, D3D11_TEXTURE2D_DESC)>,
    /// Copie de lecture de l'écran entier et vrai si elle est à jour de `latest`.
    full: Option<ID3D11Texture2D>,
    full_fresh: bool,
    /// Petite texture de lecture des régions, avec sa taille.
    region: Option<(ID3D11Texture2D, u32, u32)>,
}

impl DxgiGrabber {
    /// Duplication de la sortie principale (coin haut gauche en (0, 0)), cherchée sur toutes les
    /// sorties de tous les adaptateurs ; périphérique D3D11 créé sur l'adaptateur de cette sortie.
    pub fn new() -> Result<DxgiGrabber, CaptureError> {
        // SAFETY : appels COM sur des interfaces valides, pointeurs vers des variables locales.
        unsafe {
            let factory: IDXGIFactory1 =
                CreateDXGIFactory1().map_err(|e| err("CreateDXGIFactory1", e))?;
            let mut outs: Vec<(IDXGIAdapter1, IDXGIOutput)> = Vec::new();
            let mut rects: Vec<[i32; 4]> = Vec::new();
            for a in 0.. {
                let adapter = match factory.EnumAdapters1(a) {
                    Ok(x) => x,
                    Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                    Err(e) => return Err(err("EnumAdapters1", e)),
                };
                for o in 0.. {
                    let output = match adapter.EnumOutputs(o) {
                        Ok(x) => x,
                        Err(e) if e.code() == DXGI_ERROR_NOT_FOUND => break,
                        Err(e) => return Err(err("EnumOutputs", e)),
                    };
                    let d = output
                        .GetDesc()
                        .map_err(|e| err("IDXGIOutput::GetDesc", e))?;
                    if !d.AttachedToDesktop.as_bool() {
                        continue;
                    }
                    let r = d.DesktopCoordinates;
                    rects.push([r.left, r.top, r.right, r.bottom]);
                    outs.push((adapter.clone(), output));
                }
            }
            let i = pick_primary(&rects)
                .ok_or_else(|| CaptureError(format!("aucune sortie principale parmi {rects:?}")))?;
            let (adapter, output) = &outs[i];

            let mut device = None;
            let mut ctx = None;
            D3D11CreateDevice(
                adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .map_err(|e| err("D3D11CreateDevice", e))?;
            let device: ID3D11Device =
                device.ok_or_else(|| CaptureError("D3D11CreateDevice sans périphérique".into()))?;
            let ctx = ctx.ok_or_else(|| CaptureError("D3D11CreateDevice sans contexte".into()))?;

            let output1: IDXGIOutput1 = output.cast().map_err(|e| err("IDXGIOutput1", e))?;
            let dup = output1
                .DuplicateOutput(&device)
                .map_err(|e| err("DuplicateOutput", e))?;
            let desc: DXGI_OUTDUPL_DESC = dup.GetDesc();
            let rot = desc.Rotation;
            if rot != DXGI_MODE_ROTATION_IDENTITY && rot != DXGI_MODE_ROTATION_UNSPECIFIED {
                return Err(CaptureError(format!(
                    "écran tourné (rotation {}) : non pris en charge",
                    rot.0
                )));
            }
            Ok(DxgiGrabber {
                device,
                ctx,
                dup,
                size: (desc.ModeDesc.Width, desc.ModeDesc.Height),
                latest: None,
                full: None,
                full_fresh: false,
                region: None,
            })
        }
    }

    /// Attend au plus `wait_ms` une image nouvelle ; si elle vient, la copie dans `latest` et la
    /// relâche. Vrai si une image nouvelle est arrivée.
    fn acquire(&mut self, wait_ms: u32) -> Result<bool, CaptureError> {
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut res: Option<IDXGIResource> = None;
        // SAFETY : pointeurs vers des variables locales ; l'image est relâchée avant de sortir.
        unsafe {
            match self.dup.AcquireNextFrame(wait_ms, &mut info, &mut res) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(false),
                Err(e) => return Err(err("AcquireNextFrame", e)),
            }
            let copied = self.copy_latest(res);
            let released = self.dup.ReleaseFrame().map_err(|e| err("ReleaseFrame", e));
            copied?;
            released?;
        }
        self.full_fresh = false;
        Ok(true)
    }

    /// Copie la ressource d'une image acquise dans `latest` (créée à la première image).
    unsafe fn copy_latest(&mut self, res: Option<IDXGIResource>) -> Result<(), CaptureError> {
        let res = res.ok_or_else(|| CaptureError("image acquise sans ressource".into()))?;
        let tex: ID3D11Texture2D = res.cast().map_err(|e| err("ID3D11Texture2D", e))?;
        if self.latest.is_none() {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            let desc = tex_desc(d.Width, d.Height, false, &d);
            let mut t = None;
            self.device
                .CreateTexture2D(&desc, None, Some(&mut t))
                .map_err(|e| err("CreateTexture2D (dernière image)", e))?;
            let t = t.ok_or_else(|| CaptureError("texture non créée".into()))?;
            self.latest = Some((t, d));
        }
        let (latest, _) = self.latest.as_ref().expect("créée ci-dessus");
        self.ctx.CopyResource(latest, &tex);
        Ok(())
    }

    /// Région `r` de la dernière image, en gris, sans attendre d'image nouvelle : le coût propre
    /// d'une capture de région (copie GPU, lecture, conversion). Région coupée à l'écran ;
    /// entièrement hors écran : image 0x0.
    pub fn region_now(&mut self, r: [i32; 4]) -> Result<Gray, CaptureError> {
        let Some(r) = clamp_region(r, self.size) else {
            return Ok(Gray::new(0, 0, Vec::new()));
        };
        let (latest, ldesc) = self
            .latest
            .as_ref()
            .ok_or_else(|| CaptureError("aucune image reçue".into()))?;
        let (w, h) = ((r[2] - r[0]) as u32, (r[3] - r[1]) as u32);
        if !matches!(&self.region, Some((_, rw, rh)) if *rw == w && *rh == h) {
            let desc = tex_desc(w, h, true, ldesc);
            let mut t = None;
            // SAFETY : description valide, pointeur vers une variable locale.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut t)) }
                .map_err(|e| err("CreateTexture2D (région)", e))?;
            let t = t.ok_or_else(|| CaptureError("texture non créée".into()))?;
            self.region = Some((t, w, h));
        }
        let (small, _, _) = self.region.as_ref().expect("créée ci-dessus");
        let bx = D3D11_BOX {
            left: r[0] as u32,
            top: r[1] as u32,
            front: 0,
            right: r[2] as u32,
            bottom: r[3] as u32,
            back: 1,
        };
        // SAFETY : la boîte est dans `latest` (région coupée à l'écran), textures de même format.
        unsafe {
            self.ctx
                .CopySubresourceRegion(small, 0, 0, 0, 0, latest, 0, Some(&bx));
        }
        read_staging(&self.ctx, small, |p, pitch| bgra_to_gray(p, w, h, pitch))
    }
}

/// Lit une texture de lecture (`Map`), applique `f` aux octets et à la longueur de ligne, puis
/// `Unmap`.
fn read_staging<T>(
    ctx: &ID3D11DeviceContext,
    tex: &ID3D11Texture2D,
    f: impl FnOnce(&[u8], usize) -> T,
) -> Result<T, CaptureError> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY : texture de lecture mappée le temps de `f` ; la tranche s'arrête au dernier pixel
    // de la dernière ligne (les lignes font RowPitch ≥ 4 × Width octets).
    unsafe {
        tex.GetDesc(&mut d);
        ctx.Map(tex, 0, D3D11_MAP_READ, 0, Some(&mut m))
            .map_err(|e| err("Map", e))?;
        let pitch = m.RowPitch as usize;
        let len = pitch * (d.Height as usize).saturating_sub(1) + 4 * d.Width as usize;
        let bytes = std::slice::from_raw_parts(m.pData as *const u8, len);
        let out = f(bytes, pitch);
        ctx.Unmap(tex, 0);
        Ok(out)
    }
}

impl Grabber for DxgiGrabber {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Écran entier : image nouvelle si elle est là (jusqu'à 100 ms pour la toute première),
    /// sinon la dernière copie est resservie.
    fn grab(&mut self) -> Result<Bgr, CaptureError> {
        let wait = if self.latest.is_none() { 100 } else { 0 };
        self.acquire(wait)?;
        let (latest, ldesc) = self
            .latest
            .as_ref()
            .ok_or_else(|| CaptureError("aucune image en 100 ms".into()))?;
        if self.full.is_none() {
            let desc = tex_desc(ldesc.Width, ldesc.Height, true, ldesc);
            let mut t = None;
            // SAFETY : description valide, pointeur vers une variable locale.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut t)) }
                .map_err(|e| err("CreateTexture2D (écran)", e))?;
            self.full = t;
            self.full_fresh = false;
        }
        let full = self.full.as_ref().expect("créée ci-dessus");
        if !self.full_fresh {
            // SAFETY : textures de même taille et de même format.
            unsafe { self.ctx.CopyResource(full, latest) };
            self.full_fresh = true;
        }
        let (w, h) = (ldesc.Width, ldesc.Height);
        read_staging(&self.ctx, full, |p, pitch| bgra_to_bgr(p, w, h, pitch))
    }

    /// Attend au plus `wait_ms` une image nouvelle (`None` sinon) et en lit la région. Région
    /// coupée à l'écran ; entièrement hors écran : image 0x0.
    fn grab_region(&mut self, r: [i32; 4], wait_ms: u32) -> Result<Option<Gray>, CaptureError> {
        if !self.acquire(wait_ms)? {
            return Ok(None);
        }
        self.region_now(r).map(Some)
    }

    fn paced(&self) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "DXGI"
    }
}

/// Capture BitBlt de l'écran principal dans un DIB 32 bits de la taille de l'écran.
pub struct GdiGrabber {
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    size: (u32, u32),
}

impl GdiGrabber {
    pub fn new() -> Result<GdiGrabber, CaptureError> {
        let (w, h) = screen_size();
        if w <= 0 || h <= 0 {
            return Err(CaptureError(format!("taille d'écran invalide {w}x{h}")));
        }
        // SAFETY : contextes et bitmap libérés dans `Drop` (ou ici en cas d'échec).
        unsafe {
            let screen = GetDC(None);
            if screen.is_invalid() {
                return Err(CaptureError("GetDC(écran) a échoué".into()));
            }
            let mem = CreateCompatibleDC(Some(screen));
            if mem.is_invalid() {
                ReleaseDC(None, screen);
                return Err(CaptureError("CreateCompatibleDC a échoué".into()));
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // lignes de haut en bas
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
                    ReleaseDC(None, screen);
                    return Err(CaptureError("CreateDIBSection a échoué".into()));
                }
            };
            let old = SelectObject(mem, bmp.into());
            Ok(GdiGrabber {
                screen,
                mem,
                bmp,
                old,
                bits: bits as *mut u8,
                size: (w as u32, h as u32),
            })
        }
    }

    /// Copie le rectangle `r` (coupé à l'écran) de l'écran en (0, 0) du DIB.
    fn blit(&mut self, r: [i32; 4]) -> Result<(), CaptureError> {
        let (w, h) = (r[2] - r[0], r[3] - r[1]);
        // SAFETY : contextes valides tant que `self` vit ; rectangle dans le DIB.
        unsafe {
            BitBlt(self.mem, 0, 0, w, h, Some(self.screen), r[0], r[1], SRCCOPY)
                .map_err(|e| err("BitBlt", e))?;
            let _ = GdiFlush();
        }
        Ok(())
    }

    fn dib(&self) -> &[u8] {
        let n = self.size.0 as usize * self.size.1 as usize * 4;
        // SAFETY : le DIB fait `w × h × 4` octets et vit tant que `self`.
        unsafe { std::slice::from_raw_parts(self.bits, n) }
    }
}

impl Drop for GdiGrabber {
    fn drop(&mut self) {
        // SAFETY : objets créés dans `new`, libérés une seule fois.
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}

impl Grabber for GdiGrabber {
    fn size(&self) -> (u32, u32) {
        self.size
    }

    fn grab(&mut self) -> Result<Bgr, CaptureError> {
        let (w, h) = self.size;
        self.blit([0, 0, w as i32, h as i32])?;
        Ok(bgra_to_bgr(self.dib(), w, h, w as usize * 4))
    }

    /// Toujours une image (`Some`) : BitBlt n'attend aucune image nouvelle.
    fn grab_region(&mut self, r: [i32; 4], _wait_ms: u32) -> Result<Option<Gray>, CaptureError> {
        let Some(c) = clamp_region(r, self.size) else {
            return Ok(Some(Gray::new(0, 0, Vec::new())));
        };
        self.blit(c)?;
        let (w, h) = ((c[2] - c[0]) as u32, (c[3] - c[1]) as u32);
        Ok(Some(bgra_to_gray(
            self.dib(),
            w,
            h,
            self.size.0 as usize * 4,
        )))
    }

    fn paced(&self) -> bool {
        false
    }

    fn name(&self) -> &'static str {
        "BitBlt"
    }
}

/// Fabrique pour `Recovering` : DXGI, sinon BitBlt.
pub fn make_grabber() -> Result<Box<dyn Grabber>, CaptureError> {
    match DxgiGrabber::new() {
        Ok(g) => Ok(Box::new(g)),
        Err(_) => Ok(Box::new(GdiGrabber::new()?)),
    }
}
