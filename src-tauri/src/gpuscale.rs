//! GPU-side screen resize.
//!
//! FFmpeg has no vendor-neutral way to shrink a captured desktop frame on the GPU, so for
//! "record at a lower resolution than my monitor" Rewind does the capture itself:
//!
//!   Desktop Duplication (DXGI)  ->  D3D11 video processor (scale + RGB->NV12, all on the GPU)
//!     ->  read back the small NV12 frame  ->  raw frames through a named pipe  ->  FFmpeg encodes.
//!
//! The video processor is part of Direct3D 11 and works on NVIDIA, AMD and Intel GPUs alike.
//! The pointer is not part of a duplicated frame, so it is drawn on the (already small) frame here.

use parking_lot::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, INVALID_HANDLE_VALUE, RECT};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_UNKNOWN, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Storage::FileSystem::{CreateFileW, WriteFile, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_NONE, OPEN_EXISTING, PIPE_ACCESS_OUTBOUND};
use windows::Win32::System::Pipes::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone)]
pub struct ScalerCfg {
    pub hdr_white: Option<u32>,
    pub adapter_index: u32,
    pub output_index: u32,
    /// Top-left of the monitor in virtual-desktop coordinates (to place the pointer).
    pub origin_x: i32,
    pub origin_y: i32,
    pub out_w: u32,
    pub out_h: u32,
    pub fps: u32,
    pub cursor: bool,
    /// Frame 0 is due at this instant; frame n is due at `start + n / fps`. FFmpeg is told the same moment as
    /// wall-clock microseconds, so every frame's timestamp is exact no matter how long the GPU or pipe took.
    pub start: Instant,
}

impl ScalerCfg {
    pub fn frame_len(&self) -> usize {
        (self.out_w as usize * self.out_h as usize) * 3 / 2
    }
}

const WAIT_TIMEOUT: i32 = 0x887A0027u32 as i32;
const ACCESS_LOST: i32 = 0x887A0026u32 as i32;
const DEVICE_REMOVED: i32 = 0x887A0005u32 as i32;
const DEVICE_RESET: i32 = 0x887A0007u32 as i32;
const STILL_DRAWING: i32 = 0x887A000Au32 as i32;

struct Gpu {
    ctx: ID3D11DeviceContext,
    vdev: ID3D11VideoDevice,
    vctx: ID3D11VideoContext,
    en: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    latest: ID3D11Texture2D,
    tone_map: Option<crate::hdr::ToneMap>,
    in_view: ID3D11VideoProcessorInputView,
    out_tex: ID3D11Texture2D,
    out_view: ID3D11VideoProcessorOutputView,
    staging: Vec<ID3D11Texture2D>,
    dup: IDXGIOutputDuplication,
    device: ID3D11Device,
    desk_w: u32,
    desk_h: u32,
    has_image: bool,
    protected_masked: bool,
}

fn e2s<T: std::fmt::Display>(what: &str, e: T) -> String {
    format!("{what}: {e}")
}

pub(crate) fn tex2d(device: &ID3D11Device, w: u32, h: u32, fmt: DXGI_FORMAT, usage: D3D11_USAGE, bind: u32, cpu: u32) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: w,
        Height: h,
        MipLevels: 1,
        ArraySize: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: cpu,
        MiscFlags: 0,
    };
    let mut t: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut t)) }.map_err(|e| e2s("create texture", e))?;
    t.ok_or_else(|| "create texture returned nothing".to_string())
}

/// D3D11_VIDEO_PROCESSOR_COLOR_SPACE is a bitfield: Usage:1 RGB_Range:1 YCbCr_Matrix:1 YCbCr_xvYCC:1 Nominal_Range:2.
fn color_space(rgb_full: bool, bt709: bool, nominal_range: u32) -> D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
    let mut bits = 0u32;
    if !rgb_full {
        bits |= 1 << 1;
    }
    if bt709 {
        bits |= 1 << 2;
    }
    bits |= (nominal_range & 3) << 4;
    D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: bits }
}

impl Gpu {
    fn build(cfg: &ScalerCfg) -> Result<Gpu, String> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1().map_err(|e| e2s("DXGI factory", e))?;
            let adapter = factory.EnumAdapters1(cfg.adapter_index).map_err(|e| e2s("graphics adapter", e))?;
            let output = adapter.EnumOutputs(cfg.output_index).map_err(|e| e2s("monitor output", e))?;
            let desc = output.GetDesc().map_err(|e| e2s("monitor description", e))?;
            let bounds = desc.DesktopCoordinates;
            if !desc.AttachedToDesktop.as_bool() || (bounds.left, bounds.top) != (cfg.origin_x, cfg.origin_y) {
                return Err("monitor mapping changed while starting desktop duplication".into());
            }
            let output1: IDXGIOutput1 = output.cast().map_err(|e| e2s("IDXGIOutput1", e))?;

            let mut device: Option<ID3D11Device> = None;
            let mut ctx: Option<ID3D11DeviceContext> = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )
            .map_err(|e| e2s("D3D11 device", e))?;
            let device = device.ok_or("no D3D11 device")?;
            let ctx = ctx.ok_or("no D3D11 context")?;
            let vdev: ID3D11VideoDevice = device.cast().map_err(|e| e2s("video device (GPU/driver lacks D3D11 video support)", e))?;
            let vctx: ID3D11VideoContext = ctx.cast().map_err(|e| e2s("video context", e))?;

            let dup = if cfg.hdr_white.is_some() {
                let output5 = output.cast::<IDXGIOutput5>().map_err(|e| e2s("HDR duplication", e))?;
                output5.DuplicateOutput1(&device, 0, &[DXGI_FORMAT_R16G16B16A16_FLOAT])
                    .map_err(|e| e2s("HDR scRGB duplication", e))?
            } else {
                output1.DuplicateOutput(&device).map_err(|e| e2s("screen duplication", e))?
            };
            let dd = dup.GetDesc();
            let (dw, dh) = (dd.ModeDesc.Width, dd.ModeDesc.Height);

            let cd = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
                InputFrameRate: DXGI_RATIONAL { Numerator: cfg.fps, Denominator: 1 },
                InputWidth: dw,
                InputHeight: dh,
                OutputFrameRate: DXGI_RATIONAL { Numerator: cfg.fps, Denominator: 1 },
                OutputWidth: cfg.out_w,
                OutputHeight: cfg.out_h,
                Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let en = vdev.CreateVideoProcessorEnumerator(&cd).map_err(|e| e2s("video processor enumerator", e))?;
            let vp = vdev.CreateVideoProcessor(&en, 0).map_err(|e| e2s("video processor", e))?;

            let format = if cfg.hdr_white.is_some() { DXGI_FORMAT_R16G16B16A16_FLOAT } else { DXGI_FORMAT_B8G8R8A8_UNORM };
            if dd.ModeDesc.Format != format {
                return Err(format!("Unexpected desktop texture format {:?}, expected {:?}", dd.ModeDesc.Format, format));
            }
            let bind = if cfg.hdr_white.is_some() { D3D11_BIND_SHADER_RESOURCE } else { D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET };
            let latest = tex2d(&device, dw, dh, format, D3D11_USAGE_DEFAULT, bind.0 as u32, 0)?;
            let tone_map = cfg.hdr_white.map(|white| crate::hdr::ToneMap::new(&device, &latest, dw, dh, white)).transpose()?;
            let video_input = tone_map.as_ref().map_or(&latest, |mapper| &mapper.output);
            let out_tex = tex2d(&device, cfg.out_w, cfg.out_h, DXGI_FORMAT_NV12, D3D11_USAGE_DEFAULT, (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, 0)?;
            let mut staging = Vec::new();
            for _ in 0..3 {
                staging.push(tex2d(&device, cfg.out_w, cfg.out_h, DXGI_FORMAT_NV12, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32)?);
            }
            // The resize is tiny, so ask the GPU scheduler to run it ahead of the game's heavy work.
            if let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() {
                let _ = dxgi_dev.SetGPUThreadPriority(7);
            }

            let iv_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: 0 } },
            };
            let mut in_view: Option<ID3D11VideoProcessorInputView> = None;
            vdev.CreateVideoProcessorInputView(video_input, &en, &iv_desc, Some(&mut in_view)).map_err(|e| e2s("input view", e))?;
            let ov_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } },
            };
            let mut out_view: Option<ID3D11VideoProcessorOutputView> = None;
            vdev.CreateVideoProcessorOutputView(&out_tex, &en, &ov_desc, Some(&mut out_view)).map_err(|e| e2s("output view", e))?;

            // Desktop is full-range sRGB-ish RGB; the video file is BT.709 limited range.
            vctx.VideoProcessorSetStreamColorSpace(&vp, 0, &color_space(true, true, 0));
            vctx.VideoProcessorSetOutputColorSpace(&vp, &color_space(true, true, 1));
            let src = RECT { left: 0, top: 0, right: dw as i32, bottom: dh as i32 };
            let dst = RECT { left: 0, top: 0, right: cfg.out_w as i32, bottom: cfg.out_h as i32 };
            vctx.VideoProcessorSetStreamSourceRect(&vp, 0, true, Some(&src));
            vctx.VideoProcessorSetStreamDestRect(&vp, 0, true, Some(&dst));
            vctx.VideoProcessorSetOutputTargetRect(&vp, true, Some(&dst));

            Ok(Gpu {
                ctx,
                vdev,
                vctx,
                en,
                vp,
                latest,
                tone_map,
                in_view: in_view.ok_or("no input view")?,
                out_tex,
                out_view: out_view.ok_or("no output view")?,
                staging,
                dup,
                device,
                desk_w: dw,
                desk_h: dh,
                has_image: false,
                protected_masked: false,
            })
        }
    }

    /// Wait up to `timeout_ms` for the desktop to change. Ok(true) = `latest` now holds a new image.
    fn acquire(&mut self, timeout_ms: u32) -> Result<bool, i32> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            match self.dup.AcquireNextFrame(timeout_ms, &mut info, &mut res) {
                Ok(()) => {
                    let mut got = false;
                    let masked = info.ProtectedContentMaskedOut.as_bool();
                    if masked != self.protected_masked {
                        tracing::info!("DXGI protected content masked: {masked}");
                        self.protected_masked = masked;
                    }
                    if !self.has_image || info.LastPresentTime != 0 {
                        if let Some(r) = &res {
                            if let Ok(t) = r.cast::<ID3D11Texture2D>() {
                                self.ctx.CopyResource(&self.latest, &t);
                                self.has_image = true;
                                got = true;
                            }
                        }
                    }
                    drop(res);
                    let _ = self.dup.ReleaseFrame();
                    Ok(got)
                }
                Err(e) if e.code().0 == WAIT_TIMEOUT => Ok(false),
                Err(e) => Err(e.code().0),
            }
        }
    }

    /// Queue "scale+convert the latest desktop image" and a copy into staging slot `slot`. Returns immediately.
    fn submit(&mut self, slot: usize) -> Result<(), String> {
        unsafe {
            if let Some(mapper) = &self.tone_map {
                mapper.apply(&self.ctx);
            }
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                OutputIndex: 0,
                InputFrameOrField: 0,
                PastFrames: 0,
                FutureFrames: 0,
                ppPastSurfaces: std::ptr::null_mut(),
                pInputSurface: std::mem::ManuallyDrop::new(Some(self.in_view.clone())),
                ppFutureSurfaces: std::ptr::null_mut(),
                ppPastSurfacesRight: std::ptr::null_mut(),
                pInputSurfaceRight: std::mem::ManuallyDrop::new(None),
                ppFutureSurfacesRight: std::ptr::null_mut(),
            };
            let r = self.vctx.VideoProcessorBlt(&self.vp, &self.out_view, 0, std::slice::from_ref(&stream));
            // The struct holds a ManuallyDrop'd clone of the view; release it.
            std::mem::ManuallyDrop::drop(&mut stream.pInputSurface);
            r.map_err(|e| e2s("GPU resize", e))?;
            self.ctx.CopyResource(&self.staging[slot], &self.out_tex);
            self.ctx.Flush();
            Ok(())
        }
    }

    /// Fetch the finished frame from staging slot `slot` into `dst`, waiting (politely) up to `max_wait`.
    fn read(&mut self, slot: usize, dst: &mut [u8], out_w: usize, out_h: usize, max_wait: Duration) -> Result<bool, String> {
        unsafe {
            let deadline = Instant::now() + max_wait;
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            loop {
                match self.ctx.Map(&self.staging[slot], 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut m)) {
                    Ok(()) => break,
                    Err(e) if e.code().0 == STILL_DRAWING => {
                        if max_wait.is_zero() {
                            return Ok(false); // not finished yet; caller decides what to do
                        }
                        if Instant::now() > deadline {
                            return Err("the GPU took too long to finish resizing a frame".into());
                        }
                        std::thread::sleep(Duration::from_micros(300));
                    }
                    Err(e) => return Err(e2s("read back frame", e)),
                }
            }
            let pitch = m.RowPitch as usize;
            let base = m.pData as *const u8;
            for row in 0..out_h {
                std::ptr::copy_nonoverlapping(base.add(row * pitch), dst.as_mut_ptr().add(row * out_w), out_w);
            }
            let uv_base = base.add(pitch * out_h);
            let uv_dst = out_w * out_h;
            for row in 0..out_h / 2 {
                std::ptr::copy_nonoverlapping(uv_base.add(row * pitch), dst.as_mut_ptr().add(uv_dst + row * out_w), out_w);
            }
            self.ctx.Unmap(&self.staging[slot], 0);
            Ok(true)
        }
    }
}

// ---------------------------------------------------------------------------------- pointer

struct CursorImage {
    handle: isize,
    /// Straight-alpha BGRA at the cursor's native size.
    bgra: Vec<u8>,
    w: i32,
    h: i32,
    hot_x: i32,
    hot_y: i32,
    scaled_for: f32,
    scaled: Vec<u8>,
    sw: i32,
    sh: i32,
}

impl CursorImage {
    fn load(hcur: HCURSOR) -> Option<CursorImage> {
        unsafe {
            let mut ii = ICONINFO::default();
            GetIconInfo(HICON(hcur.0), &mut ii).ok()?;
            let bm = if !ii.hbmColor.is_invalid() { ii.hbmColor } else { ii.hbmMask };
            let mut bmp = BITMAP::default();
            GetObjectW(HGDIOBJ(bm.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bmp as *mut _ as *mut _));
            let w = bmp.bmWidth.max(1);
            let h = if ii.hbmColor.is_invalid() { (bmp.bmHeight / 2).max(1) } else { bmp.bmHeight.max(1) };
            let (hot_x, hot_y) = (ii.xHotspot as i32, ii.yHotspot as i32);
            let render = |bg: u8| -> Option<Vec<u8>> {
                let hdc = CreateCompatibleDC(None);
                let bi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: w,
                        biHeight: -h,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: 0,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
                let dib = CreateDIBSection(Some(hdc), &bi, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
                let old = SelectObject(hdc, HGDIOBJ(dib.0));
                std::ptr::write_bytes(bits as *mut u8, bg, (w * h * 4) as usize);
                let _ = DrawIconEx(hdc, 0, 0, HICON(hcur.0), w, h, 0, None, DI_NORMAL);
                let out = std::slice::from_raw_parts(bits as *const u8, (w * h * 4) as usize).to_vec();
                SelectObject(hdc, old);
                let _ = DeleteObject(HGDIOBJ(dib.0));
                let _ = DeleteDC(hdc);
                Some(out)
            };
            let black = render(0);
            let white = render(255);
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
            }
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
            }
            let (black, white) = (black?, white?);
            // Drawing on black and on white reveals the true alpha: white - black = 255 - alpha.
            let mut bgra = vec![0u8; black.len()];
            for i in (0..black.len()).step_by(4) {
                let mut a = 0i32;
                for c in 0..3 {
                    a = a.max(255 - (white[i + c] as i32 - black[i + c] as i32));
                }
                let a = a.clamp(0, 255);
                bgra[i + 3] = a as u8;
                if a > 0 {
                    for c in 0..3 {
                        bgra[i + c] = ((black[i + c] as i32 * 255) / a).clamp(0, 255) as u8;
                    }
                }
            }
            Some(CursorImage { handle: hcur.0 as isize, bgra, w, h, hot_x, hot_y, scaled_for: 0.0, scaled: Vec::new(), sw: 0, sh: 0 })
        }
    }

    fn scaled(&mut self, scale: f32) -> (&[u8], i32, i32) {
        if (self.scaled_for - scale).abs() > 0.001 || self.scaled.is_empty() {
            let sw = ((self.w as f32 * scale).round() as i32).max(1);
            let sh = ((self.h as f32 * scale).round() as i32).max(1);
            let mut out = vec![0u8; (sw * sh * 4) as usize];
            // Box-filter downscale (premultiplied accumulation so edges stay clean).
            for y in 0..sh {
                for x in 0..sw {
                    let (x0, x1) = ((x as f32 / scale) as i32, (((x + 1) as f32 / scale).ceil() as i32).min(self.w).max(1));
                    let (y0, y1) = ((y as f32 / scale) as i32, (((y + 1) as f32 / scale).ceil() as i32).min(self.h).max(1));
                    let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
                    for yy in y0..y1.max(y0 + 1).min(self.h) {
                        for xx in x0..x1.max(x0 + 1).min(self.w) {
                            let i = ((yy * self.w + xx) * 4) as usize;
                            let al = self.bgra[i + 3] as u32;
                            b += self.bgra[i] as u32 * al;
                            g += self.bgra[i + 1] as u32 * al;
                            r += self.bgra[i + 2] as u32 * al;
                            a += al;
                            n += 1;
                        }
                    }
                    let o = ((y * sw + x) * 4) as usize;
                    if a > 0 && n > 0 {
                        out[o] = (b / a) as u8;
                        out[o + 1] = (g / a) as u8;
                        out[o + 2] = (r / a) as u8;
                        out[o + 3] = (a / n) as u8;
                    }
                }
            }
            self.scaled = out;
            self.scaled_for = scale;
            self.sw = sw;
            self.sh = sh;
        }
        (&self.scaled, self.sw, self.sh)
    }
}

struct CursorOverlay {
    cache: Option<CursorImage>,
}

impl CursorOverlay {
    fn new() -> Self {
        Self { cache: None }
    }

    /// Draw the current pointer onto an NV12 frame.
    fn draw(&mut self, frame: &mut [u8], cfg: &ScalerCfg, native_w: u32, native_h: u32) {
        unsafe {
            let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
            if GetCursorInfo(&mut ci).is_err() || (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
                return;
            }
            let rel_x = ci.ptScreenPos.x - cfg.origin_x;
            let rel_y = ci.ptScreenPos.y - cfg.origin_y;
            if rel_x < -64 || rel_y < -64 || rel_x >= native_w as i32 + 64 || rel_y >= native_h as i32 + 64 {
                return; // pointer is on another monitor
            }
            let hc = ci.hCursor;
            if self.cache.as_ref().map(|c| c.handle) != Some(hc.0 as isize) {
                self.cache = CursorImage::load(hc);
            }
            let Some(img) = self.cache.as_mut() else { return };
            let scale = cfg.out_w as f32 / native_w as f32;
            let (hot_x, hot_y) = (img.hot_x as f32 * scale, img.hot_y as f32 * scale);
            let (px, py) = (rel_x as f32 * scale - hot_x, rel_y as f32 * scale - hot_y);
            let (bgra, sw, sh) = img.scaled(scale);
            let (ow, oh) = (cfg.out_w as i32, cfg.out_h as i32);
            let (px, py) = (px.round() as i32, py.round() as i32);
            let y_plane = ow * oh;
            for cy in 0..sh {
                let y = py + cy;
                if y < 0 || y >= oh {
                    continue;
                }
                for cx in 0..sw {
                    let x = px + cx;
                    if x < 0 || x >= ow {
                        continue;
                    }
                    let i = ((cy * sw + cx) * 4) as usize;
                    let a = bgra[i + 3] as i32;
                    if a == 0 {
                        continue;
                    }
                    let (b, g, r) = (bgra[i] as i32, bgra[i + 1] as i32, bgra[i + 2] as i32);
                    // BT.709 limited range
                    let yy = 16 + ((47 * r + 157 * g + 16 * b) >> 8);
                    let yi = (y * ow + x) as usize;
                    frame[yi] = ((frame[yi] as i32 * (255 - a) + yy * a) / 255) as u8;
                    if x % 2 == 0 && y % 2 == 0 {
                        let uu = 128 + ((-26 * r - 87 * g + 112 * b) >> 8);
                        let vv = 128 + ((112 * r - 102 * g - 10 * b) >> 8);
                        let ui = (y_plane + (y / 2) * ow + (x / 2) * 2) as usize;
                        frame[ui] = ((frame[ui] as i32 * (255 - a) + uu * a) / 255) as u8;
                        frame[ui + 1] = ((frame[ui + 1] as i32 * (255 - a) + vv * a) / 255) as u8;
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------- main loop

/// Capture at `cfg.fps` until `stop` is set or `sink` returns false. Frames are NV12, `cfg.frame_len()` bytes.
/// A repeated frame is emitted when the screen doesn't change, so the output is always constant-rate.
pub fn run(cfg: &ScalerCfg, stop: &AtomicBool, sink: &mut dyn FnMut(&[u8]) -> bool) -> Result<(), String> {
    let (w, h) = (cfg.out_w as usize, cfg.out_h as usize);
    if w % 2 != 0 || h % 2 != 0 {
        return Err("output size must be even".into());
    }
    let mut gpu = Gpu::build(cfg)?;
    let mut base = vec![0u8; cfg.frame_len()];
    let mut shown = vec![0u8; cfg.frame_len()];
    let mut have = false;
    let mut dirty = false;
    let mut slot = 0usize;
    let mut in_flight: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    let mut overlay = CursorOverlay::new();
    let fps = cfg.fps as f64;
    let mut tick: u64 = 0;
    let due = |k: u64| cfg.start + Duration::from_secs_f64(k as f64 / fps);
    let mut lost_since: Option<Instant> = None;
    let stats = std::env::var_os("REWIND_GPU_STATS").is_some();
    let (mut t_acq, mut t_blt, mut t_draw, mut t_sink, mut acquired) = (Duration::ZERO, Duration::ZERO, Duration::ZERO, Duration::ZERO, 0u32);

    while !stop.load(Ordering::SeqCst) {
        let t0 = Instant::now();
        // Collect desktop updates until it is time for the next output frame.
        loop {
            // Even if the first slot is overdue, wait for a real image before reading a texture.
            let remain = if gpu.has_image {
                due(tick).saturating_duration_since(Instant::now())
            } else {
                Duration::from_millis(100)
            };
            if remain.is_zero() {
                break;
            }
            let timeout_ms = remain.as_millis().min(1000) as u32;
            if timeout_ms == 0 {
                // Less than a millisecond to go: sleep it out instead of polling in a tight loop.
                std::thread::sleep(remain);
                break;
            }
            match gpu.acquire(timeout_ms) {
                Ok(true) => dirty = true,
                Ok(false) => {}
                Err(code) if code == ACCESS_LOST => {
                    // Display mode change, secure desktop (UAC / lock screen), another app took over...
                    if lost_since.is_none() {
                        tracing::warn!("DXGI access lost on adapter {} output {}", cfg.adapter_index, cfg.output_index);
                    }
                    let t = *lost_since.get_or_insert_with(Instant::now);
                    if t.elapsed() > Duration::from_secs(8) {
                        return Err("screen capture was interrupted for too long".into());
                    }
                    std::thread::sleep(Duration::from_millis(250));
                    match Gpu::build(cfg) {
                        Ok(g) => {
                            gpu = g;
                            tracing::info!("DXGI duplication rebuilt after {:?}", t.elapsed());
                            lost_since = None;
                            in_flight.clear();
                            slot = 0;
                            have = false;
                            dirty = false;
                        }
                        Err(e) => tracing::warn!("DXGI duplication rebuild failed: {e}"),
                    }
                    continue;
                }
                Err(code) if code == DEVICE_REMOVED || code == DEVICE_RESET => {
                    return Err("the graphics driver was reset".into());
                }
                Err(code) => return Err(format!("screen capture failed (0x{:08X})", code as u32)),
            }
            if stop.load(Ordering::SeqCst) {
                return Ok(());
            }
            if gpu.has_image && Instant::now() >= due(tick) {
                break;
            }
        }
        t_acq += t0.elapsed();
        let t1 = Instant::now();
        // Queue this frame's resize, then take whatever has finished. Never wait on the GPU here: the
        // output clock must keep ticking even while a game saturates the GPU. If the newest result isn't
        // ready we simply repeat the previous frame (FFmpeg's constant-rate stage keeps the timeline exact).
        if dirty {
            gpu.submit(slot)?;
            in_flight.push_back(slot);
            slot = (slot + 1) % 3;
            dirty = false;
        }
        while let Some(&front) = in_flight.front() {
            // Only block if the GPU is so far behind that we'd otherwise run out of staging buffers,
            // or we have nothing to show yet.
            let must = in_flight.len() >= 3 || !have;
            let wait = if must { Duration::from_millis(500) } else { Duration::ZERO };
            if gpu.read(front, &mut base, w, h, wait)? {
                in_flight.pop_front();
                have = true;
            } else {
                break;
            }
        }
        t_blt += t1.elapsed();
        if !have {
            continue;
        }
        let t2 = Instant::now();
        shown.copy_from_slice(&base);
        if cfg.cursor {
            overlay.draw(&mut shown, cfg, gpu.desk_w, gpu.desk_h);
        }
        t_draw += t2.elapsed();
        let t3 = Instant::now();
        acquired += 1;
        if !sink(&shown) {
            if stats {
                let n = acquired.max(1) as f64;
                eprintln!(
                    "gpuscale per-frame avg: wait/acquire {:.2} ms, blt+readback {:.2} ms, cursor+copy {:.2} ms, sink {:.2} ms",
                    t_acq.as_secs_f64() * 1000.0 / n, t_blt.as_secs_f64() * 1000.0 / n, t_draw.as_secs_f64() * 1000.0 / n, t_sink.as_secs_f64() * 1000.0 / n
                );
            }
            return Ok(());
        }
        t_sink += t3.elapsed();
        // One frame per tick slot, always: if the consumer was slow we are now behind schedule and simply send
        // repeats until we catch up (the loop above doesn't wait when the next slot is already due). Frame n must
        // stay glued to `start + n/fps`, because that is the timestamp FFmpeg gives it.
        if tick == 0 || tick % 600 == 0 {
            let lag = Instant::now().saturating_duration_since(due(tick));
            let n = (tick.min(600)).max(1) as f64;
            tracing::info!(
                "GPU resize: frame {tick} sent {} ms after its slot (in flight: {}); avg per frame: wait {:.1} ms, resize {:.1} ms, pointer {:.1} ms, pipe write {:.1} ms",
                lag.as_millis(), in_flight.len(),
                t_acq.as_secs_f64() * 1000.0 / n, t_blt.as_secs_f64() * 1000.0 / n, t_draw.as_secs_f64() * 1000.0 / n, t_sink.as_secs_f64() * 1000.0 / n
            );
            t_acq = Duration::ZERO; t_blt = Duration::ZERO; t_draw = Duration::ZERO; t_sink = Duration::ZERO;
        }
        tick += 1;
        if Instant::now() > due(tick) + Duration::from_secs(3) {
            return Err("the video encoder stopped accepting frames".into());
        }
    }
    let _ = (&gpu.vdev, &gpu.en, &gpu.device);
    if stats && acquired > 0 {
        let n = acquired as f64;
        eprintln!(
            "gpuscale per-frame avg: wait/acquire {:.2} ms, blt+readback {:.2} ms, cursor+copy {:.2} ms, sink {:.2} ms",
            t_acq.as_secs_f64() * 1000.0 / n, t_blt.as_secs_f64() * 1000.0 / n, t_draw.as_secs_f64() * 1000.0 / n, t_sink.as_secs_f64() * 1000.0 / n
        );
    }
    Ok(())
}

// ---------------------------------------------------------------------------------- pipe feeder

struct PipeHandle(HANDLE);
unsafe impl Send for PipeHandle {}
impl PipeHandle {
    fn get(&self) -> HANDLE {
        self.0
    }
}

pub struct ScalerHandle {
    pipe_name: String,
    /// Wall-clock time (microseconds since 1970) at which frame 0 is due.
    pub start_epoch_us: i64,
    stop: Arc<AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl ScalerHandle {
    /// Create the pipe (so FFmpeg can open it) and start capturing into it.
    pub fn spawn(mut cfg: ScalerCfg, pipe_name: String) -> Result<ScalerHandle, String> {
        // Give FFmpeg time to start and connect before frame 0 is due, so the stream begins exactly on schedule.
        const HEAD_START: Duration = Duration::from_millis(1200);
        let now_epoch_us = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros() as i64).unwrap_or(0);
        cfg.start = Instant::now() + HEAD_START;
        let start_epoch_us = now_epoch_us + HEAD_START.as_micros() as i64;
        let wide: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
        let h = unsafe {
            CreateNamedPipeW(
                PCWSTR(wide.as_ptr()),
                PIPE_ACCESS_OUTBOUND,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                cfg.frame_len() as u32, // about one frame: if FFmpeg stalls we block instead of queueing stale frames
                0,
                0,
                None,
            )
        };
        if h == INVALID_HANDLE_VALUE || h.is_invalid() {
            return Err("Couldn't create the video pipe.".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let (s2, e2, ph) = (stop.clone(), error.clone(), PipeHandle(h));
        let thread = std::thread::Builder::new()
            .name("rewind-gpuscale".into())
            .spawn(move || {
                let h = ph.get();
                unsafe {
                    let _ = ConnectNamedPipe(h, None);
                }
                if !s2.load(Ordering::SeqCst) {
                    let mut sink = |bytes: &[u8]| write_all(h, bytes);
                    match run(&cfg, &s2, &mut sink) {
                        Ok(()) => {}
                        Err(e) => {
                            tracing::error!("GPU resize stopped: {e}");
                            *e2.lock() = Some(e);
                        }
                    }
                }
                unsafe {
                    let _ = DisconnectNamedPipe(h);
                    let _ = CloseHandle(h);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(ScalerHandle { pipe_name, start_epoch_us, stop, error, thread: Some(thread) })
    }
}

impl Drop for ScalerHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let wide: Vec<u16> = self.pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            if let Ok(h) = CreateFileW(PCWSTR(wide.as_ptr()), FILE_GENERIC_READ.0, FILE_SHARE_NONE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) {
                let _ = CloseHandle(h);
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn write_all(h: HANDLE, bytes: &[u8]) -> bool {
    let mut off = 0usize;
    while off < bytes.len() {
        let mut written = 0u32;
        let r = unsafe { WriteFile(h, Some(&bytes[off..]), Some(&mut written), None) };
        if r.is_err() || written == 0 {
            return false;
        }
        off += written as usize;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_space_bits() {
        // full-range RGB (bit1 = 0), BT.709 (bit2), nominal range 16-235 (=1) in bits 4-5
        assert_eq!(color_space(true, true, 1)._bitfield, (1 << 2) | (1 << 4));
        assert_eq!(color_space(false, false, 0)._bitfield, 1 << 1);
    }

    #[test]
    fn frame_size_is_nv12() {
        let c = ScalerCfg { hdr_white: None, adapter_index: 0, output_index: 0, origin_x: 0, origin_y: 0, out_w: 1920, out_h: 1080, fps: 60, cursor: true, start: Instant::now() };
        assert_eq!(c.frame_len(), 1920 * 1080 * 3 / 2);
    }
}
