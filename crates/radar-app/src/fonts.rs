//! Zero-dependency OS system font discovery and installation for **Dev Process Radar**.
//!
//! Dynamically loads crisp native desktop fonts at startup (Windows: `Segoe UI Variable` /
//! `Segoe UI` + `Cascadia Mono` / `Consolas` + `Microsoft YaHei UI`; Linux: `Inter` /
//! `Noto Sans` / `Ubuntu Sans` / `Liberation Sans` / `DejaVu Sans` + `JetBrains Mono` /
//! `Fira Code` / `Noto Sans Mono` / `DejaVu Sans Mono` + `Noto Sans CJK` fallback) while
//! preserving `egui`'s built-in fonts as guaranteed zero-panic fallbacks.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily, FontTweak};

/// Hard upper bound on a single font file read (48 MiB) to guard against malformed inputs.
const MAX_FONT_FILE_BYTES: usize = 48 * 1024 * 1024;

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
/// them into `ctx`. Never panics; seamlessly falls back to `egui` built-in fonts when absent.
pub fn install_system_fonts(ctx: &egui::Context) -> LoadedFonts {
    let (defs, loaded) = build_font_definitions();
    ctx.set_fonts(defs);
    loaded
}

/// Build an [`egui::FontDefinitions`] table augmented with the best available OS fonts.
pub fn build_font_definitions() -> (FontDefinitions, LoadedFonts) {
    let mut defs = FontDefinitions::default();
    let mut loaded = LoadedFonts::default();

    // 1. Primary proportional UI font
    let primary_prop_id = load_first_available(&proportional_candidates(), &mut defs);
    if let Some(ref id) = primary_prop_id {
        if let Some(fam) = defs.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, id.clone());
        }
        loaded.proportional = Some(id.clone());
    }

    // 2. Symbol-complete proportional fallback (ensures monochrome arrows `→↑↓` never fall back
    //    to oversized emoji glyphs when a primary UI font such as Ubuntu Sans omits arrow blocks).
    if primary_prop_id.as_deref().is_some_and(needs_symbol_fallback) {
        if let Some(sym_id) = load_first_available(&symbol_fallback_candidates(), &mut defs) {
            if Some(sym_id.as_str()) != primary_prop_id.as_deref() {
                if let Some(fam) = defs.families.get_mut(&FontFamily::Proportional) {
                    let insert_at = usize::from(primary_prop_id.is_some()).min(fam.len());
                    fam.insert(insert_at, sym_id.clone());
                }
                loaded.proportional_symbols = Some(sym_id);
            }
        }
    }

    // 3. Primary monospace font for tabular PIDs, ports, memory, CPU, and command lines
    if let Some(mono_id) = load_first_available(&monospace_candidates(), &mut defs) {
        if let Some(fam) = defs.families.get_mut(&FontFamily::Monospace) {
            fam.insert(0, mono_id.clone());
        }
        loaded.monospace = Some(mono_id);
    }

    // 4. CJK fallback (handles Chinese/Japanese/Korean project directories and process names)
    if let Some(cjk_id) = load_first_available(&cjk_fallback_candidates(), &mut defs) {
        insert_before_emoji(&mut defs, FontFamily::Proportional, &cjk_id);
        insert_before_emoji(&mut defs, FontFamily::Monospace, &cjk_id);
        loaded.cjk_fallback = Some(cjk_id);
    }

    (defs, loaded)
}

fn needs_symbol_fallback(font_id: &str) -> bool {
    matches!(
        font_id,
        "sys_ubuntu_sans" | "sys_ubuntu" | "sys_inter"
    )
}

/// Insert `font_id` into `family` right before `egui`'s emoji fallback fonts so text/CJK glyphs
/// resolve to crisp outline fonts while emoji icons remain intact at the end.
fn insert_before_emoji(defs: &mut FontDefinitions, family: FontFamily, font_id: &str) {
    let Some(list) = defs.families.get_mut(&family) else {
        return;
    };
    if list.iter().any(|existing| existing == font_id) {
        return;
    }
    let emoji_idx = list
        .iter()
        .position(|name| name.to_ascii_lowercase().contains("emoji"));
    match emoji_idx {
        Some(idx) => list.insert(idx, font_id.to_string()),
        None => list.push(font_id.to_string()),
    }
}

fn load_first_available(
    candidates: &[FontCandidate],
    defs: &mut FontDefinitions,
) -> Option<String> {
    for cand in candidates {
        if let Some(font_data) = read_validated_font(&cand.path, cand.ttc_index, cand.tweak) {
            defs.font_data
                .insert(cand.id.to_string(), Arc::new(font_data));
            return Some(cand.id.to_string());
        }
    }
    None
}

/// Read a TrueType/OpenType/TTC font file from disk and validate its sfnt/TTC header before
/// handing it to `egui` so corrupt or incompatible files are silently skipped.
fn read_validated_font(path: &Path, ttc_index: u32, tweak: FontTweak) -> Option<FontData> {
    let meta = std::fs::metadata(path).ok()?;
    let len = meta.len() as usize;
    if !meta.is_file() || !(12..=MAX_FONT_FILE_BYTES).contains(&len) {
        return None;
    }

    let bytes = std::fs::read(path).ok()?;
    let resolved_index = validate_sfnt_header(&bytes, ttc_index)?;

    let mut data = FontData::from_owned(bytes);
    data.index = resolved_index;
    data.tweak = tweak;
    Some(data)
}

/// Validate sfnt / TrueType Collection magic bytes and clamp/validate `ttc_index`.
fn validate_sfnt_header(bytes: &[u8], requested_index: u32) -> Option<u32> {
    if bytes.len() < 12 {
        return None;
    }
    let tag: [u8; 4] = bytes[0..4].try_into().ok()?;
    match &tag {
        // Standard TrueType (`\0\x01\0\0`), OpenType CFF (`OTTO`), Apple TrueType (`true`)
        [0x00, 0x01, 0x00, 0x00] | b"OTTO" | b"true" => Some(0),
        // TrueType / OpenType Font Collection (`ttcf`)
        b"ttcf" => {
            let num_fonts = u32::from_be_bytes(bytes[8..12].try_into().ok()?);
            if num_fonts == 0 {
                return None;
            }
            if requested_index < num_fonts {
                Some(requested_index)
            } else {
                Some(0)
            }
        }
        _ => None,
    }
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
        ("sys_segoe_ui_var", &["SegUIVar.ttf", "SegoeUIVariable.ttf"]),
        ("sys_segoe_ui", &["segoeui.ttf"]),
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
        ("sys_cascadia_mono", &["CascadiaMono.ttf", "CascadiaCode.ttf"]),
        ("sys_jetbrains_mono", &["JetBrainsMono-Regular.ttf"]),
        ("sys_consolas", &["consola.ttf"]),
        ("sys_lucida_console", &["lucon.ttf"]),
    ];
    expand_windows_candidates(&dirs, specs, 0, FontTweak::default())
}

#[cfg(target_os = "windows")]
fn cjk_fallback_candidates() -> Vec<FontCandidate> {
    let dirs = windows_font_dirs();
    let mut out = Vec::new();
    // Microsoft YaHei UI is face index 1 inside `msyh.ttc` (automatically falls back to 0 if single-face)
    out.extend(expand_windows_candidates(
        &dirs,
        &[("sys_msyh_ui", &["msyh.ttc", "msyh.ttf"])],
        1,
        FontTweak::default(),
    ));
    out.extend(expand_windows_candidates(
        &dirs,
        &[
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

        // TTC collection with 4 faces
        let mut ttc = vec![0u8; 16];
        ttc[0..4].copy_from_slice(b"ttcf");
        ttc[8..12].copy_from_slice(&4u32.to_be_bytes());
        assert_eq!(validate_sfnt_header(&ttc, 2), Some(2));
        // Out-of-range face index safely clamps to 0
        assert_eq!(validate_sfnt_header(&ttc, 9), Some(0));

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
}
