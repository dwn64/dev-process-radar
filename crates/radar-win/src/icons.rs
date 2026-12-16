//! Fast, leak-free native Windows executable icon extraction and RGBA cache.
//!
//! Extracts true application icons directly from local PE binaries (`PrivateExtractIconsW`
//! with `ExtractIconExW` fallback) into compact 48×48 unmultiplied RGBA bitmaps using
//! RAII GDI/USER resource guards and premultiplied area downsampling. Never hits UNC or
//! network share paths and skips executables that embed no icon so the UI can paint a
//! crisp minimalist vector glyph instead.

use std::collections::HashSet;

use radar_core::{is_system_noise, normalize_icon_cache_key, SystemSnapshot};

/// Target icon dimension (pixels) cached per unique local `.exe` path (~9 KB RGBA8 each).
pub const DEFAULT_ICON_SIZE: u32 = 48;

/// Maximum number of unique executable paths tracked (hits + misses) per active window session.
pub const MAX_CACHED_KEYS: usize = 512;

/// Extracted application icon in unmultiplied RGBA8 layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedIcon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Validate a Windows executable path and normalize slashes (`\\` -> `\\`, stripping verbatim
/// prefixes) while strictly rejecting UNC, `\\wsl.localhost`, network, and POSIX paths.
pub fn local_win32_exe_path(exe_path: &str) -> Option<String> {
    normalize_icon_cache_key(exe_path)?;
    let trimmed = exe_path.trim();
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix(r"\??\"))
        .unwrap_or(trimmed);
    Some(stripped.replace('/', r"\"))
}

/// Convert a top-down 32bpp BGRA color buffer (and optional 32bpp AND mask) into unmultiplied RGBA8.
///
/// Legacy Windows icons frequently store all-zero alpha bytes paired with an opaque/transparent
/// 1-bit AND mask; when no nonzero alpha pixel exists in `color_bgra`, `mask_bgra` supplies crisp
/// silhouette transparency (`mask == 0` -> opaque, non-zero -> transparent).
pub fn bgra_icon_to_rgba(
    color_bgra: &[u8],
    mask_bgra: Option<&[u8]>,
    width: u32,
    height: u32,
) -> Option<ExtractedIcon> {
    let pixel_count = (width as usize).checked_mul(height as usize)?;
    let expected_bytes = pixel_count.checked_mul(4)?;
    if width == 0 || height == 0 || color_bgra.len() < expected_bytes {
        return None;
    }

    let color = &color_bgra[..expected_bytes];
    let has_alpha = color.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
    let mask = mask_bgra
        .filter(|m| m.len() >= expected_bytes)
        .map(|m| &m[..expected_bytes]);

    let mut rgba = Vec::with_capacity(expected_bytes);
    let mut any_opaque = false;

    for (idx, px) in color.as_chunks::<4>().0.iter().enumerate() {
        let [b, g, r, a] = [px[0], px[1], px[2], px[3]];
        if has_alpha {
            if a != 0 {
                any_opaque = true;
            }
            rgba.extend_from_slice(&[r, g, b, a]);
        } else if let Some(m) = mask {
            let off = idx * 4;
            let transparent = m[off] != 0 || m[off + 1] != 0 || m[off + 2] != 0;
            if transparent {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                any_opaque = true;
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        } else {
            any_opaque = true;
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }

    if !any_opaque {
        return None;
    }

    Some(ExtractedIcon {
        width,
        height,
        rgba,
    })
}

/// Convert a stacked monochrome `HICON` mask buffer (top half = AND mask, bottom half = XOR color)
/// into unmultiplied RGBA8.
pub fn monochrome_mask_to_rgba(
    mask_bgra: &[u8],
    width: u32,
    height: u32,
) -> Option<ExtractedIcon> {
    let plane_pixels = (width as usize).checked_mul(height as usize)?;
    let plane_bytes = plane_pixels.checked_mul(4)?;
    let total_bytes = plane_bytes.checked_mul(2)?;
    if width == 0 || height == 0 || mask_bgra.len() < total_bytes {
        return None;
    }

    let and_plane = &mask_bgra[..plane_bytes];
    let xor_plane = &mask_bgra[plane_bytes..total_bytes];

    let mut rgba = Vec::with_capacity(plane_bytes);
    let mut any_opaque = false;

    for i in 0..plane_pixels {
        let off = i * 4;
        let and_zero =
            and_plane[off] == 0 && and_plane[off + 1] == 0 && and_plane[off + 2] == 0;
        if and_zero {
            any_opaque = true;
            rgba.extend_from_slice(&[
                xor_plane[off + 2],
                xor_plane[off + 1],
                xor_plane[off],
                255,
            ]);
        } else {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        }
    }

    if !any_opaque {
        return None;
    }

    Some(ExtractedIcon {
        width,
        height,
        rgba,
    })
}

/// Premultiplied area-box downsample so oversized icons (e.g. 256×256) scale down cleanly
/// to `<= max_size` without dark fringe halos on semi-transparent edges.
pub fn downsample_rgba_box(icon: ExtractedIcon, max_size: u32) -> ExtractedIcon {
    if max_size == 0
        || icon.width == 0
        || icon.height == 0
        || (icon.width <= max_size && icon.height <= max_size)
    {
        return icon;
    }

    let sw = icon.width as usize;
    let sh = icon.height as usize;
    if icon.rgba.len() < sw.saturating_mul(sh).saturating_mul(4) {
        return icon;
    }

    let (dw, dh) = if sw >= sh {
        let h = ((sh as u64 * max_size as u64) / sw as u64).max(1) as usize;
        (max_size as usize, h)
    } else {
        let w = ((sw as u64 * max_size as u64) / sh as u64).max(1) as usize;
        (w, max_size as usize)
    };

    let mut out = Vec::with_capacity(dw * dh * 4);
    for dy in 0..dh {
        let y0 = (dy * sh) / dh;
        let y1 = (((dy + 1) * sh).div_ceil(dh)).min(sh).max(y0 + 1);
        for dx in 0..dw {
            let x0 = (dx * sw) / dw;
            let x1 = (((dx + 1) * sw).div_ceil(dw)).min(sw).max(x0 + 1);

            let mut sum_r = 0u64;
            let mut sum_g = 0u64;
            let mut sum_b = 0u64;
            let mut sum_a = 0u64;
            let mut count = 0u64;

            for sy in y0..y1 {
                let row_base = sy * sw;
                for sx in x0..x1 {
                    let off = (row_base + sx) * 4;
                    let r = icon.rgba[off] as u64;
                    let g = icon.rgba[off + 1] as u64;
                    let b = icon.rgba[off + 2] as u64;
                    let a = icon.rgba[off + 3] as u64;
                    sum_r += r * a;
                    sum_g += g * a;
                    sum_b += b * a;
                    sum_a += a;
                    count += 1;
                }
            }

            let out_a = ((sum_a + count / 2) / count.max(1)).min(255) as u8;
            if sum_a == 0 || out_a == 0 {
                out.extend_from_slice(&[0, 0, 0, 0]);
            } else {
                let out_r = ((sum_r + sum_a / 2) / sum_a).min(255) as u8;
                let out_g = ((sum_g + sum_a / 2) / sum_a).min(255) as u8;
                let out_b = ((sum_b + sum_a / 2) / sum_a).min(255) as u8;
                out.extend_from_slice(&[out_r, out_g, out_b, out_a]);
            }
        }
    }

    ExtractedIcon {
        width: dw as u32,
        height: dh as u32,
        rgba: out,
    }
}

/// Extract the primary icon from a local Windows executable at `target_size`×`target_size`.
///
/// Returns `None` on non-Windows targets, UNC/WSL/POSIX paths, or binaries without an
/// embedded icon resource. Never invokes `SHGetFileInfoW` shell fallbacks.
pub fn extract_exe_icon(exe_path: &str, target_size: u32) -> Option<ExtractedIcon> {
    #[cfg(windows)]
    {
        imp::extract_exe_icon_win(exe_path, target_size)
    }
    #[cfg(not(windows))]
    {
        let _ = (exe_path, target_size);
        None
    }
}

/// Per-session cache tracking which normalized local `.exe` paths have already been probed
/// (both successes and misses) so icons are never re-extracted on every snapshot tick.
#[derive(Debug, Default)]
pub struct IconExtractorCache {
    seen: HashSet<String>,
}

impl IconExtractorCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of tracked unique executable keys (hits + misses).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn seen_len(&self) -> usize {
        self.seen.len()
    }

    /// Clear tracked keys when the window hides to tray so reopening re-emits fresh icons.
    pub fn clear(&mut self) {
        self.seen.clear();
        self.seen.shrink_to_fit();
    }

    /// Extract newly seen local Windows executable icons for `snapshot` using a custom
    /// extraction callback (enables deterministic unit testing without PE files).
    pub(crate) fn extract_new_with<F>(
        &mut self,
        snapshot: &SystemSnapshot,
        max_per_tick: usize,
        mut extractor: F,
    ) -> Vec<(String, ExtractedIcon)>
    where
        F: FnMut(&str, u32) -> Option<ExtractedIcon>,
    {
        if max_per_tick == 0 || self.seen.len() >= MAX_CACHED_KEYS {
            return Vec::new();
        }

        let mut extracted = Vec::new();
        for pass_system in [false, true] {
            for proc in &snapshot.host_processes {
                if extracted.len() >= max_per_tick || self.seen.len() >= MAX_CACHED_KEYS {
                    return extracted;
                }
                if is_system_noise(proc) != pass_system || !proc.origin.is_windows() {
                    continue;
                }
                let Some(exe_path) = proc.exe_path.as_deref() else {
                    continue;
                };
                let Some(key) = normalize_icon_cache_key(exe_path) else {
                    continue;
                };
                if !self.seen.insert(key.clone()) {
                    continue;
                }
                if let Some(icon) = extractor(exe_path, DEFAULT_ICON_SIZE) {
                    extracted.push((key, icon));
                }
            }
        }

        extracted
    }

    /// Extract up to `max_per_tick` newly seen local `.exe` icons from `snapshot`.
    pub fn extract_new_for_snapshot(
        &mut self,
        snapshot: &SystemSnapshot,
        max_per_tick: usize,
    ) -> Vec<(String, ExtractedIcon)> {
        self.extract_new_with(snapshot, max_per_tick, extract_exe_icon)
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr::null_mut;

    use windows_sys::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ,
    };
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, GetIconInfo, PrivateExtractIconsW, HICON, ICONINFO,
    };

    use super::{
        bgra_icon_to_rgba, downsample_rgba_box, local_win32_exe_path, monochrome_mask_to_rgba,
        ExtractedIcon, DEFAULT_ICON_SIZE,
    };

    const MAX_BITMAP_DIM: i32 = 512;

    struct IconGuard(HICON);
    impl Drop for IconGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = DestroyIcon(self.0);
                }
            }
        }
    }

    struct BitmapGuard(HBITMAP);
    impl Drop for BitmapGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = DeleteObject(self.0 as HGDIOBJ);
                }
            }
        }
    }

    struct ScreenDcGuard(HDC);
    impl Drop for ScreenDcGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = ReleaseDC(null_mut(), self.0);
                }
            }
        }
    }

    fn read_bitmap_bgra(hdc: HDC, hbm: HBITMAP, width: i32, rows: i32) -> Option<Vec<u8>> {
        if width <= 0 || rows <= 0 || width > MAX_BITMAP_DIM || rows > MAX_BITMAP_DIM * 2 {
            return None;
        }
        let byte_len = (width as usize)
            .checked_mul(rows as usize)?
            .checked_mul(4)?;
        let mut buf = vec![0u8; byte_len];
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -rows, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };

        let copied = unsafe {
            GetDIBits(
                hdc,
                hbm,
                0,
                rows as u32,
                buf.as_mut_ptr() as *mut c_void,
                &mut bmi,
                DIB_RGB_COLORS,
            )
        };
        if copied == 0 {
            None
        } else {
            Some(buf)
        }
    }

    pub fn extract_exe_icon_win(exe_path: &str, target_size: u32) -> Option<ExtractedIcon> {
        let local_path = local_win32_exe_path(exe_path)?;
        let wide: Vec<u16> = local_path.encode_utf16().chain(std::iter::once(0)).collect();
        let size_px = target_size.clamp(16, 256);

        let mut hicon: HICON = null_mut();
        let mut icon_id: u32 = 0;
        let extracted = unsafe {
            PrivateExtractIconsW(
                wide.as_ptr(),
                0,
                size_px as i32,
                size_px as i32,
                &mut hicon,
                &mut icon_id,
                1,
                0,
            )
        };
        if extracted == 0 || extracted == u32::MAX || hicon.is_null() {
            hicon = null_mut();
            let fallback =
                unsafe { ExtractIconExW(wide.as_ptr(), 0, &mut hicon, null_mut(), 1) };
            if fallback == 0 || fallback == u32::MAX || hicon.is_null() {
                if !hicon.is_null() {
                    unsafe {
                        let _ = DestroyIcon(hicon);
                    }
                }
                return None;
            }
        }
        let _icon_guard = IconGuard(hicon);

        let mut info = ICONINFO::default();
        if unsafe { GetIconInfo(hicon, &mut info) } == 0 {
            return None;
        }
        let _color_guard = BitmapGuard(info.hbmColor);
        let _mask_guard = BitmapGuard(info.hbmMask);

        let hdc = unsafe { GetDC(null_mut()) };
        if hdc.is_null() {
            return None;
        }
        let _dc_guard = ScreenDcGuard(hdc);

        let max_dim = if target_size > 0 {
            target_size
        } else {
            DEFAULT_ICON_SIZE
        };

        if !info.hbmColor.is_null() {
            let mut bm = BITMAP::default();
            if unsafe {
                GetObjectW(
                    info.hbmColor as HGDIOBJ,
                    size_of::<BITMAP>() as i32,
                    &mut bm as *mut BITMAP as *mut c_void,
                )
            } == 0
            {
                return None;
            }
            let w = bm.bmWidth;
            let h = bm.bmHeight.abs();
            if !(1..=MAX_BITMAP_DIM).contains(&w) || !(1..=MAX_BITMAP_DIM).contains(&h) {
                return None;
            }
            let color_bgra = read_bitmap_bgra(hdc, info.hbmColor, w, h)?;
            let mask_bgra = if !info.hbmMask.is_null() {
                read_bitmap_bgra(hdc, info.hbmMask, w, h)
            } else {
                None
            };
            let rgba = bgra_icon_to_rgba(&color_bgra, mask_bgra.as_deref(), w as u32, h as u32)?;
            Some(downsample_rgba_box(rgba, max_dim))
        } else if !info.hbmMask.is_null() {
            let mut bm = BITMAP::default();
            if unsafe {
                GetObjectW(
                    info.hbmMask as HGDIOBJ,
                    size_of::<BITMAP>() as i32,
                    &mut bm as *mut BITMAP as *mut c_void,
                )
            } == 0
            {
                return None;
            }
            let w = bm.bmWidth;
            let full_h = bm.bmHeight.abs();
            let h = full_h / 2;
            if !(1..=MAX_BITMAP_DIM).contains(&w) || !(1..=MAX_BITMAP_DIM).contains(&h) {
                return None;
            }
            let mask_bgra = read_bitmap_bgra(hdc, info.hbmMask, w, h * 2)?;
            let rgba = monochrome_mask_to_rgba(&mask_bgra, w as u32, h as u32)?;
            Some(downsample_rgba_box(rgba, max_dim))
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use radar_core::{DevContext, ProcessInfo, ProcessOrigin, TrustStatus};

    use super::*;

    fn test_proc(pid: u32, name: &str, exe_path: Option<&str>, sys: bool) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid: if sys { 4 } else { 100 },
            origin: ProcessOrigin::Windows,
            name: name.to_string(),
            exe_path: exe_path.map(ToString::to_string),
            cmdline: None,
            cwd: None,
            cpu_percent: 1.0,
            memory_bytes: 32 * 1024 * 1024,
            private_bytes: None,
            thread_count: 1,
            handle_count: None,
            session_id: Some(1),
            created_at_ms: None,
            user: None,
            start_time_ticks: 1000 + pid as u64,
            description: None,
            signer: None,
            trust: if sys {
                TrustStatus::MicrosoftSigned
            } else {
                TrustStatus::VerifiedVendor
            },
            access_denied: false,
            is_system: sys,
            is_wow64: false,
            ports: Vec::new(),
            dev: DevContext::default(),
        }
    }

    #[test]
    fn converts_32bpp_bgra_and_legacy_and_mask_correctly() {
        // 2x1 pixels with native non-zero alpha: BGRA blue+alpha and red+semi-alpha
        let native_bgra = vec![240, 20, 10, 255, 10, 30, 220, 128];
        let out = bgra_icon_to_rgba(&native_bgra, None, 2, 1).expect("valid 32bpp icon");
        assert_eq!(out.rgba, vec![10, 20, 240, 255, 220, 30, 10, 128]);

        // Legacy 0-alpha color buffer uses 32bpp mask (pixel 0 opaque 0x00, pixel 1 transparent 0xFF)
        let legacy_bgra = vec![200, 100, 50, 0, 255, 255, 255, 0];
        let mask_bgra = vec![0, 0, 0, 0, 255, 255, 255, 0];
        let legacy_out =
            bgra_icon_to_rgba(&legacy_bgra, Some(&mask_bgra), 2, 1).expect("legacy masked icon");
        assert_eq!(legacy_out.rgba, vec![50, 100, 200, 255, 0, 0, 0, 0]);

        // All-transparent masked buffer must return None
        let full_mask = vec![255u8; 2 * 4];
        assert!(bgra_icon_to_rgba(&legacy_bgra, Some(&full_mask), 2, 1).is_none());
    }

    #[test]
    fn converts_monochrome_mask_icon_cleanly() {
        // 2x1 monochrome: top plane AND [black(0), white(255)], bottom plane XOR [green, blue]
        let mask = vec![
            0, 0, 0, 0, 255, 255, 255, 0, // AND plane
            20, 220, 10, 0, 255, 0, 0, 0, // XOR plane (BGRA)
        ];
        let icon = monochrome_mask_to_rgba(&mask, 2, 1).expect("monochrome icon");
        assert_eq!(icon.rgba, vec![10, 220, 20, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn downsamples_256px_with_premultiplied_alpha_without_black_fringe() {
        let size = 256u32;
        let mut rgba = vec![0u8; (size * size * 4) as usize];
        for y in 0..size {
            for x in 0..size {
                let off = ((y * size + x) * 4) as usize;
                // Left half opaque bright emerald, right half transparent (0,0,0,0)
                if x < 128 {
                    rgba[off] = 40;
                    rgba[off + 1] = 220;
                    rgba[off + 2] = 140;
                    rgba[off + 3] = 255;
                }
            }
        }
        let down = downsample_rgba_box(
            ExtractedIcon {
                width: size,
                height: size,
                rgba,
            },
            48,
        );
        assert_eq!(down.width, 48);
        assert_eq!(down.height, 48);
        // Edge pixels straddling x=128 should still retain true emerald RGB rather than black
        for y in 0..48usize {
            let row = &down.rgba[y * 48 * 4..(y + 1) * 48 * 4];
            let edge = &row[23 * 4..24 * 4];
            if edge[3] > 0 {
                assert!(edge[1] >= 200, "unexpected dark fringe at edge: {edge:?}");
            }
            assert_eq!(&row[0..4], &[40, 220, 140, 255]);
            assert_eq!(&row[47 * 4..48 * 4], &[0, 0, 0, 0]);
        }
    }

    #[test]
    fn icon_cache_deduplicates_prioritizes_user_apps_and_resets_cleanly() {
        let mut snap = SystemSnapshot::default();
        snap.host_processes.push(test_proc(
            100,
            "svchost.exe",
            Some(r"C:\Windows\System32\svchost.exe"),
            true,
        ));
        snap.host_processes.push(test_proc(
            200,
            "node.exe",
            Some(r"C:\Program Files\nodejs\node.exe"),
            false,
        ));
        snap.host_processes.push(test_proc(
            201,
            "node.exe",
            Some(r"c:\program files\nodejs\NODE.EXE"),
            false,
        ));
        snap.host_processes.push(test_proc(
            202,
            "unc.exe",
            Some(r"\\server\share\app.exe"),
            false,
        ));

        let mut cache = IconExtractorCache::new();
        let mut calls = 0usize;
        let icons = cache.extract_new_with(&snap, 1, |path, sz| {
            calls += 1;
            assert!(path.to_ascii_lowercase().contains("node.exe"));
            assert_eq!(sz, DEFAULT_ICON_SIZE);
            Some(ExtractedIcon {
                width: 2,
                height: 2,
                rgba: vec![255; 16],
            })
        });
        assert_eq!(calls, 1);
        assert_eq!(icons.len(), 1);
        assert_eq!(icons[0].0, r"c:\program files\nodejs\node.exe");

        // Second tick picks up the system binary; duplicate node & UNC path are skipped
        let icons2 = cache.extract_new_with(&snap, 8, |_, _| None);
        assert!(icons2.is_empty());
        assert_eq!(cache.seen_len(), 2);

        // Repeated call does not re-probe misses
        let mut reprobed = false;
        let _ = cache.extract_new_with(&snap, 8, |_, _| {
            reprobed = true;
            None
        });
        assert!(!reprobed);

        cache.clear();
        assert_eq!(cache.seen_len(), 0);
    }
}
