//! Safe UTF-16LE / UTF-8 decoding for `wsl.exe --list --running --quiet` output
//! and Windows-to-WSL path translation helpers.

/// Decode stdout bytes produced by `wsl.exe`.
///
/// Windows 10 and some Windows 11 builds emit UTF-16LE (often without a BOM) from `wsl.exe`
/// even when `WSL_UTF8=1` is set in older builds. This decoder safely handles:
/// - UTF-16LE with BOM (`FF FE`)
/// - UTF-16BE with BOM (`FE FF`)
/// - Raw UTF-16LE without BOM (detected via NUL bytes in even-length output)
/// - UTF-8 with or without BOM (`EF BB BF`)
pub fn decode_wsl_output(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }

    let decoded = if bytes.starts_with(&[0xFF, 0xFE]) {
        decode_utf16_le(&bytes[2..])
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        decode_utf16_be(&bytes[2..])
    } else if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        String::from_utf8_lossy(&bytes[3..]).into_owned()
    } else if looks_like_utf16_le(bytes) {
        decode_utf16_le(bytes)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };

    decoded.replace(['\0', '\u{FEFF}'], "")
}

fn looks_like_utf16_le(bytes: &[u8]) -> bool {
    if bytes.len() < 2 || !bytes.len().is_multiple_of(2) {
        return false;
    }
    // UTF-16LE ASCII text (and CRLF line endings) always contains NUL bytes at odd positions.
    let odd_nuls = bytes.iter().skip(1).step_by(2).filter(|&&b| b == 0).count();
    let total_pairs = bytes.len() / 2;
    odd_nuls > 0 && (odd_nuls * 4 >= total_pairs || bytes.contains(&0))
}

fn decode_utf16_le(bytes: &[u8]) -> String {
    let (chunks, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = chunks.iter().map(|&c| u16::from_le_bytes(c)).collect();
    String::from_utf16_lossy(&units)
}

fn decode_utf16_be(bytes: &[u8]) -> String {
    let (chunks, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = chunks.iter().map(|&c| u16::from_be_bytes(c)).collect();
    String::from_utf16_lossy(&units)
}

/// Parse `wsl.exe --list --running --quiet` stdout into clean, deduplicated running distro names.
///
/// Filters out empty lines and internal non-executable data distributions (`docker-desktop-data`).
pub fn parse_running_distros(bytes: &[u8]) -> Vec<String> {
    let text = decode_wsl_output(bytes);
    let mut distros = Vec::new();

    for raw_line in text.lines() {
        let name = raw_line.trim();
        if name.is_empty() {
            continue;
        }
        // Never attempt to exec an agent inside Docker Desktop's data-only VHDX distro.
        if name.eq_ignore_ascii_case("docker-desktop-data") {
            continue;
        }
        if !distros.iter().any(|d| d == name) {
            distros.push(name.to_string());
        }
    }

    distros
}

/// Convert a Windows drive path (e.g. `C:\Users\dev\radar-wsl-agent` or `\\?\D:\bin\agent`)
/// to its WSL2 DrvFs mount path (`/mnt/c/Users/dev/radar-wsl-agent`).
pub fn windows_path_to_wsl_path(path: &str) -> Option<String> {
    let trimmed = path
        .trim()
        .trim_start_matches(r"\\?\")
        .trim_start_matches(r"\??\");
    let bytes = trimmed.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    if bytes[2] != b'\\' && bytes[2] != b'/' {
        return None;
    }

    let drive = (bytes[0] as char).to_ascii_lowercase();
    let rest = trimmed[3..].replace('\\', "/");
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() {
        Some(format!("/mnt/{drive}"))
    } else {
        Some(format!("/mnt/{drive}/{rest}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_utf16_le(s: &str, with_bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        if with_bom {
            out.extend_from_slice(&[0xFF, 0xFE]);
        }
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[test]
    fn decodes_utf16_le_with_and_without_bom_and_filters_docker_data() {
        let raw_no_bom = to_utf16_le(
            "Ubuntu-24.04\r\ndocker-desktop-data\r\nDebian\r\nUbuntu-24.04\r\n\r\n",
            false,
        );
        assert_eq!(
            parse_running_distros(&raw_no_bom),
            vec!["Ubuntu-24.04".to_string(), "Debian".to_string()]
        );

        let raw_with_bom = to_utf16_le("Ubuntu\r\nArch\r\n", true);
        assert_eq!(
            parse_running_distros(&raw_with_bom),
            vec!["Ubuntu".to_string(), "Arch".to_string()]
        );
    }

    #[test]
    fn decodes_utf8_with_and_without_bom() {
        let plain = b"Ubuntu-24.04\nFedora\ndocker-desktop-data\n";
        assert_eq!(
            parse_running_distros(plain),
            vec!["Ubuntu-24.04".to_string(), "Fedora".to_string()]
        );

        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(b"Alpine\r\n");
        assert_eq!(parse_running_distros(&bom), vec!["Alpine".to_string()]);
    }

    #[test]
    fn handles_empty_and_embedded_nuls() {
        assert!(parse_running_distros(b"").is_empty());
        assert!(parse_running_distros(&[0xFF, 0xFE]).is_empty());
        let trailing_nuls = to_utf16_le("Ubuntu\0\r\n", false);
        assert_eq!(
            parse_running_distros(&trailing_nuls),
            vec!["Ubuntu".to_string()]
        );
    }

    #[test]
    fn converts_windows_drive_paths_to_wsl_paths() {
        assert_eq!(
            windows_path_to_wsl_path(r"C:\Users\dev\radar-wsl-agent").as_deref(),
            Some("/mnt/c/Users/dev/radar-wsl-agent")
        );
        assert_eq!(
            windows_path_to_wsl_path(r"\\?\D:\Tools\bin\radar-wsl-agent").as_deref(),
            Some("/mnt/d/Tools/bin/radar-wsl-agent")
        );
        assert_eq!(windows_path_to_wsl_path("/already/linux"), None);
        assert_eq!(windows_path_to_wsl_path(r"\\server\share\agent"), None);
    }
}
