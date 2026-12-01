//! Local quality gates for Mediadeka.
//!
//! Run `cargo xtask quality` from `app2/`. The legacy and architecture scans
//! are cheap and run before the compiler-heavy gates so a stale branch fails
//! fast. `MEDIADEKA_SKIP_SLOW=1` skips fmt/clippy/test for a scan-only pass.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

/// Strings that must not reappear in the active tree. Historical notes in
/// `v2-docs/PROGRESS.md` and generated `dist/` artifacts are not scanned.
const LEGACY_MARKERS: &[(&str, &str)] = &[
    ("MEDIADEKA_GUI", "legacy shell environment override"),
    ("fluid-glass-default", "legacy default-shell feature"),
    ("Shell::Classic", "legacy shell variant"),
    ("Appearance::classic", "legacy test appearance"),
    ("SidebarLayout::Classic", "legacy sidebar layout"),
    ("SearchRowStyle::Classic", "legacy search row style"),
    ("ScrollChrome::classic", "legacy scrollbar inset"),
    ("restart_application", "removed shell restart command"),
];

/// The domain and infrastructure layers must not depend on GPUI. The two
/// platform browser wrappers and the submission dispatcher own a UI handle by
/// design and are listed explicitly instead of weakening the rule.
const DOMAIN_LAYERS: &[&str] = &[
    "src/music",
    "src/playback",
    "src/providers",
    "src/storage",
    "src/integrations",
    "src/playlist",
    "src/soloist",
    "src/state",
];
const GPUI_ALLOWED: &[&str] = &[
    "src/providers/soundcloud/browser_macos.rs",
    "src/providers/soundcloud/browser_macos/view.rs",
    "src/integrations/submission.rs",
];

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "quality".to_owned());
    let flags: Vec<String> = args.collect();
    let app = app_root();
    let repository = app.parent().unwrap_or(&app).to_path_buf();
    let mut failed = false;

    match command.as_str() {
        "quality" => {
            let all = flags.is_empty() || flags.iter().any(|flag| flag == "--all");
            let wants = |name: &str| all || flags.iter().any(|flag| flag == name);
            if wants("--legacy") {
                failed |= !check_legacy(&app, &repository);
            }
            if wants("--architecture") {
                failed |= !check_architecture(&app);
            }
            if wants("--security") {
                failed |= !check_security(&app, &repository);
            }
            if wants("--gui") {
                failed |= !check_shaders(&app);
            }
            if wants("--integrations") {
                failed |= !run(
                    &app,
                    "cargo",
                    &[
                        "test",
                        "--locked",
                        "--features",
                        "capture",
                        "--lib",
                        "providers::",
                    ],
                );
            }
            if wants("--performance") {
                println!(
                    "xtask: performance is measured by the acceptance harness; \
                     record frame time, RAM and VRAM before and after a change."
                );
            }
            if !env_flag("MEDIADEKA_SKIP_SLOW") && (all || wants("--fmt")) {
                failed |= !run(&app, "cargo", &["fmt", "--all", "--", "--check"]);
            }
            if !env_flag("MEDIADEKA_SKIP_SLOW") && (all || wants("--clippy")) {
                failed |= !run(
                    &app,
                    "cargo",
                    &[
                        "clippy",
                        "--locked",
                        "--features",
                        "capture",
                        "--all-targets",
                        "--",
                        "-D",
                        "warnings",
                    ],
                );
            }
            if !env_flag("MEDIADEKA_SKIP_SLOW") && (all || wants("--test")) {
                failed |= !run(
                    &app,
                    "cargo",
                    &["test", "--locked", "--features", "capture", "--lib"],
                );
            }
        }
        "help" | "--help" | "-h" => usage(),
        other => {
            eprintln!("xtask: unknown command `{other}`");
            usage();
            failed = true;
        }
    }

    if failed {
        ExitCode::FAILURE
    } else {
        println!("xtask: all requested gates passed");
        ExitCode::SUCCESS
    }
}

fn usage() {
    println!(
        "Usage: cargo xtask quality [--all|--legacy|--architecture|--security|--gui|--integrations|--performance|--fmt|--clippy|--test]"
    );
}

fn app_root() -> PathBuf {
    let mut directory = env::current_dir().expect("a working directory");
    if directory.file_name().is_some_and(|name| name == "xtask") {
        directory.pop();
    }
    if directory.file_name().is_some_and(|name| name == "app2") {
        return directory;
    }
    let nested = directory.join("app2");
    if nested.join("Cargo.toml").is_file() {
        return nested;
    }
    directory
}

fn env_flag(name: &str) -> bool {
    env::var_os(name).is_some_and(|value| !value.is_empty() && value != "0")
}

fn run(root: &Path, program: &str, args: &[&str]) -> bool {
    println!("xtask: {program} {}", args.join(" "));
    match Command::new(program).args(args).current_dir(root).status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("xtask: `{program} {}` failed with {status}", args.join(" "));
            false
        }
        Err(error) => {
            eprintln!("xtask: could not run `{program}`: {error}");
            false
        }
    }
}

fn check_legacy(app: &Path, repository: &Path) -> bool {
    let mut roots = vec![
        app.join("src"),
        app.join("examples"),
        app.join("scripts"),
        repository.join("scripts"),
        repository.join(".github"),
        repository.join("v2-docs/SPEC.md"),
        repository.join("v2-docs/README.md"),
        repository.join("README.md"),
    ];
    roots.retain(|root| root.exists());
    let mut failed = false;
    for root in roots {
        visit(&root, &mut |path| {
            if is_historical(path) || !is_text(path) {
                return;
            }
            let Ok(text) = fs::read_to_string(path) else {
                return;
            };
            for (marker, reason) in LEGACY_MARKERS {
                if text.contains(marker) {
                    eprintln!(
                        "xtask: legacy marker `{marker}` ({reason}) in {}",
                        path.display()
                    );
                    failed = true;
                }
            }
        });
    }
    if !failed {
        println!("xtask: no legacy shell markers");
    }
    !failed
}

fn check_architecture(app: &Path) -> bool {
    let mut failed = false;
    for layer in DOMAIN_LAYERS {
        let root = app.join(layer);
        if !root.exists() {
            continue;
        }
        visit(&root, &mut |path| {
            if !path.extension().is_some_and(|ext| ext == "rs") {
                return;
            }
            let relative = path
                .strip_prefix(app)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            if GPUI_ALLOWED.contains(&relative.as_str()) {
                return;
            }
            let Ok(text) = fs::read_to_string(path) else {
                return;
            };
            if text.contains("gpui::") || text.contains("use gpui") {
                eprintln!("xtask: GPUI import in domain layer {relative}");
                failed = true;
            }
        });
    }
    if !failed {
        println!("xtask: domain layers do not depend on GPUI");
    }
    !failed
}

fn check_security(app: &Path, repository: &Path) -> bool {
    let mut failed = false;
    // Credential files belong in the OS keychain, never in git.
    if let Ok(output) = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(repository)
        .output()
    {
        for raw in output.stdout.split(|byte| *byte == 0) {
            let path = String::from_utf8_lossy(raw);
            let lower = path.to_ascii_lowercase();
            if [".env", "credentials.json", ".pem", ".key"]
                .iter()
                .any(|suffix| lower.ends_with(suffix))
            {
                eprintln!("xtask: credential-like file is tracked: {path}");
                failed = true;
            }
        }
    }
    // cargo-audit is optional locally but required once installed.
    match Command::new("cargo")
        .args(["audit", "--version"])
        .current_dir(app)
        .output()
    {
        Ok(output) if output.status.success() => {
            failed |= !run(app, "cargo", &["audit"]);
        }
        _ => println!("xtask: cargo-audit is not installed; dependency audit skipped"),
    }
    if !failed {
        println!("xtask: no credential-like tracked files");
    }
    !failed
}

fn check_shaders(app: &Path) -> bool {
    let mut count = 0usize;
    let mut failed = false;
    for root in [app.join("src/ui/fluid_glass"), app.join("src/ui/effects")] {
        visit(&root, &mut |path| {
            if !path.extension().is_some_and(|ext| ext == "wgsl") {
                return;
            }
            count += 1;
            let Ok(text) = fs::read_to_string(path) else {
                eprintln!("xtask: unreadable shader {}", path.display());
                failed = true;
                return;
            };
            if !text.contains("fn ") {
                eprintln!("xtask: shader without functions {}", path.display());
                failed = true;
            }
        });
    }
    if !failed {
        println!("xtask: {count} WGSL files contain a shader entry point");
    }
    !failed
}

fn visit(root: &Path, visit_file: &mut impl FnMut(&Path)) {
    if root.is_file() {
        visit_file(root);
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("");
            if matches!(name, "target" | "dist" | ".git") {
                continue;
            }
            visit(&path, visit_file);
        } else {
            visit_file(&path);
        }
    }
}

fn is_historical(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "PROGRESS.md")
}

fn is_text(path: &Path) -> bool {
    path.extension().is_some_and(|extension| {
        matches!(
            extension.to_str(),
            Some("rs" | "toml" | "yml" | "yaml" | "md" | "ps1" | "sh" | "json" | "wgsl")
        )
    })
}
