use std::env;
use std::fs;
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

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_embedded_wsl_agent)");
    println!("cargo:rerun-if-env-changed=RADAR_EMBED_WSL_AGENT");

    let Ok(raw_path) = env::var("RADAR_EMBED_WSL_AGENT") else {
        return;
    };
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return;
    }

    let Some(src) = resolve_agent_path(trimmed) else {
        println!(
            "cargo:warning=RADAR_EMBED_WSL_AGENT path '{trimmed}' does not exist; building without embedded WSL agent"
        );
        return;
    };

    let canonical_src = fs::canonicalize(&src).unwrap_or(src);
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
