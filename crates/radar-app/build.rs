use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

fn resolve_agent_path(raw: &str) -> Option<PathBuf> {
    let candidate = PathBuf::from(raw);
    if candidate.is_file() {
        return Some(candidate);
    }

    if candidate.is_relative() {
        if let Some(manifest_dir) = env::var_os("CARGO_MANIFEST_DIR") {
            let manifest_path = Path::new(&manifest_dir);
            for ancestor in manifest_path.ancestors().take(3) {
                let joined = ancestor.join(&candidate);
                if joined.is_file() {
                    return Some(joined);
                }
            }
        }
    }

    None
}

fn default_windows_agent_candidate() -> Option<PathBuf> {
    if let Ok(target_dir) = env::var("CARGO_TARGET_DIR") {
        let trimmed = target_dir.trim();
        if !trimmed.is_empty() {
            return Some(
                PathBuf::from(trimmed)
                    .join("x86_64-unknown-linux-musl")
                    .join("release")
                    .join("radar-wsl-agent"),
            );
        }
    }

    let manifest_dir = env::var_os("CARGO_MANIFEST_DIR")?;
    let manifest_path = PathBuf::from(manifest_dir);
    let workspace_root = manifest_path
        .ancestors()
        .skip(1)
        .find(|d| d.join("Cargo.toml").is_file() && d.join("crates").is_dir())
        .or_else(|| manifest_path.ancestors().nth(2))?;

    Some(
        workspace_root
            .join("target")
            .join("x86_64-unknown-linux-musl")
            .join("release")
            .join("radar-wsl-agent"),
    )
}

fn verify_elf_binary(path: &Path) {
    let mut file = File::open(path).unwrap_or_else(|err| {
        panic!("failed to open embedded WSL agent '{}': {err}", path.display());
    });
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).unwrap_or_else(|err| {
        panic!(
            "failed to read ELF header from embedded WSL agent '{}': {err}",
            path.display()
        );
    });
    assert_eq!(
        &magic,
        b"\x7fELF",
        "embedded WSL agent '{}' is not a valid Linux ELF binary (header: {magic:?})",
        path.display()
    );
}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_embedded_wsl_agent)");
    println!("cargo:rerun-if-env-changed=RADAR_EMBED_WSL_AGENT");
    println!("cargo:rerun-if-env-changed=CARGO_TARGET_DIR");

    let target_is_windows = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let is_release = env::var("PROFILE").as_deref() == Ok("release");

    let src = if let Ok(raw_path) = env::var("RADAR_EMBED_WSL_AGENT") {
        let trimmed = raw_path.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("off")
            || trimmed == "0"
        {
            return;
        }

        if let Some(found) = resolve_agent_path(trimmed) {
            found
        } else if target_is_windows && is_release {
            panic!(
                "RADAR_EMBED_WSL_AGENT path '{trimmed}' does not exist; refusing to build Windows release without embedded WSL agent"
            );
        } else {
            println!(
                "cargo:warning=RADAR_EMBED_WSL_AGENT path '{trimmed}' does not exist; building without embedded WSL agent"
            );
            return;
        }
    } else if target_is_windows {
        let Some(candidate) = default_windows_agent_candidate() else {
            if is_release {
                panic!("Unable to locate workspace target dir for embedded radar-wsl-agent");
            }
            return;
        };
        println!("cargo:rerun-if-changed={}", candidate.display());
        if candidate.is_file() {
            candidate
        } else if is_release {
            panic!(
                "Missing prebuilt Linux musl WSL agent at '{}'. Build `cargo build --release --target x86_64-unknown-linux-musl -p radar-wsl-agent` first (or set RADAR_EMBED_WSL_AGENT=none to disable).",
                candidate.display()
            );
        } else {
            return;
        }
    } else {
        return;
    };

    let canonical_src = fs::canonicalize(&src).unwrap_or(src);
    verify_elf_binary(&canonical_src);
    println!("cargo:rerun-if-changed={}", canonical_src.display());

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set by Cargo"));
    let dst = out_dir.join("embedded_wsl_agent.bin");
    fs::copy(&canonical_src, &dst).unwrap_or_else(|err| {
        panic!(
            "failed to copy RADAR_EMBED_WSL_AGENT '{}' to '{}': {err}",
            canonical_src.display(),
            dst.display()
        )
    });

    println!("cargo:rustc-cfg=has_embedded_wsl_agent");
}
