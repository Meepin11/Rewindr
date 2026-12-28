//! Monitor detection. Everything here is read from Windows at runtime (nothing hardcoded).

use serde::Serialize;
use windows::core::{Interface, PCWSTR};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709};
use windows::Win32::Graphics::Dxgi::IDXGIOutput6;
use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayDevicesW, EnumDisplaySettingsW, DEVMODEW, DISPLAY_DEVICEW, ENUM_CURRENT_SETTINGS,
};

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Monitor {
    /// Stable id: Windows device name such as `\\.\DISPLAY2`.
    pub id: String,
    /// The number shown in Windows "Display settings" (DISPLAYn).
    pub number: u32,
    pub name: String,
    pub adapter: String,
    pub adapter_index: u32,
    /// Output index on that adapter, as used by Desktop Duplication.
    pub output_index: u32,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
    /// Windows SDR reference white in units of 80 nits, only for an active HDR output.
    pub hdr_white: Option<u32>,
}

pub(crate) fn wstr(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn display_number(device: &str) -> u32 {
    device
        .trim_start_matches("\\\\.\\DISPLAY")
        .parse::<u32>()
        .unwrap_or(0)
}

fn friendly_name(device: &str) -> String {
    unsafe {
        let wide: Vec<u16> = device.encode_utf16().chain(std::iter::once(0)).collect();
        let mut dd = DISPLAY_DEVICEW { cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if EnumDisplayDevicesW(PCWSTR(wide.as_ptr()), 0, &mut dd, 0).as_bool() {
            let n = wstr(&dd.DeviceString);
            if !n.is_empty() {
                return n;
            }
        }
    }
    "Display".into()
}

/// Real monitor model names (from the display's EDID) keyed by GDI device name.
fn display_info() -> std::collections::HashMap<String, (String, u32)> {
    use windows::Win32::Devices::Display::*;
    let mut out = std::collections::HashMap::new();
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None) != windows::Win32::Foundation::WIN32_ERROR(0) {
            return out;
        }
        for p in paths.iter().take(np as usize) {
            let mut src = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
            src.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
            src.header.size = std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
            src.header.adapterId = p.sourceInfo.adapterId;
            src.header.id = p.sourceInfo.id;
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }
            let mut tgt = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            tgt.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            tgt.header.size = std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            tgt.header.adapterId = p.targetInfo.adapterId;
            tgt.header.id = p.targetInfo.id;
            if DisplayConfigGetDeviceInfo(&mut tgt.header) != 0 {
                continue;
            }
            let gdi = wstr(&src.viewGdiDeviceName);
            let name = wstr(&tgt.monitorFriendlyDeviceName);
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL::default();
            white.header = tgt.header;
            white.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
            white.header.size = std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32;
            let level = if DisplayConfigGetDeviceInfo(&mut white.header) == 0 && white.SDRWhiteLevel > 0 {
                white.SDRWhiteLevel
            } else {
                1000
            };
            if !gdi.is_empty() {
                out.insert(gdi, (name.trim().to_string(), level));
            }
        }
    }
    out
}

/// Enumerate every monitor attached to the desktop.
pub fn list() -> Vec<Monitor> {
    let mut out = Vec::new();
    let displays = display_info();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            tracing::error!("could not create DXGI factory");
            return out;
        };
        let mut a = 0u32;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            let desc = adapter.GetDesc1().ok();
            let (adapter_name, software) = match &desc {
                Some(d) => (wstr(&d.Description), (d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0),
                None => ("Unknown adapter".to_string(), false),
            };
            if !software {
                let mut o = 0u32;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    if let Ok(od) = output.GetDesc() {
                        if od.AttachedToDesktop.as_bool() {
                            let dev = wstr(&od.DeviceName);
                            let wide: Vec<u16> = dev.encode_utf16().chain(std::iter::once(0)).collect();
                            let mut dm = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() };
                            let ok = EnumDisplaySettingsW(PCWSTR(wide.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm).as_bool();
                            let r = od.DesktopCoordinates;
                            let (w, h) = if ok && dm.dmPelsWidth > 0 {
                                (dm.dmPelsWidth, dm.dmPelsHeight)
                            } else {
                                ((r.right - r.left) as u32, (r.bottom - r.top) as u32)
                            };
                            let info = displays.get(&dev);
                            let hdr = output.cast::<IDXGIOutput6>().ok().and_then(|o| o.GetDesc1().ok())
                                .is_some_and(|d| matches!(d.ColorSpace, DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 | DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709));
                            out.push(Monitor {
                                number: display_number(&dev),
                                name: info.filter(|(name, _)| !name.is_empty()).map(|(name, _)| name.clone()).unwrap_or_else(|| friendly_name(&dev)),
                                hdr_white: hdr.then(|| info.map_or(1000, |(_, level)| *level)),
                                id: dev,
                                adapter: adapter_name.clone(),
                                adapter_index: a,
                                output_index: o,
                                width: w,
                                height: h,
                                refresh_hz: if ok { dm.dmDisplayFrequency } else { 0 },
                                x: r.left,
                                y: r.top,
                                primary: r.left == 0 && r.top == 0,
                            });
                        }
                    }
                    o += 1;
                }
            }
            a += 1;
        }
    }
    out.sort_by_key(|m| m.number);
    out
}

/// Include the DXGI binding even when the Windows display name and geometry are unchanged.
pub(crate) fn signature(m: &Monitor) -> String {
    format!("{}:{}:{}:{}:{}x{}@{},{}:{}:hdr={:?}", m.id, m.adapter, m.adapter_index, m.output_index, m.width, m.height, m.refresh_hz, m.x, m.y, m.hdr_white)
}

/// Resolve the monitor to record: the configured one if still connected, else primary.
/// The bool says whether we had to fall back (so the UI can tell the user).
pub fn resolve<'a>(all: &'a [Monitor], wanted_id: &str) -> Option<(&'a Monitor, bool)> {
    if !wanted_id.is_empty() {
        if let Some(m) = all.iter().find(|m| m.id.eq_ignore_ascii_case(wanted_id)) {
            return Some((m, false));
        }
    }
    let fallback = all.iter().find(|m| m.primary).or_else(|| all.first())?;
    Some((fallback, !wanted_id.is_empty()))
}

/// The resolutions this monitor can honestly offer. Never upscales beyond the source.
pub fn supported_resolutions(m: &Monitor) -> Vec<(&'static str, u32, u32)> {
    [("720p", 1280, 720), ("1080p", 1920, 1080), ("1440p", 2560, 1440), ("2160p", 3840, 2160)]
        .into_iter()
        .filter(|(_, _, h)| *h <= m.height)
        .collect()
}

/// Output size for a resolution setting. "auto" = native size. Aspect ratio is preserved
/// (e.g. ultrawide), height is the named value, width is rounded to an even number.
pub fn output_size(m: &Monitor, resolution: &str) -> (u32, u32) {
    let target_h = match resolution {
        "720p" => 720,
        "1080p" => 1080,
        "1440p" => 1440,
        "2160p" => 2160,
        _ => m.height,
    };
    if target_h >= m.height {
        return (m.width & !1, m.height & !1); // never upscale
    }
    let w = ((m.width as f64) * (target_h as f64) / (m.height as f64)).round() as u32;
    (w & !1, target_h & !1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mon(id: &str, n: u32, w: u32, h: u32, primary: bool) -> Monitor {
        Monitor {
            id: id.into(), number: n, name: "M".into(), adapter: "A".into(), adapter_index: 0,
            output_index: n - 1, width: w, height: h, refresh_hz: 60, x: 0, y: 0, primary, hdr_white: None,
        }
    }

    #[test]
    fn hdr_toggle_and_sdr_white_changes_invalidate_capture() {
        let mut m = mon("display", 1, 1920, 1080, true);
        let sdr = signature(&m);
        m.hdr_white = Some(1000);
        let hdr = signature(&m);
        assert_ne!(sdr, hdr);
        m.hdr_white = Some(2500);
        assert_ne!(hdr, signature(&m));
        m.hdr_white = None;
        assert_eq!(sdr, signature(&m));
    }

    #[test]
    fn remapped_display_restarts_capture_even_with_same_geometry() {
        let original = mon(r"\\.\DISPLAY2", 2, 1920, 1080, false);
        let mut remapped = original.clone();
        remapped.adapter_index = 1;
        assert_ne!(signature(&original), signature(&remapped));
        remapped.adapter_index = original.adapter_index;
        remapped.output_index = 0;
        assert_ne!(signature(&original), signature(&remapped));
        assert_eq!(resolve(&[remapped], r"\\.\display2").unwrap().1, false);
    }

    #[test]
    fn resolve_prefers_configured_then_primary() {
        let all = vec![mon("\\\\.\\DISPLAY1", 1, 2560, 1440, true), mon("\\\\.\\DISPLAY2", 2, 1920, 1080, false)];
        assert_eq!(resolve(&all, "\\\\.\\DISPLAY2").unwrap(), (&all[1], false));
        // disconnected monitor => primary + fallback flag so the UI can explain
        assert_eq!(resolve(&all, "\\\\.\\DISPLAY9").unwrap(), (&all[0], true));
        assert_eq!(resolve(&all, "").unwrap(), (&all[0], false));
        assert!(resolve(&[], "x").is_none());
    }

    #[test]
    fn never_upscales() {
        let hd = mon("a", 1, 1920, 1080, true);
        assert_eq!(output_size(&hd, "2160p"), (1920, 1080));
        assert_eq!(output_size(&hd, "720p"), (1280, 720));
        let names: Vec<_> = supported_resolutions(&hd).iter().map(|r| r.0).collect();
        assert_eq!(names, vec!["720p", "1080p"]);
    }

    #[test]
    fn keeps_aspect_ratio_for_ultrawide() {
        let uw = mon("a", 1, 3440, 1440, true);
        assert_eq!(output_size(&uw, "1080p"), (2580, 1080));
        assert_eq!(output_size(&uw, "auto"), (3440, 1440));
    }
}
