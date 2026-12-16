//! Developer context extraction: transforms raw process name + command line + CWD
//! into clean developer labels, ecosystem badges, shortened paths, and project names.

use crate::model::{DevCategory, DevContext};

/// Split a Windows or POSIX command line into arguments while preserving Windows backslashes.
pub fn split_cmdline(cmdline: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_double = false;
    let mut in_single = false;
    let mut chars = cmdline.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '"' if !in_single => {
                in_double = !in_double;
            }
            '\'' if !in_double => {
                in_single = !in_single;
            }
            '\\' if in_double && matches!(chars.peek(), Some('"')) => {
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                }
            }
            c if c.is_whitespace() && !in_double && !in_single => {
                if !current.is_empty() {
                    args.push(std::mem::take(&mut current));
                }
            }
            other => current.push(other),
        }
    }

    if !current.is_empty() {
        args.push(current);
    }
    args
}

/// Normalize a local Windows executable path into a canonical cache key for icon extraction
/// and UI texture lookup (`c:\program files\nodejs\node.exe`), rejecting UNC/network/WSL paths.
pub fn normalize_icon_cache_key(exe_path: &str) -> Option<String> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed
        .strip_prefix(r"\\?\")
        .or_else(|| trimmed.strip_prefix(r"\??\"))
        .unwrap_or(trimmed);

    if stripped.starts_with(r"\\")
        || stripped.starts_with("//")
        || stripped
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case(r"unc\") || p.eq_ignore_ascii_case("unc/"))
    {
        return None;
    }

    let bytes = stripped.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || (bytes[2] != b'\\' && bytes[2] != b'/')
    {
        return None;
    }

    Some(stripped.replace('/', r"\").to_ascii_lowercase())
}

/// Shorten a Windows, WSL (`/mnt/c/Users/...`), or Linux working directory to a compact form
/// such as `"~/work/admin-web"`.
pub fn shorten_cwd(cwd: &str) -> String {
    let trimmed = cwd
        .trim()
        .trim_start_matches(r"\\?\")
        .trim_start_matches(r"\??\");
    let normalized = trimmed.replace('\\', "/");
    let normalized = normalized.trim_end_matches('/');

    if normalized.is_empty() {
        return "/".to_string();
    }

    // Match Windows home directories: `C:/Users/<user>/...` (only ASCII drive + `/users/` prefix).
    let bytes = normalized.as_bytes();
    if bytes.len() >= 9
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && normalized
            .get(2..9)
            .is_some_and(|s| s.eq_ignore_ascii_case("/users/"))
    {
        let rest = &normalized[9..];
        if let Some(slash) = rest.find('/') {
            return format!("~{}", &rest[slash..]);
        } else {
            return "~".to_string();
        }
    }

    // Match WSL Windows mount home directories: `/mnt/<drive>/Users/<user>/...`.
    if normalized
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("/mnt/"))
    {
        let after_mnt = &normalized[5..];
        if let Some((drive, after_drive)) = after_mnt.split_once('/') {
            if drive.len() == 1
                && drive.as_bytes()[0].is_ascii_alphabetic()
                && after_drive
                    .get(..6)
                    .is_some_and(|s| s.eq_ignore_ascii_case("users/"))
            {
                let rest = &after_drive[6..];
                if let Some(slash) = rest.find('/') {
                    return format!("~{}", &rest[slash..]);
                } else {
                    return "~".to_string();
                }
            }
        }
    }

    // Match Linux `/home/<user>/...`
    if let Some(rest) = normalized.strip_prefix("/home/") {
        if let Some(slash) = rest.find('/') {
            return format!("~{}", &rest[slash..]);
        } else {
            return "~".to_string();
        }
    }

    // Match `/root/...`
    if normalized == "/root" {
        return "~".to_string();
    }
    if let Some(rest) = normalized.strip_prefix("/root/") {
        return format!("~/{rest}");
    }

    // Fallback: keep last 3 segments if path is very deep
    let parts: Vec<&str> = normalized.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() > 4 {
        format!("…/{}", parts[parts.len() - 3..].join("/"))
    } else {
        normalized.to_string()
    }
}

/// Infer a short project name from a working directory path.
pub fn infer_project_name(cwd: &str) -> Option<String> {
    let normalized = cwd
        .trim()
        .trim_start_matches(r"\\?\")
        .trim_start_matches(r"\??\")
        .replace('\\', "/");
    let segments: Vec<&str> = normalized
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    if segments.is_empty() {
        return None;
    }

    const GENERIC_DIRS: &[&str] = &[
        "src",
        "dist",
        "build",
        "out",
        "bin",
        "target",
        "release",
        "debug",
        "node_modules",
        ".venv",
        "venv",
        "scripts",
        "cmd",
        "app",
        "packages",
    ];

    const STOP_DIRS: &[&str] = &[
        "users",
        "home",
        "root",
        "mnt",
        "windows",
        "system32",
        "desktop",
        "downloads",
        "documents",
        "appdata",
        "local",
        "roaming",
        "program files",
        "program files (x86)",
        "programdata",
        "temp",
        "tmp",
        "cache",
        "scratch",
    ];

    // Any path anchored under OS program/temp storage or hidden tool directories
    // (such as `.config` or `AppData`) does not represent a developer project name.
    let last_idx = segments.len().saturating_sub(1);
    for (idx, seg) in segments.iter().enumerate() {
        let lower = seg.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "appdata"
                | "programdata"
                | "program files"
                | "program files (x86)"
                | "windows"
                | "system32"
                | "temp"
                | "tmp"
                | "cache"
                | "scratch"
        ) {
            return None;
        }
        if lower.starts_with('.') && !(idx == last_idx && lower == ".venv") {
            return None;
        }
    }

    for seg in segments.iter().rev() {
        let lower = seg.to_ascii_lowercase();
        if STOP_DIRS.contains(&lower.as_str())
            || lower.ends_with(':')
            || (lower.starts_with('.') && lower != ".venv")
        {
            return None;
        }
        if !GENERIC_DIRS.contains(&lower.as_str()) {
            return Some((*seg).to_string());
        }
    }

    None
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn strip_exe(name: &str) -> &str {
    name.strip_suffix(".exe")
        .or_else(|| name.strip_suffix(".EXE"))
        .or_else(|| name.strip_suffix(".cmd"))
        .or_else(|| name.strip_suffix(".CMD"))
        .unwrap_or(name)
}

fn is_flag(arg: &str) -> bool {
    arg.starts_with('-')
}

fn flag_takes_value(flag: &str) -> bool {
    matches!(
        flag,
        "-p" | "--port"
            | "-H"
            | "--hostname"
            | "-c"
            | "--config"
            | "-b"
            | "--bind"
            | "-w"
            | "--workers"
            | "-D"
            | "-A"
            | "--app"
            | "--loglevel"
            | "--log-level"
            | "-x"
            | "--exec"
            | "--bin"
            | "--crate-name"
            | "-jar"
            | "-m"
    )
}

fn next_non_flag(args: &[String], start: usize) -> Option<&str> {
    let mut i = start;
    while i < args.len() {
        let arg = &args[i];
        if is_flag(arg) {
            if !arg.contains('=') && flag_takes_value(arg) {
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        return Some(arg.as_str());
    }
    None
}

/// Extract clean developer context (category, badge, title, detail, short CWD, project name)
/// from raw process attributes.
pub fn extract_dev_context(
    name: &str,
    exe_path: Option<&str>,
    cmdline: Option<&str>,
    cwd: Option<&str>,
) -> DevContext {
    let short_cwd = cwd.filter(|c| !c.trim().is_empty()).map(shorten_cwd);
    let project_name = cwd.and_then(infer_project_name);

    let raw_base = strip_exe(basename(name));
    let lower_name = raw_base.to_ascii_lowercase();
    let args = cmdline.map(split_cmdline).unwrap_or_default();
    let cmd_args = if args.len() > 1 { &args[1..] } else { &[][..] };

    // 1. Node / JS / TS ecosystem
    if matches!(lower_name.as_str(), "node" | "nodejs") {
        let (title, detail) = describe_node(cmd_args);
        return DevContext {
            category: DevCategory::NodeJs,
            badge: "Node".into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if matches!(lower_name.as_str(), "pnpm" | "npm" | "npx" | "yarn" | "corepack") {
        let badge = match lower_name.as_str() {
            "pnpm" => "pnpm",
            "yarn" => "Yarn",
            "npx" => "npx",
            _ => "npm",
        };
        let sub = extract_js_pkg_mgr_subcommand(cmd_args);
        let title = match &sub {
            Some(s) => format!("{badge} · {s}"),
            None => badge.to_string(),
        };
        return DevContext {
            category: DevCategory::NodeJs,
            badge: badge.into(),
            title,
            detail: sub,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if lower_name == "bun" {
        let sub = extract_simple_subcommand(cmd_args, &["run", "dev", "test", "build", "x", "watch"]);
        let title = match &sub {
            Some(s) => format!("Bun · {s}"),
            None => "Bun".into(),
        };
        return DevContext {
            category: DevCategory::NodeJs,
            badge: "Bun".into(),
            title,
            detail: sub,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if lower_name == "deno" {
        let sub = extract_simple_subcommand(cmd_args, &["run", "task", "serve", "test", "lsp", "bench"]);
        let title = match &sub {
            Some(s) => format!("Deno · {s}"),
            None => "Deno".into(),
        };
        return DevContext {
            category: DevCategory::NodeJs,
            badge: "Deno".into(),
            title,
            detail: sub,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if matches!(lower_name.as_str(), "esbuild" | "swc" | "turbo" | "biome" | "oxlint" | "vite") {
        let label = match lower_name.as_str() {
            "esbuild" => "esbuild",
            "swc" => "SWC",
            "turbo" => "Turbo",
            "biome" => "Biome",
            "vite" => "Vite",
            _ => raw_base,
        };
        let detail = if cmd_args.iter().any(|a| a.starts_with("--service")) {
            Some("service".into())
        } else {
            next_non_flag(cmd_args, 0).map(str::to_string)
        };
        let title = match &detail {
            Some(d) => format!("{label} · {d}"),
            None => label.into(),
        };
        return DevContext {
            category: DevCategory::BuildTool,
            badge: label.into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 2. Python ecosystem
    if is_python_binary(&lower_name) {
        let (title, detail) = describe_python(cmd_args);
        return DevContext {
            category: DevCategory::Python,
            badge: "Python".into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if matches!(
        lower_name.as_str(),
        "uvicorn"
            | "gunicorn"
            | "pytest"
            | "celery"
            | "flask"
            | "fastapi"
            | "jupyter"
            | "jupyter-lab"
            | "jupyter-notebook"
            | "streamlit"
            | "ruff"
            | "uv"
            | "poetry"
    ) {
        let detail = extract_python_tool_detail(&lower_name, cmd_args);
        let title = match &detail {
            Some(d) => format!("Python · {lower_name} {d}"),
            None => format!("Python · {lower_name}"),
        };
        return DevContext {
            category: DevCategory::Python,
            badge: "Python".into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 3. Rust ecosystem
    if lower_name == "cargo" {
        let sub = extract_cargo_subcommand(cmd_args);
        let title = match &sub {
            Some(s) => format!("Rust · cargo {s}"),
            None => "Rust · cargo".into(),
        };
        return DevContext {
            category: DevCategory::Rust,
            badge: "Rust".into(),
            title,
            detail: sub,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if matches!(lower_name.as_str(), "rustc" | "clippy-driver") {
        let crate_name = find_flag_value(cmd_args, "--crate-name");
        let title = match &crate_name {
            Some(c) => format!("Rust · {lower_name} {c}"),
            None => format!("Rust · {lower_name}"),
        };
        return DevContext {
            category: DevCategory::Rust,
            badge: "Rust".into(),
            title,
            detail: crate_name,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if matches!(lower_name.as_str(), "rust-analyzer" | "sccache" | "bacon") {
        return DevContext {
            category: DevCategory::Rust,
            badge: "Rust".into(),
            title: format!("Rust · {lower_name}"),
            detail: project_name.clone(),
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 4. Go ecosystem
    if matches!(lower_name.as_str(), "go" | "gopls" | "air" | "dlv") {
        let detail = if lower_name == "go" {
            extract_simple_subcommand(cmd_args, &["run", "test", "build", "mod", "generate"])
        } else {
            next_non_flag(cmd_args, 0).map(str::to_string)
        };
        let title = match (&lower_name[..], &detail) {
            ("go", Some(d)) => format!("Go · go {d}"),
            ("air", _) => "Go · air hot-reload".into(),
            ("gopls", _) => "Go · gopls".into(),
            ("dlv", _) => "Go · delve debugger".into(),
            _ => format!("Go · {lower_name}"),
        };
        return DevContext {
            category: DevCategory::Go,
            badge: "Go".into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 5. Java / JVM ecosystem
    if matches!(lower_name.as_str(), "java" | "javaw") {
        let (badge, title, detail) = describe_java(cmd_args);
        return DevContext {
            category: DevCategory::Java,
            badge,
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if matches!(lower_name.as_str(), "gradle" | "gradlew" | "mvn" | "mvnw") {
        let badge = if lower_name.starts_with("gradle") {
            "Gradle"
        } else {
            "Maven"
        };
        let task = next_non_flag(cmd_args, 0).map(str::to_string);
        let title = match &task {
            Some(t) => format!("{badge} · {t}"),
            None => badge.into(),
        };
        return DevContext {
            category: DevCategory::Java,
            badge: badge.into(),
            title,
            detail: task,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 6. Ruby / PHP / .NET
    if matches!(lower_name.as_str(), "ruby" | "bundle" | "rails" | "puma" | "sidekiq") {
        let (title, detail) = describe_ruby(&lower_name, cmd_args);
        return DevContext {
            category: DevCategory::Ruby,
            badge: "Ruby".into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if matches!(lower_name.as_str(), "php" | "php-fpm" | "composer") {
        let detail = describe_php(cmd_args);
        let title = match &detail {
            Some(d) => format!("PHP · {d}"),
            None => format!("PHP · {lower_name}"),
        };
        return DevContext {
            category: DevCategory::Php,
            badge: "PHP".into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if lower_name == "dotnet" {
        let sub = extract_simple_subcommand(cmd_args, &["watch", "run", "build", "test", "ef"]);
        let title = match &sub {
            Some(s) => format!(".NET · {s}"),
            None => ".NET".into(),
        };
        return DevContext {
            category: DevCategory::DotNet,
            badge: ".NET".into(),
            title,
            detail: sub,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 7. Databases & caches
    if let Some((badge, label)) = match_database(&lower_name) {
        let detail = describe_db_detail(&lower_name, cmd_args);
        let title = match &detail {
            Some(d) => format!("{badge} · {d}"),
            None => label.into(),
        };
        return DevContext {
            category: DevCategory::Database,
            badge: badge.into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 8. Web servers & dev tunnels
    if let Some((badge, label)) = match_web_server(&lower_name) {
        let detail = next_non_flag(cmd_args, 0).map(|s| {
            let mut out = s.to_string();
            if let Some(arg2) = next_non_flag(cmd_args, 1) {
                out.push(' ');
                out.push_str(arg2);
            }
            out
        });
        let title = match &detail {
            Some(d) if lower_name == "ngrok" || lower_name == "cloudflared" => {
                format!("{badge} · {d}")
            }
            _ => label.into(),
        };
        return DevContext {
            category: DevCategory::WebServer,
            badge: badge.into(),
            title,
            detail,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 9. Containers & WSL
    if matches!(
        lower_name.as_str(),
        "vmmem" | "vmmemwsl" | "wsl" | "wslhost" | "wslservice" | "wslrelay"
    ) {
        let title = if lower_name.starts_with("vmmem") {
            "WSL · WSL2 Virtual Machine".into()
        } else {
            format!("WSL · {raw_base}")
        };
        return DevContext {
            category: DevCategory::Wsl,
            badge: "WSL".into(),
            title,
            detail: None,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    if lower_name.contains("docker")
        || matches!(
            lower_name.as_str(),
            "containerd" | "containerd-shim" | "podman" | "conmon" | "buildkitd"
        )
    {
        let badge = if lower_name.contains("podman") || lower_name == "conmon" {
            "Podman"
        } else {
            "Docker"
        };
        return DevContext {
            category: DevCategory::Container,
            badge: badge.into(),
            title: format!("{badge} · {raw_base}"),
            detail: None,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 10. Editors & IDEs
    if let Some(title) = match_editor(&lower_name) {
        return DevContext {
            category: DevCategory::Editor,
            badge: "IDE".into(),
            title: title.into(),
            detail: project_name.clone(),
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 11. Terminals & shells
    if let Some(title) = match_terminal(&lower_name) {
        return DevContext {
            category: DevCategory::Terminal,
            badge: "Shell".into(),
            title: title.into(),
            detail: None,
            short_cwd,
            project_name,
            is_dev_process: true,
        };
    }

    // 12. Compiled dev binaries inside typical dev paths (`target/debug`, `target/release`, `go/bin`, `~/work/...`)
    if let Some(path) = exe_path {
        let lower_path = path.replace('\\', "/").to_ascii_lowercase();
        if lower_path.contains("/target/debug/") || lower_path.contains("/target/release/") {
            return DevContext {
                category: DevCategory::Rust,
                badge: "Rust".into(),
                title: format!("Rust · {raw_base}"),
                detail: Some("local binary".into()),
                short_cwd,
                project_name,
                is_dev_process: true,
            };
        }
        if lower_path.contains("/tmp/go-build") || lower_path.contains("/go/bin/") {
            return DevContext {
                category: DevCategory::Go,
                badge: "Go".into(),
                title: format!("Go · {raw_base}"),
                detail: Some("local binary".into()),
                short_cwd,
                project_name,
                is_dev_process: true,
            };
        }
    }

    // Default fallback
    let category = if is_likely_system_name(&lower_name) {
        DevCategory::System
    } else {
        DevCategory::Other
    };
    let badge = if category == DevCategory::System {
        "System"
    } else {
        "App"
    };

    DevContext {
        category,
        badge: badge.into(),
        title: raw_base.to_string(),
        detail: None,
        short_cwd,
        project_name,
        is_dev_process: false,
    }
}

fn describe_node(args: &[String]) -> (String, Option<String>) {
    // Look for well-known JS/TS tool entrypoints anywhere in args
    const KNOWN_TOOLS: &[(&str, &str)] = &[
        ("next", "next"),
        ("vite", "vite"),
        ("webpack", "webpack"),
        ("webpack-dev-server", "webpack-dev-server"),
        ("nuxt", "nuxt"),
        ("astro", "astro"),
        ("remix", "remix"),
        ("svelte-kit", "svelte-kit"),
        ("tsx", "tsx"),
        ("ts-node", "ts-node"),
        ("nodemon", "nodemon"),
        ("vitest", "vitest"),
        ("jest", "jest"),
        ("playwright", "playwright"),
        ("storybook", "storybook"),
        ("nest", "nest"),
        ("prisma", "prisma"),
        ("tailwindcss", "tailwindcss"),
        ("eslint", "eslint"),
        ("tsc", "tsc"),
        ("esbuild", "esbuild"),
        ("turbo", "turbo"),
        ("turbo-run", "turbo"),
        ("electron", "electron"),
        ("react-scripts", "react-scripts"),
    ];

    for (i, arg) in args.iter().enumerate() {
        let lower_arg = arg.replace('\\', "/").to_ascii_lowercase();
        let base = strip_js_ext(basename(&lower_arg));

        for &(needle, label) in KNOWN_TOOLS {
            let matches_path = base == needle
                || lower_arg.contains(&format!("/{needle}/bin/"))
                || lower_arg.contains(&format!("/{needle}/dist/bin/"))
                || lower_arg.contains(&format!("/.bin/{needle}"))
                || lower_arg.ends_with(&format!("/{needle}.js"))
                || lower_arg.ends_with(&format!("/{needle}.mjs"))
                || lower_arg.ends_with(&format!("/{needle}.cjs"));

            if matches_path {
                // Capture next positional subcommand (e.g. `dev`, `start`, `build`, `watch`, `serve`),
                // ignoring pure numeric port values or flag arguments.
                if let Some(sub) = next_non_flag(args, i + 1) {
                    let sub_clean = basename(sub);
                    if !sub_clean.is_empty() && !sub_clean.chars().all(|c| c.is_ascii_digit()) {
                        let detail = format!("{label} {sub_clean}");
                        return (format!("Node · {detail}"), Some(detail));
                    }
                }
                return (format!("Node · {label}"), Some(label.into()));
            }
        }
    }

    // Fallback: first non-flag script argument
    for arg in args {
        if !is_flag(arg) {
            let script = basename(arg);
            if !script.is_empty() {
                return (format!("Node · {script}"), Some(script.into()));
            }
        }
    }

    ("Node".into(), None)
}

fn strip_js_ext(s: &str) -> &str {
    s.strip_suffix(".js")
        .or_else(|| s.strip_suffix(".mjs"))
        .or_else(|| s.strip_suffix(".cjs"))
        .or_else(|| s.strip_suffix(".ts"))
        .or_else(|| s.strip_suffix(".cmd"))
        .unwrap_or(s)
}

fn extract_js_pkg_mgr_subcommand(args: &[String]) -> Option<String> {
    let mut non_flags = args.iter().filter(|a| !is_flag(a));
    let first = non_flags.next()?;
    if first == "run" || first == "exec" || first == "dlx" {
        if let Some(second) = non_flags.next() {
            return Some(format!("{first} {second}"));
        }
    }
    Some(first.clone())
}

fn extract_simple_subcommand(args: &[String], verbs: &[&str]) -> Option<String> {
    let mut non_flags = args.iter().filter(|a| !is_flag(a));
    let first = non_flags.next()?;
    if verbs.contains(&first.as_str()) {
        if let Some(second) = non_flags.next() {
            return Some(format!("{first} {}", basename(second)));
        }
    }
    Some(basename(first).to_string())
}

fn is_python_binary(lower_name: &str) -> bool {
    lower_name == "python"
        || lower_name == "pythonw"
        || lower_name == "py"
        || lower_name.starts_with("python3")
        || lower_name.starts_with("python2")
}

fn describe_python(args: &[String]) -> (String, Option<String>) {
    // Check `-m <module> ...`
    for i in 0..args.len() {
        if args[i] == "-m" {
            if let Some(module) = args.get(i + 1) {
                let mod_lower = module.to_ascii_lowercase();
                let short_mod = if mod_lower.contains("ipykernel") {
                    "jupyter kernel"
                } else if mod_lower == "http.server" {
                    "http.server"
                } else {
                    module.as_str()
                };
                if let Some(target) = next_non_flag(args, i + 2) {
                    let target_clean = if target.contains(':') {
                        target
                    } else {
                        basename(target)
                    };
                    let detail = format!("{short_mod} {target_clean}");
                    return (format!("Python · {detail}"), Some(detail));
                }
                return (format!("Python · {short_mod}"), Some(short_mod.into()));
            }
        }
    }

    // Check script path (e.g. `manage.py runserver`, `uvicorn`, `gunicorn`, `pytest`, `train.py`)
    for (i, arg) in args.iter().enumerate() {
        if is_flag(arg) {
            continue;
        }
        let base = basename(arg);
        let lower_base = base.to_ascii_lowercase();
        if lower_base == "manage.py" {
            if let Some(sub) = next_non_flag(args, i + 1) {
                let detail = format!("django {sub}");
                return (format!("Python · {detail}"), Some(detail));
            }
            return ("Python · django".into(), Some("django".into()));
        }
        if matches!(
            lower_base.as_str(),
            "uvicorn" | "gunicorn" | "pytest" | "flask" | "celery" | "jupyter" | "jupyter-lab" | "streamlit"
        ) {
            if let Some(sub) = next_non_flag(args, i + 1) {
                let detail = format!("{lower_base} {sub}");
                return (format!("Python · {detail}"), Some(detail));
            }
            return (format!("Python · {lower_base}"), Some(lower_base));
        }
        if !base.is_empty() {
            return (format!("Python · {base}"), Some(base.into()));
        }
    }

    ("Python".into(), None)
}

fn extract_python_tool_detail(tool: &str, args: &[String]) -> Option<String> {
    if tool == "celery" {
        if let Some(app) = find_flag_value(args, "-A").or_else(|| find_flag_value(args, "--app")) {
            return Some(app);
        }
    }
    next_non_flag(args, 0).map(str::to_string)
}

fn extract_cargo_subcommand(args: &[String]) -> Option<String> {
    // Skip toolchain overrides like `+nightly`
    let mut iter = args
        .iter()
        .filter(|a| !is_flag(a) && !a.starts_with('+'));
    let sub = iter.next()?;
    if sub == "watch" {
        if let Some(x_val) = find_flag_value(args, "-x").or_else(|| find_flag_value(args, "--exec"))
        {
            return Some(format!("watch ({x_val})"));
        }
        return Some("watch".into());
    }
    if let Some(bin) = find_flag_value(args, "--bin").or_else(|| find_flag_value(args, "-p")) {
        return Some(format!("{sub} {bin}"));
    }
    Some(sub.clone())
}

fn find_flag_value(args: &[String], flag: &str) -> Option<String> {
    let prefix = format!("{flag}=");
    for i in 0..args.len() {
        if args[i] == flag {
            return args.get(i + 1).cloned();
        }
        if let Some(val) = args[i].strip_prefix(&prefix) {
            return Some(val.to_string());
        }
    }
    None
}

fn describe_java(args: &[String]) -> (String, String, Option<String>) {
    let joined = args.join(" ");
    if joined.contains("GradleDaemon") || joined.contains("org.gradle.") {
        return (
            "Gradle".into(),
            "Gradle · GradleDaemon".into(),
            Some("GradleDaemon".into()),
        );
    }
    if joined.contains("plexus.classworlds") || joined.contains("org.apache.maven") {
        return ("Maven".into(), "Maven · build".into(), Some("maven".into()));
    }
    if joined.contains("KotlinCompileDaemon") {
        return (
            "Kotlin".into(),
            "Kotlin · CompileDaemon".into(),
            Some("KotlinCompileDaemon".into()),
        );
    }
    if let Some(jar) = find_flag_value(args, "-jar") {
        let jar_name = basename(&jar).to_string();
        return (
            "Java".into(),
            format!("Java · {jar_name}"),
            Some(jar_name),
        );
    }
    // Look for main class (contains '.' and isn't a flag)
    for arg in args {
        if !is_flag(arg) && arg.contains('.') && !arg.ends_with(".jar") {
            let short = arg.rsplit('.').next().unwrap_or(arg).to_string();
            return ("Java".into(), format!("Java · {short}"), Some(short));
        }
    }
    ("Java".into(), "Java".into(), None)
}

fn describe_ruby(name: &str, args: &[String]) -> (String, Option<String>) {
    let joined = args.join(" ").to_ascii_lowercase();
    if joined.contains("rails") && (joined.contains("server") || joined.contains(" s")) {
        return ("Ruby · rails server".into(), Some("rails server".into()));
    }
    if joined.contains("puma") || name == "puma" {
        return ("Ruby · puma".into(), Some("puma".into()));
    }
    if joined.contains("sidekiq") || name == "sidekiq" {
        return ("Ruby · sidekiq".into(), Some("sidekiq".into()));
    }
    if let Some(first) = next_non_flag(args, 0) {
        let base = basename(first);
        return (format!("Ruby · {base}"), Some(base.into()));
    }
    (format!("Ruby · {name}"), None)
}

fn describe_php(args: &[String]) -> Option<String> {
    for (i, arg) in args.iter().enumerate() {
        if is_flag(arg) {
            continue;
        }
        let base = basename(arg);
        if base.eq_ignore_ascii_case("artisan") {
            if let Some(sub) = next_non_flag(args, i + 1) {
                return Some(format!("artisan {sub}"));
            }
            return Some("artisan".into());
        }
        if !base.is_empty() {
            return Some(base.into());
        }
    }
    None
}

fn match_database(lower_name: &str) -> Option<(&'static str, &'static str)> {
    match lower_name {
        "postgres" | "postgresql" | "pg_ctl" => Some(("Postgres", "Postgres · database")),
        "redis-server" | "valkey-server" => Some(("Redis", "Redis · cache")),
        "mysqld" | "mariadbd" => Some(("MySQL", "MySQL · database")),
        "mongod" | "mongos" => Some(("MongoDB", "MongoDB · database")),
        "clickhouse-server" => Some(("ClickHouse", "ClickHouse · analytics")),
        "minio" => Some(("MinIO", "MinIO · object storage")),
        "nats-server" => Some(("NATS", "NATS · messaging")),
        "memcached" => Some(("Memcached", "Memcached · cache")),
        "meilisearch" => Some(("Meilisearch", "Meilisearch · search")),
        "qdrant" => Some(("Qdrant", "Qdrant · vector db")),
        "surreal" => Some(("SurrealDB", "SurrealDB · database")),
        _ => None,
    }
}

fn describe_db_detail(lower_name: &str, args: &[String]) -> Option<String> {
    if lower_name == "postgres" {
        let joined = args.join(" ");
        if joined.contains("background writer") {
            return Some("background writer".into());
        }
        if joined.contains("checkpointer") {
            return Some("checkpointer".into());
        }
        if joined.contains("autovacuum") {
            return Some("autovacuum".into());
        }
        if let Some(dir) = find_flag_value(args, "-D") {
            return Some(format!("server ({})", basename(&dir)));
        }
        return Some("server".into());
    }
    if lower_name == "redis-server" || lower_name == "valkey-server" {
        if let Some(port) = find_flag_value(args, "--port") {
            return Some(format!("port {port}"));
        }
    }
    None
}

fn match_web_server(lower_name: &str) -> Option<(&'static str, &'static str)> {
    match lower_name {
        "nginx" => Some(("Nginx", "Nginx · reverse proxy")),
        "caddy" => Some(("Caddy", "Caddy · web server")),
        "traefik" => Some(("Traefik", "Traefik · edge router")),
        "haproxy" => Some(("HAProxy", "HAProxy · load balancer")),
        "ngrok" => Some(("ngrok", "ngrok · tunnel")),
        "cloudflared" => Some(("Cloudflare", "cloudflared · tunnel")),
        _ => None,
    }
}

fn match_editor(lower_name: &str) -> Option<&'static str> {
    match lower_name {
        "code" | "code-insiders" => Some("VS Code"),
        "cursor" => Some("Cursor"),
        "zed" => Some("Zed"),
        "idea64" | "idea" => Some("IntelliJ IDEA"),
        "rustrover64" | "rustrover" => Some("RustRover"),
        "goland64" | "goland" => Some("GoLand"),
        "pycharm64" | "pycharm" => Some("PyCharm"),
        "webstorm64" | "webstorm" => Some("WebStorm"),
        "devenv" => Some("Visual Studio"),
        "nvim" => Some("Neovim"),
        "vim" => Some("Vim"),
        _ => None,
    }
}

fn match_terminal(lower_name: &str) -> Option<&'static str> {
    match lower_name {
        "windowsterminal" | "wt" => Some("Windows Terminal"),
        "wezterm-gui" | "wezterm" => Some("WezTerm"),
        "alacritty" => Some("Alacritty"),
        "kitty" => Some("Kitty"),
        "pwsh" => Some("PowerShell 7"),
        "tmux" => Some("tmux"),
        _ => None,
    }
}

fn is_likely_system_name(lower_name: &str) -> bool {
    matches!(
        lower_name,
        "system"
            | "system idle process"
            | "registry"
            | "memory compression"
            | "svchost"
            | "dwm"
            | "csrss"
            | "smss"
            | "services"
            | "lsass"
            | "wininit"
            | "winlogon"
            | "runtimebroker"
            | "searchhost"
            | "msmpeng"
            | "explorer"
            | "systemd"
            | "init"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_nextjs_context_and_shortens_windows_cwd() {
        let ctx = extract_dev_context(
            "node.exe",
            Some(r"C:\Program Files\nodejs\node.exe"),
            Some(r#""C:\Program Files\nodejs\node.exe" C:\Users\alice\work\admin-web\node_modules\.bin\next dev -p 3000"#),
            Some(r"C:\Users\alice\work\admin-web"),
        );
        assert_eq!(ctx.category, DevCategory::NodeJs);
        assert_eq!(ctx.badge, "Node");
        assert_eq!(ctx.title, "Node · next dev");
        assert_eq!(ctx.short_cwd.as_deref(), Some("~/work/admin-web"));
        assert_eq!(ctx.project_name.as_deref(), Some("admin-web"));
        assert!(ctx.is_dev_process);
    }

    #[test]
    fn extracts_vite_bun_deno_and_pnpm() {
        let vite = extract_dev_context(
            "node.exe",
            None,
            Some("node ./node_modules/vite/bin/vite.js --port 5173"),
            Some(r"C:\Users\dev\work\landing-site"),
        );
        assert_eq!(vite.title, "Node · vite");

        let pnpm = extract_dev_context("pnpm.exe", None, Some("pnpm run dev"), None);
        assert_eq!(pnpm.badge, "pnpm");
        assert_eq!(pnpm.title, "pnpm · run dev");

        let bun = extract_dev_context("bun.exe", None, Some("bun run --hot src/index.ts"), None);
        assert_eq!(bun.badge, "Bun");
        assert_eq!(bun.title, "Bun · run index.ts");

        let deno = extract_dev_context("deno", None, Some("deno task dev"), None);
        assert_eq!(deno.badge, "Deno");
        assert_eq!(deno.title, "Deno · task dev");
    }

    #[test]
    fn extracts_python_rust_go_java_ruby_php_and_databases() {
        let py = extract_dev_context(
            "python.exe",
            None,
            Some("python.exe -m uvicorn app.main:app --reload --port 8000"),
            Some(r"C:\Users\dev\work\billing-api"),
        );
        assert_eq!(py.badge, "Python");
        assert_eq!(py.title, "Python · uvicorn app.main:app");

        let django = extract_dev_context(
            "python3",
            None,
            Some("python3 manage.py runserver 0.0.0.0:8000"),
            Some("/home/dev/services/portal"),
        );
        assert_eq!(django.title, "Python · django runserver");
        assert_eq!(django.short_cwd.as_deref(), Some("~/services/portal"));

        let cargo = extract_dev_context(
            "cargo.exe",
            None,
            Some(r#"cargo watch -x "run --bin api""#),
            None,
        );
        assert_eq!(cargo.badge, "Rust");
        assert_eq!(cargo.title, "Rust · cargo watch (run --bin api)");

        let rustc = extract_dev_context(
            "rustc.exe",
            None,
            Some("rustc --crate-name radar_core src/lib.rs"),
            None,
        );
        assert_eq!(rustc.title, "Rust · rustc radar_core");

        let go = extract_dev_context("go.exe", None, Some("go run ./cmd/server"), None);
        assert_eq!(go.badge, "Go");
        assert_eq!(go.title, "Go · go run server");

        let gradle = extract_dev_context(
            "java.exe",
            None,
            Some("java -Xmx2g org.gradle.launcher.daemon.bootstrap.GradleDaemon 8.10"),
            None,
        );
        assert_eq!(gradle.badge, "Gradle");
        assert_eq!(gradle.title, "Gradle · GradleDaemon");

        let rails = extract_dev_context(
            "ruby.exe",
            None,
            Some("ruby bin/rails server -p 3001"),
            None,
        );
        assert_eq!(rails.badge, "Ruby");
        assert_eq!(rails.title, "Ruby · rails server");

        let php = extract_dev_context("php", None, Some("php artisan serve --port=8000"), None);
        assert_eq!(php.badge, "PHP");
        assert_eq!(php.title, "PHP · artisan serve");

        let pg = extract_dev_context(
            "postgres.exe",
            None,
            Some(r"postgres.exe -D C:\pgdata"),
            None,
        );
        assert_eq!(pg.category, DevCategory::Database);
        assert_eq!(pg.badge, "Postgres");
        assert_eq!(pg.title, "Postgres · server (pgdata)");

        let redis = extract_dev_context(
            "redis-server",
            None,
            Some("redis-server --port 6379"),
            None,
        );
        assert_eq!(redis.badge, "Redis");
        assert_eq!(redis.title, "Redis · port 6379");
    }

    #[test]
    fn shortens_wsl_and_linux_paths() {
        assert_eq!(shorten_cwd("/mnt/c/Users/bob/work/app/"), "~/work/app");
        assert_eq!(shorten_cwd("/mnt/C/Users/Alice"), "~");
        assert_eq!(shorten_cwd("/mnt/d/Users/张三/work/app"), "~/work/app");
        assert_eq!(shorten_cwd(r"C:\Users\bob\work\app"), "~/work/app");
        assert_eq!(shorten_cwd("/home/bob/services/ws"), "~/services/ws");
        assert_eq!(shorten_cwd("/root/devprocessmgr"), "~/devprocessmgr");
        // Multi-byte UTF-8 after `/mnt/` or before `:` must never panic on byte-index slicing.
        assert_eq!(shorten_cwd("/mnt/中文/users/alice/proj"), "…/users/alice/proj");
        assert_eq!(shorten_cwd("/mnt/é/users/bob/proj"), "…/users/bob/proj");
        assert_eq!(shorten_cwd("/mnt/é/users/bob"), "/mnt/é/users/bob");
        assert_eq!(shorten_cwd("é:/Users/alice/proj"), "é:/Users/alice/proj");
        assert_eq!(
            infer_project_name(r"C:\Users\bob\work\admin-web\src").as_deref(),
            Some("admin-web")
        );
        assert_eq!(infer_project_name(r"C:\Users\dev\Desktop"), None);
        assert_eq!(
            infer_project_name(r"C:\Users\dev\.config\tool"),
            None
        );
        assert_eq!(
            infer_project_name(r"C:\Users\dev\AppData\Local\Temp"),
            None
        );
        assert_eq!(infer_project_name(r"C:\Users\dev\Downloads"), None);
    }

    #[test]
    fn normalizes_local_windows_icon_keys_and_rejects_unc_or_unix() {
        assert_eq!(
            normalize_icon_cache_key(r"  C:\Program Files\nodejs\node.exe ").as_deref(),
            Some(r"c:\program files\nodejs\node.exe")
        );
        assert_eq!(
            normalize_icon_cache_key(r"\\?\C:\Users\dev/App.exe").as_deref(),
            Some(r"c:\users\dev\app.exe")
        );
        assert_eq!(
            normalize_icon_cache_key(r"\??\d:/Tools/Bin/Tool.EXE").as_deref(),
            Some(r"d:\tools\bin\tool.exe")
        );
        assert_eq!(normalize_icon_cache_key(""), None);
        assert_eq!(normalize_icon_cache_key(r"\\server\share\a.exe"), None);
        assert_eq!(normalize_icon_cache_key(r"\\?\UNC\server\share\a.exe"), None);
        assert_eq!(
            normalize_icon_cache_key(r"\\wsl.localhost\Ubuntu\usr\bin\node"),
            None
        );
        assert_eq!(normalize_icon_cache_key("/usr/bin/node"), None);
        assert_eq!(normalize_icon_cache_key(r"é:\foo\bar.exe"), None);
    }
}
