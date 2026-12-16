//! Zero-dependency OS system font discovery and installation for **Dev Process Radar**.
//!
//! Dynamically loads crisp native desktop fonts at startup (Windows: `Segoe UI` /
//! `Segoe UI Variable` + `Consolas` / `Cascadia Mono` + `Microsoft YaHei UI` / CJK fallback;
//! Linux: `Inter` / `Noto Sans` / `Ubuntu Sans` / `Liberation Sans` / `DejaVu Sans` +
//! `JetBrains Mono` / `Fira Code` / `Noto Sans Mono` / `DejaVu Sans Mono` + `Noto Sans CJK`)
//! while preserving `egui`'s built-in fonts as guaranteed zero-panic fallbacks.
//!
//! On Windows, system fonts are mapped read-only into memory (`CreateFileMappingW` /
//! `MapViewOfFile`) and exposed as `&'static [u8]` (`Cow::Borrowed`), avoiding private-heap
//! copies of multi-megabyte CJK font packs while always rendering CJK text on the first frame.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

/// Hard upper bound on a single font file read/mapping (48 MiB) to guard against malformed inputs.
const MAX_FONT_FILE_BYTES: usize = 48 * 1024 * 1024;

/// Process-wide cached font definitions so reopening the window never re-reads or re-maps fonts.
static CACHED_FONT_DEFS: OnceLock<(FontDefinitions, LoadedFonts)> = OnceLock::new();

/// Diagnostic summary of which OS fonts were loaded and registered into `egui`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LoadedFonts {
    pub proportional: Option<String>,
    pub proportional_symbols: Option<String>,
    pub monospace: Option<String>,
    pub cjk_fallback: Option<String>,
}

struct FontCandidate {
    id: &'static str,
    path: PathBuf,
    ttc_index: u32,
    tweak: FontTweak,
}

impl FontCandidate {
    fn new(id: &'static str, path: impl Into<PathBuf>) -> Self {
        Self {
            id,
            path: path.into(),
            ttc_index: 0,
            tweak: FontTweak::default(),
        }
    }

    fn with_index(mut self, ttc_index: u32) -> Self {
        self.ttc_index = ttc_index;
        self
    }

    fn with_tweak(mut self, tweak: FontTweak) -> Self {
        self.tweak = tweak;
        self
    }
}

/// Discover installed OS proportional, monospace, symbol, and CJK fallback fonts and install
/// them into `ctx`. Results are cached process-wide across window open/close cycles.
pub fn install_system_fonts(ctx: &egui::Context) -> LoadedFonts {
    let (defs, loaded) = build_font_definitions();
    ctx.set_fonts(defs);
    loaded
}

/// Return the cached [`egui::FontDefinitions`] table augmented with native OS proportional,
/// symbol, monospace, and CJK fallback fonts.
pub fn build_font_definitions() -> (FontDefinitions, LoadedFonts) {
    CACHED_FONT_DEFS
        .get_or_init(build_font_definitions_impl)
        .clone()
}

fn build_font_definitions_impl() -> (FontDefinitions, LoadedFonts) {
    let mut defs = FontDefinitions::default();
    let mut loaded = LoadedFonts::default();

    // 1. Primary proportional UI font
    let primary_prop_id = load_first_static(&proportional_candidates(), &mut defs);
    if let Some(ref id) = primary_prop_id {
        insert_at_priority(&mut defs, FontFamily::Proportional, 0, id);
        loaded.proportional = Some(id.clone());
    }

    // 2. Symbol-complete proportional fallback (ensures monochrome arrows `→↑↓` never fall back
    //    to oversized emoji glyphs when a primary UI font such as Ubuntu Sans omits arrow blocks).
    if primary_prop_id.as_deref().is_some_and(needs_symbol_fallback) {
        if let Some(sym_id) = load_first_static(&symbol_fallback_candidates(), &mut defs) {
            if Some(sym_id.as_str()) != primary_prop_id.as_deref() {
                insert_at_priority(
                    &mut defs,
                    FontFamily::Proportional,
                    usize::from(primary_prop_id.is_some()),
                    &sym_id,
                );
                loaded.proportional_symbols = Some(sym_id);
            }
        }
    }

    // 3. Primary monospace font for tabular PIDs, ports, memory, CPU, and command lines
    if let Some(mono_id) = load_first_static(&monospace_candidates(), &mut defs) {
        insert_at_priority(&mut defs, FontFamily::Monospace, 0, &mono_id);
        loaded.monospace = Some(mono_id);
    }

    // 4. Native CJK fallback inserted right after primary OS fonts (before egui's built-in
    //    Ubuntu-Light / Hack / emoji packs) so Chinese/Japanese/Korean text always renders crisply.
    if let Some(cjk_id) = load_first_static(&cjk_fallback_candidates(), &mut defs) {
        let prop_idx =
            usize::from(loaded.proportional.is_some()) + usize::from(loaded.proportional_symbols.is_some());
        let mono_idx = usize::from(loaded.monospace.is_some());
        insert_at_priority(&mut defs, FontFamily::Proportional, prop_idx, &cjk_id);
        insert_at_priority(&mut defs, FontFamily::Monospace, mono_idx, &cjk_id);
        loaded.cjk_fallback = Some(cjk_id);
    }

    (defs, loaded)
}

fn needs_symbol_fallback(font_id: &str) -> bool {
    matches!(font_id, "sys_ubuntu_sans" | "sys_ubuntu" | "sys_inter")
}

/// Insert `font_id` into `family` at `insert_at` (clamped to list bounds) if not already present.
fn insert_at_priority(
    defs: &mut FontDefinitions,
    family: FontFamily,
    insert_at: usize,
    font_id: &str,
) {
    let Some(list) = defs.families.get_mut(&family) else {
        return;
    };
    if list.iter().any(|existing| existing == font_id) {
        return;
    }
    let idx = insert_at.min(list.len());
    list.insert(idx, font_id.to_string());
}

fn load_first_static(
    candidates: &[FontCandidate],
    defs: &mut FontDefinitions,
) -> Option<String> {
    for cand in candidates {
        if let Some(font_data) = load_static_font(&cand.path, cand.ttc_index, cand.tweak) {
            defs.font_data
                .insert(cand.id.to_string(), Arc::new(font_data));
            return Some(cand.id.to_string());
        }
    }
    None
}

/// Load a system font as zero-copy `'static` borrowed bytes (`Cow::Borrowed`) so `epaint` uses
/// `ab_glyph::FontRef` directly without cloning multi-megabyte font buffers on the heap.
fn load_static_font(path: &Path, ttc_index: u32, tweak: FontTweak) -> Option<FontData> {
    #[cfg(target_os = "windows")]
    match map_font_file_readonly(path, ttc_index, tweak) {
        MapAttempt::Mapped(data) => return Some(data),
        MapAttempt::Invalid => return None,
        MapAttempt::MappingUnsupported => {}
    }
    read_leaked_font(path, ttc_index, tweak)
}

#[cfg(target_os = "windows")]
enum MapAttempt {
    Mapped(FontData),
    Invalid,
    MappingUnsupported,
}

#[cfg(target_os = "windows")]
fn map_font_file_readonly(path: &Path, ttc_index: u32, tweak: FontTweak) -> MapAttempt {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_READ, PAGE_READONLY,
    };

    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_DELETE: u32 = 0x0000_0004;

    static MAPPED_FONT_FILES: OnceLock<Mutex<Vec<std::fs::File>>> = OnceLock::new();

    // Open read-only without FILE_SHARE_WRITE so external processes cannot overwrite mapped pages.
    let Ok(file) = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .open(path)
    else {
        return MapAttempt::Invalid;
    };
    let Ok(meta) = file.metadata() else {
        return MapAttempt::Invalid;
    };
    let Ok(len) = usize::try_from(meta.len()) else {
        return MapAttempt::Invalid;
    };
    if !meta.is_file() || !(12..=MAX_FONT_FILE_BYTES).contains(&len) {
        return MapAttempt::Invalid;
    }

    // SAFETY: `file` is an open readable file handle of verified length `len` (`12..=48 MiB`).
    // `mapping` is closed immediately after `MapViewOfFile`, and on failure we abort cleanly.
    let (view, slice) = unsafe {
        let mapping = CreateFileMappingW(
            file.as_raw_handle() as _,
            std::ptr::null(),
            PAGE_READONLY,
            0,
            0,
            std::ptr::null(),
        );
        if mapping.is_null() {
            return MapAttempt::MappingUnsupported;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, len);
        let _ = CloseHandle(mapping);
        if view.Value.is_null() {
            return MapAttempt::MappingUnsupported;
        }
        let slice = std::slice::from_raw_parts(view.Value as *const u8, len);
        (view, slice)
    };

    let Some(resolved_index) = validate_sfnt_header(slice, ttc_index) else {
        // SAFETY: `view` was mapped above and no reference outlives this block.
        unsafe {
            let _ = UnmapViewOfFile(view);
        }
        return MapAttempt::Invalid;
    };

    // Keep the underlying file handle open for the process lifetime to retain share-mode protection
    // while `slice` remains mapped read-only as `'static`.
    let files = MAPPED_FONT_FILES.get_or_init(|| Mutex::new(Vec::new()));
    files
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push(file);

    let mut data = FontData::from_static(slice);
    data.index = resolved_index;
    data.tweak = tweak;
    MapAttempt::Mapped(data)
}

fn read_and_validate_bytes(path: &Path, ttc_index: u32) -> Option<(Vec<u8>, u32)> {
    let meta = std::fs::metadata(path).ok()?;
    let len = usize::try_from(meta.len()).ok()?;
    if !meta.is_file() || !(12..=MAX_FONT_FILE_BYTES).contains(&len) {
        return None;
    }

    let bytes = std::fs::read(path).ok()?;
    let resolved_index = validate_sfnt_header(&bytes, ttc_index)?;
    Some((bytes, resolved_index))
}

fn read_leaked_font(path: &Path, ttc_index: u32, tweak: FontTweak) -> Option<FontData> {
    let (bytes, resolved_index) = read_and_validate_bytes(path, ttc_index)?;
    let static_bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    let mut data = FontData::from_static(static_bytes);
    data.index = resolved_index;
    data.tweak = tweak;
    Some(data)
}

#[cfg(test)]
fn load_font_data_from_path(path: &Path, ttc_index: u32, tweak: FontTweak) -> Option<FontData> {
    let (bytes, resolved_index) = read_and_validate_bytes(path, ttc_index)?;
    let mut data = FontData::from_owned(bytes);
    data.index = resolved_index;
    data.tweak = tweak;
    Some(data)
}

#[inline]
fn is_single_sfnt_tag(tag: &[u8]) -> bool {
    // Standard TrueType (`\0\x01\0\0`), OpenType CFF (`OTTO`), Apple TrueType (`true`)
    matches!(tag, [0x00, 0x01, 0x00, 0x00] | b"OTTO" | b"true")
}

/// Validate sfnt / TrueType Collection magic bytes, face offset table, and clamp `ttc_index`.
fn validate_sfnt_header(bytes: &[u8], requested_index: u32) -> Option<u32> {
    if bytes.len() < 12 {
        return None;
    }
    let tag: [u8; 4] = bytes[0..4].try_into().ok()?;
    if is_single_sfnt_tag(&tag) {
        return Some(0);
    }
    if &tag == b"ttcf" {
        let num_fonts = u32::from_be_bytes(bytes[8..12].try_into().ok()?);
        if num_fonts == 0 {
            return None;
        }
        let resolved = if requested_index < num_fonts {
            requested_index
        } else {
            0
        };
        let table_bytes = (num_fonts as usize).checked_mul(4)?;
        let table_end = 12usize.checked_add(table_bytes)?;
        if table_end > bytes.len() {
            return None;
        }
        let off_pos = 12usize + (resolved as usize) * 4;
        let face_off = u32::from_be_bytes(bytes[off_pos..off_pos + 4].try_into().ok()?) as usize;
        let face_end = face_off.checked_add(12)?;
        if face_end > bytes.len() {
            return None;
        }
        if !is_single_sfnt_tag(&bytes[face_off..face_off + 4]) {
            return None;
        }
        return Some(resolved);
    }
    None
}

#[cfg(target_os = "windows")]
fn windows_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let user_fonts = PathBuf::from(local_app_data)
            .join("Microsoft")
            .join("Windows")
            .join("Fonts");
        if user_fonts.is_dir() {
            dirs.push(user_fonts);
        }
    }
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    dirs.push(PathBuf::from(windir).join("Fonts"));
    dirs
}

#[cfg(target_os = "windows")]
fn proportional_candidates() -> Vec<FontCandidate> {
    let dirs = windows_font_dirs();
    let specs: &[(&'static str, &[&str])] = &[
        ("sys_segoe_ui", &["segoeui.ttf"]),
        ("sys_segoe_ui_var", &["SegUIVar.ttf", "SegoeUIVariable.ttf"]),
        ("sys_inter", &["Inter-Regular.ttf", "InterVariable.ttf"]),
        ("sys_arial", &["arial.ttf"]),
    ];
    expand_windows_candidates(&dirs, specs, 0, FontTweak::default())
}

#[cfg(target_os = "windows")]
fn symbol_fallback_candidates() -> Vec<FontCandidate> {
    let dirs = windows_font_dirs();
    expand_windows_candidates(
        &dirs,
        &[("sys_segoe_ui_sym", &["seguisym.ttf", "segoeui.ttf"])],
        0,
        FontTweak::default(),
    )
}

#[cfg(target_os = "windows")]
fn monospace_candidates() -> Vec<FontCandidate> {
    let dirs = windows_font_dirs();
    let specs: &[(&'static str, &[&str])] = &[
        ("sys_consolas", &["consola.ttf"]),
        ("sys_cascadia_mono", &["CascadiaMono.ttf", "CascadiaCode.ttf"]),
        ("sys_jetbrains_mono", &["JetBrainsMono-Regular.ttf"]),
        ("sys_lucida_console", &["lucon.ttf"]),
    ];
    expand_windows_candidates(&dirs, specs, 0, FontTweak::default())
}

#[cfg(target_os = "windows")]
fn cjk_fallback_candidates() -> Vec<FontCandidate> {
    let dirs = windows_font_dirs();
    let mut out = Vec::new();
    // Microsoft YaHei UI / JhengHei UI are face index 1 in `msyh.ttc` / `msjh.ttc`.
    out.extend(expand_windows_candidates(
        &dirs,
        &[
            ("sys_msyh_ui", &["msyh.ttc", "msyh.ttf"]),
            ("sys_msjh_ui", &["msjh.ttc", "msjh.ttf"]),
        ],
        1,
        FontTweak::default(),
    ));
    out.extend(expand_windows_candidates(
        &dirs,
        &[
            ("sys_dengxian", &["Deng.ttf", "deng.ttf"]),
            ("sys_simhei", &["simhei.ttf"]),
            ("sys_simsun", &["simsun.ttc", "simsun.ttf"]),
            ("sys_yu_gothic", &["YuGothR.ttc", "yugothr.ttc"]),
            ("sys_malgun", &["malgun.ttf"]),
        ],
        0,
        FontTweak::default(),
    ));
    out
}

#[cfg(target_os = "windows")]
fn expand_windows_candidates(
    dirs: &[PathBuf],
    specs: &[(&'static str, &[&str])],
    ttc_index: u32,
    tweak: FontTweak,
) -> Vec<FontCandidate> {
    let mut out = Vec::new();
    for &(id, files) in specs {
        for dir in dirs {
            for file in files {
                out.push(
                    FontCandidate::new(id, dir.join(file))
                        .with_index(ttc_index)
                        .with_tweak(tweak),
                );
            }
        }
    }
    out
}

#[cfg(not(target_os = "windows"))]
fn linux_user_font_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share/fonts"))
}

#[cfg(not(target_os = "windows"))]
fn proportional_candidates() -> Vec<FontCandidate> {
    let mut out = Vec::new();
    if let Some(user_dir) = linux_user_font_dir() {
        for file in ["Inter-Regular.ttf", "InterVariable.ttf", "NotoSans-Regular.ttf"] {
            out.push(FontCandidate::new("sys_inter", user_dir.join(file)));
        }
    }
    let system_paths: &[(&'static str, &str)] = &[
        ("sys_inter", "/usr/share/fonts/truetype/inter/Inter-Regular.ttf"),
        ("sys_inter", "/usr/share/fonts/opentype/inter/Inter-Regular.otf"),
        ("sys_inter", "/usr/share/fonts/inter/Inter-Regular.ttf"),
        ("sys_noto_sans", "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"),
        ("sys_noto_sans", "/usr/share/fonts/noto/NotoSans-Regular.ttf"),
        ("sys_noto_sans", "/usr/share/fonts/opentype/noto/NotoSans-Regular.otf"),
        ("sys_ubuntu_sans", "/usr/share/fonts/truetype/ubuntu/UbuntuSans[wdth,wght].ttf"),
        ("sys_ubuntu", "/usr/share/fonts/truetype/ubuntu/Ubuntu-R.ttf"),
        ("sys_ubuntu", "/usr/share/fonts/truetype/ubuntu/Ubuntu[wdth,wght].ttf"),
        ("sys_liberation_sans", "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
        ("sys_liberation_sans", "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf"),
        ("sys_dejavu_sans", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ];
    for &(id, path) in system_paths {
        out.push(FontCandidate::new(id, path));
    }
    out
}

#[cfg(not(target_os = "windows"))]
fn symbol_fallback_candidates() -> Vec<FontCandidate> {
    vec![
        FontCandidate::new(
            "sys_symbols_liberation",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ),
        FontCandidate::new(
            "sys_symbols_dejavu",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ),
    ]
}

#[cfg(not(target_os = "windows"))]
fn monospace_candidates() -> Vec<FontCandidate> {
    let mut out = Vec::new();
    if let Some(user_dir) = linux_user_font_dir() {
        out.push(FontCandidate::new(
            "sys_jetbrains_mono",
            user_dir.join("JetBrainsMono-Regular.ttf"),
        ));
        out.push(FontCandidate::new(
            "sys_fira_code",
            user_dir.join("FiraCode-Regular.ttf"),
        ));
    }
    let mono_tweak = FontTweak {
        scale: 0.98,
        ..Default::default()
    };
    let system_paths: &[(&'static str, &str)] = &[
        ("sys_jetbrains_mono", "/usr/share/fonts/truetype/jetbrains-mono/JetBrainsMono-Regular.ttf"),
        ("sys_jetbrains_mono", "/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf"),
        ("sys_fira_code", "/usr/share/fonts/truetype/firacode/FiraCode-Regular.ttf"),
        ("sys_fira_code", "/usr/share/fonts/opentype/firacode/FiraCode-Regular.otf"),
        ("sys_noto_mono", "/usr/share/fonts/truetype/noto/NotoSansMono-Regular.ttf"),
        ("sys_ubuntu_mono", "/usr/share/fonts/truetype/ubuntu/UbuntuSansMono[wght].ttf"),
        ("sys_ubuntu_mono", "/usr/share/fonts/truetype/ubuntu/UbuntuMono-R.ttf"),
        ("sys_dejavu_mono", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
        ("sys_liberation_mono", "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
    ];
    for &(id, path) in system_paths {
        out.push(FontCandidate::new(id, path).with_tweak(mono_tweak));
    }
    out
}

#[cfg(not(target_os = "windows"))]
fn cjk_fallback_candidates() -> Vec<FontCandidate> {
    vec![
        // Face index 2 in NotoSansCJK-Regular.ttc is Simplified Chinese (SC); falls back to 0 if needed.
        FontCandidate::new(
            "sys_noto_cjk",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        )
        .with_index(2),
        FontCandidate::new(
            "sys_noto_cjk",
            "/usr/share/fonts/truetype/noto/NotoSansCJK-Regular.ttc",
        )
        .with_index(2),
        FontCandidate::new(
            "sys_droid_cjk",
            "/usr/share/fonts/truetype/droid/DroidSansFallbackFull.ttf",
        ),
        FontCandidate::new("sys_wqy_cjk", "/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc")
            .with_index(0),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, FontId};

    #[test]
    fn sfnt_header_validation_accepts_ttf_otf_ttc_and_rejects_garbage() {
        // TrueType header
        let mut ttf = vec![0u8; 16];
        ttf[0..4].copy_from_slice(&[0x00, 0x01, 0x00, 0x00]);
        assert_eq!(validate_sfnt_header(&ttf, 0), Some(0));

        // OpenType CFF header
        let mut otf = vec![0u8; 16];
        otf[0..4].copy_from_slice(b"OTTO");
        assert_eq!(validate_sfnt_header(&otf, 3), Some(0));

        // Valid TTC collection with 2 faces (`\0\x01\0\0` and `OTTO`)
        let face0_off = 20u32;
        let face1_off = 32u32;
        let mut ttc = vec![0u8; 44];
        ttc[0..4].copy_from_slice(b"ttcf");
        ttc[8..12].copy_from_slice(&2u32.to_be_bytes());
        ttc[12..16].copy_from_slice(&face0_off.to_be_bytes());
        ttc[16..20].copy_from_slice(&face1_off.to_be_bytes());
        ttc[face0_off as usize..face0_off as usize + 4].copy_from_slice(&[0x00, 0x01, 0x00, 0x00]);
        ttc[face1_off as usize..face1_off as usize + 4].copy_from_slice(b"OTTO");
        assert_eq!(validate_sfnt_header(&ttc, 0), Some(0));
        assert_eq!(validate_sfnt_header(&ttc, 1), Some(1));
        // Out-of-range face index safely clamps to face 0
        assert_eq!(validate_sfnt_header(&ttc, 9), Some(0));

        // Truncated offset table or bogus face offset must be rejected
        let mut bad_ttc_table = vec![0u8; 16];
        bad_ttc_table[0..4].copy_from_slice(b"ttcf");
        bad_ttc_table[8..12].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(validate_sfnt_header(&bad_ttc_table, 0), None);

        let mut bad_ttc_face_off = ttc.clone();
        bad_ttc_face_off[16..20].copy_from_slice(&1024u32.to_be_bytes());
        assert_eq!(validate_sfnt_header(&bad_ttc_face_off, 1), None);

        let mut bad_ttc_face_magic = ttc.clone();
        bad_ttc_face_magic[face1_off as usize..face1_off as usize + 4].copy_from_slice(b"NOPE");
        assert_eq!(validate_sfnt_header(&bad_ttc_face_magic, 1), None);

        // Corrupt / truncated inputs rejected
        assert_eq!(validate_sfnt_header(b"NOTAFONT1234", 0), None);
        assert_eq!(validate_sfnt_header(b"short", 0), None);
    }

    #[test]
    fn system_fonts_install_and_layout_latin_arrows_and_cjk_without_panic() {
        let ctx = egui::Context::default();
        let loaded = install_system_fonts(&ctx);

        // On standard Linux dev containers we expect system proportional + mono fonts to load.
        #[cfg(target_os = "linux")]
        {
            assert!(
                loaded.proportional.is_some(),
                "expected a system proportional font on Linux, got {loaded:?}"
            );
            assert!(
                loaded.monospace.is_some(),
                "expected a system monospace font on Linux, got {loaded:?}"
            );
        }
        let _ = loaded;

        // Verify egui font atlas parses all registered faces and measures Latin, arrows, and CJK cleanly.
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let p_galley = ui.painter().layout_no_wrap(
                    "Dev Process Radar · ↑↓ Navigate · :5433 → 5432 · 项目路径".to_string(),
                    FontId::new(13.0, FontFamily::Proportional),
                    Color32::WHITE,
                );
                assert!(p_galley.size().x > 120.0);
                assert!(p_galley.size().y >= 12.0);

                let m_galley = ui.painter().layout_no_wrap(
                    "409.5 MB  12.4%  :3000 → :5432  /home/项目".to_string(),
                    FontId::new(12.0, FontFamily::Monospace),
                    Color32::WHITE,
                );
                assert!(m_galley.size().x > 120.0);
                assert!(m_galley.size().y >= 11.0);
            });
        });
    }

    #[test]
    fn windows_msyh_renders_distinct_chinese_glyphs_not_tofu() {
        let segoe = Path::new("/mnt/c/Windows/Fonts/segoeui.ttf");
        let consola = Path::new("/mnt/c/Windows/Fonts/consola.ttf");
        let msyh = Path::new("/mnt/c/Windows/Fonts/msyh.ttc");
        if !(segoe.is_file() && consola.is_file() && msyh.is_file()) {
            return;
        }

        let mut defs = FontDefinitions::default();
        let segoe_data = load_font_data_from_path(segoe, 0, FontTweak::default())
            .expect("segoeui.ttf should load");
        let consola_data = load_font_data_from_path(consola, 0, FontTweak::default())
            .expect("consola.ttf should load");
        let msyh_data =
            load_font_data_from_path(msyh, 1, FontTweak::default()).expect("msyh.ttc face 1 should load");

        defs.font_data
            .insert("sys_segoe_ui".to_string(), Arc::new(segoe_data));
        defs.font_data
            .insert("sys_consolas".to_string(), Arc::new(consola_data));
        defs.font_data
            .insert("sys_msyh_ui".to_string(), Arc::new(msyh_data));

        insert_at_priority(&mut defs, FontFamily::Proportional, 0, "sys_segoe_ui");
        insert_at_priority(&mut defs, FontFamily::Monospace, 0, "sys_consolas");
        insert_at_priority(&mut defs, FontFamily::Proportional, 1, "sys_msyh_ui");
        insert_at_priority(&mut defs, FontFamily::Monospace, 1, "sys_msyh_ui");

        struct SampleRender {
            rgba: Vec<u8>,
            text_w: f32,
            glyph_metrics: Option<(egui::Vec2, [u16; 2], [u16; 2])>,
        }

        let render_sample = |prop_text: &str, mono_text: &str| -> SampleRender {
            let ctx = egui::Context::default();
            ctx.set_fonts(defs.clone());
            ctx.set_pixels_per_point(1.0);
            let mut renderer = crate::sw_renderer::SoftwareRenderer::new();
            let mut rgba = vec![0u8; 460 * 96 * 4];
            let mut glyph_metrics: Option<(egui::Vec2, [u16; 2], [u16; 2])> = None;
            let mut text_w = 0.0f32;
            for _ in 0..2 {
                let raw_input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(460.0, 96.0),
                    )),
                    ..Default::default()
                };
                let full_output = ctx.run(raw_input, |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        let p_galley = ui.painter().layout_no_wrap(
                            prop_text.to_string(),
                            FontId::new(15.0, FontFamily::Proportional),
                            Color32::WHITE,
                        );
                        text_w = p_galley.size().x;
                        if let Some(row) = p_galley.rows.first() {
                            if let Some(g) = row.glyphs.first() {
                                if !g.uv_rect.is_nothing() {
                                    glyph_metrics =
                                        Some((g.uv_rect.size, g.uv_rect.min, g.uv_rect.max));
                                }
                            }
                        }
                        ui.painter().galley(egui::Pos2::new(14.0, 18.0), p_galley, Color32::WHITE);

                        let m_galley = ui.painter().layout_no_wrap(
                            mono_text.to_string(),
                            FontId::new(13.5, FontFamily::Monospace),
                            Color32::from_rgb(148, 163, 184),
                        );
                        ui.painter().galley(egui::Pos2::new(14.0, 48.0), m_galley, Color32::WHITE);
                    });
                });
                renderer.update_textures(&full_output.textures_delta);
                let primitives = ctx.tessellate(full_output.shapes, 1.0);
                renderer.render(
                    &mut rgba,
                    460,
                    96,
                    1.0,
                    [15, 23, 42, 255],
                    &primitives,
                    crate::sw_renderer::PixelFormat::Rgba,
                );
            }
            SampleRender {
                rgba,
                text_w,
                glyph_metrics,
            }
        };

        let cn = render_sample(
            "微信 · 剪映专业版 · 项目路径 → :3000",
            "C:\\Users\\开发者\\项目\\main.rs  409.5 MB  12.4%",
        );
        if let Some(out_path) = std::env::var_os("RADAR_TEST_CJK_PNG") {
            let png = crate::png_writer::encode_rgba_png(460, 96, &cn.rgba)
                .expect("PNG encode should succeed");
            std::fs::write(out_path, png).expect("verification PNG should write");
        }
        let tofu = render_sample(
            "◻◻ · ◻◻◻◻◻ · ◻◻◻◻ → :3000",
            "C:\\Users\\◻◻◻\\◻◻\\main.rs  409.5 MB  12.4%",
        );
        assert!(
            cn.text_w > 120.0,
            "expected positive Chinese galley width, got {}",
            cn.text_w
        );
        let (uv_size, uv_min, uv_max) = cn.glyph_metrics.expect("expected first glyph UV rect");
        assert!(
            uv_min != uv_max && uv_size.x > 0.0 && uv_size.y > 0.0,
            "expected valid rasterized UV rect for '微', got size={uv_size:?} min={uv_min:?} max={uv_max:?}"
        );
        let diff_pixels = cn
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(tofu.rgba.as_chunks::<4>().0.iter())
            .filter(|(a, b)| a != b)
            .count();
        assert!(
            diff_pixels > 200,
            "expected real Chinese glyphs to differ from tofu boxes (diff_pixels={diff_pixels})"
        );
    }
}
