use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
};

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

const DOMAIN_LAYERS: &[&str] = &[
    "src/model",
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

const GPUI_ROOT_DEBT: &[&str] = &["src/integrations.rs", "src/soloist.rs"];

const FORBIDDEN_EDGES: &[(&str, &str)] = &[
    ("src/providers", "crate::music"),
    ("src/providers", "crate::ui"),
    ("src/providers", "crate::visual"),
    ("src/music", "crate::ui"),
    ("src/music", "crate::visual"),
    ("src/model", "crate::providers"),
    ("src/model", "crate::music"),
    ("src/model", "crate::storage"),
    ("src/model", "crate::playback"),
    ("src/model", "crate::state"),
    ("src/model", "crate::integrations"),
    ("src/model", "crate::ui"),
    ("src/model", "crate::visual"),
    ("src/model", "crate::playlist"),
    ("src/model", "crate::appearance"),
    ("src/model", "crate::soloist"),
    ("src/model", "crate::telemetry"),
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
            let all =
                flags.is_empty() || flags.iter().any(|flag| flag == "--all" || flag == "--full");
            let fast = flags.iter().any(|flag| flag == "--fast");
            let integration = flags.iter().any(|flag| flag == "--integration");
            let e2e = flags.iter().any(|flag| flag == "--e2e");
            let wants = |name: &str| all || flags.iter().any(|flag| flag == name);
            let static_gates = all || fast;
            if static_gates || wants("--legacy") {
                failed |= !check_legacy(&app, &repository);
            }
            if static_gates || wants("--architecture") {
                failed |= !check_architecture(&app);
            }
            if wants("--security") {
                failed |= !check_security(&app, &repository);
            }
            if static_gates || wants("--gui") {
                failed |= !check_shaders(&app);
            }
            if static_gates || wants("--docs") {
                failed |= !check_docs(&repository);
            }
            if static_gates || wants("--comments") {
                failed |= !check_comments(&repository);
            }
            if all || integration || wants("--integrations") {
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
            if fast && !env_flag("MEDIADEKA_SKIP_SLOW") {
                failed |= !run(
                    &app,
                    "cargo",
                    &[
                        "check",
                        "--locked",
                        "--features",
                        "capture",
                        "--all-targets",
                    ],
                );
            }
            if !env_flag("MEDIADEKA_SKIP_SLOW") && (all || fast || wants("--fmt")) {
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
            if !env_flag("MEDIADEKA_SKIP_SLOW") && (all || integration || wants("--test")) {
                failed |= !run(
                    &app,
                    "cargo",
                    &["test", "--locked", "--features", "capture", "--lib"],
                );
            }
            if e2e {
                failed |= !run_e2e(&app);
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
        "Usage: cargo xtask quality [--all|--full|--fast|--integration|--e2e|--legacy|--architecture|--security|--gui|--integrations|--docs|--comments|--performance|--fmt|--clippy|--test]"
    );
}

fn run_e2e(app: &Path) -> bool {
    if !cfg!(windows) {
        eprintln!("xtask: native E2E is unavailable on this platform (BLOCKED)");
        return false;
    }
    let script = app.join("scripts/check-window.ps1");
    if !script.is_file() {
        eprintln!("xtask: native E2E script is missing (BLOCKED)");
        return false;
    }
    if !run(app, "cargo", &["build", "--locked"]) {
        return false;
    }
    let shell = if Command::new("pwsh")
        .args(["-NoProfile", "-Command", "exit 0"])
        .output()
        .is_ok_and(|output| output.status.success())
    {
        "pwsh"
    } else {
        "powershell"
    };
    let script = script.to_string_lossy().into_owned();
    run(
        app,
        shell,
        &[
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
            script.as_str(),
        ],
    )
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
    let mut scan = |path: &Path| {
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
        if (text.contains("gpui::") || text.contains("use gpui"))
            && !GPUI_ROOT_DEBT.contains(&relative.as_str())
        {
            eprintln!("xtask: GPUI import in domain layer {relative}");
            failed = true;
        }
        for (layer, forbidden) in FORBIDDEN_EDGES {
            if relative.starts_with(layer) && text.contains(forbidden) {
                eprintln!("xtask: forbidden dependency {forbidden} in {relative}");
                failed = true;
            }
        }
        if relative.starts_with("src/model")
            && text.match_indices("crate::").any(|(index, _)| {
                let rest = &text[index + 7..];
                !rest.starts_with("model") && !rest.starts_with('{')
            })
        {
            eprintln!("xtask: the model layer must not depend on crate modules: {relative}");
            failed = true;
        }
    };
    for layer in DOMAIN_LAYERS {
        let root = app.join(layer);
        if root.exists() {
            visit(&root, &mut scan);
        }
        let root_file = app.join(format!("{layer}.rs"));
        if root_file.is_file() {
            scan(&root_file);
        }
    }
    drop(scan);
    if !failed {
        println!("xtask: domain layers keep the declared dependency direction");
    }
    !failed
}

fn check_security(app: &Path, repository: &Path) -> bool {
    let mut failed = false;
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

#[derive(Default)]
struct Spec {
    path: PathBuf,
    id: String,
    sources: Vec<String>,
    depends_on: Vec<String>,
    used_by: Vec<String>,
    related: Vec<String>,
}

fn check_docs(repository: &Path) -> bool {
    let root = repository.join("v2-docs");
    let mut specs = Vec::new();
    let mut paths = Vec::new();
    visit(&root, &mut |path| {
        if path.extension().is_some_and(|ext| ext == "md") {
            paths.push(path.to_path_buf());
        }
    });
    paths.sort();
    let mut failed = false;
    for path in paths {
        let Ok(text) = fs::read_to_string(&path) else {
            eprintln!("xtask: unreadable document {}", path.display());
            failed = true;
            continue;
        };
        let relative = path.strip_prefix(repository).unwrap_or(&path).to_path_buf();
        let root_document = path.parent() == Some(root.as_path());
        let exempt = root_document
            && matches!(
                path.file_name().and_then(|name| name.to_str()),
                Some(
                    "INDEX.md"
                        | "GRAPH.md"
                        | "SPEC.md"
                        | "README.md"
                        | "PROGRESS.md"
                        | "SONORA-CONTROLS-PLAN.md"
                )
            );
        if !exempt {
            match frontmatter(&text) {
                Some(entries) => {
                    let field = |key: &str| {
                        entries
                            .iter()
                            .find(|(name, _)| name == key)
                            .map(|(_, value)| value.clone())
                            .unwrap_or_default()
                    };
                    let id = field("id").into_iter().next().unwrap_or_default();
                    if id.is_empty() {
                        eprintln!("xtask: document without id: {}", relative.display());
                        failed = true;
                    }
                    if field("status").is_empty() || field("type").is_empty() {
                        eprintln!(
                            "xtask: document without status/type: {}",
                            relative.display()
                        );
                        failed = true;
                    }
                    specs.push(Spec {
                        path: relative.clone(),
                        id,
                        sources: field("sources"),
                        depends_on: field("depends_on"),
                        used_by: field("used_by"),
                        related: field("related"),
                    });
                }
                None => {
                    eprintln!(
                        "xtask: document without frontmatter: {}",
                        relative.display()
                    );
                    failed = true;
                }
            }
        }
        if !exempt
            || path.file_name().and_then(|name| name.to_str()) == Some("INDEX.md")
            || path.file_name().and_then(|name| name.to_str()) == Some("GRAPH.md")
        {
            failed |= !check_links(repository, &path, &text);
        }
    }

    let mut ids = HashMap::new();
    for spec in &specs {
        if spec.id.is_empty() {
            continue;
        }
        if ids.insert(spec.id.clone(), spec.path.clone()).is_some() {
            eprintln!(
                "xtask: duplicate document id `{}` in {}",
                spec.id,
                spec.path.display()
            );
            failed = true;
        }
    }
    for spec in &specs {
        for source in &spec.sources {
            let source = source.strip_prefix("path:").unwrap_or(source).trim();
            if !repository.join(source).exists() {
                eprintln!(
                    "xtask: {} references missing source `{source}`",
                    spec.path.display()
                );
                failed = true;
            }
        }
        for dependency in spec.depends_on.iter().chain(&spec.related) {
            if !ids.contains_key(dependency) {
                eprintln!(
                    "xtask: {} depends on unknown `{dependency}`",
                    spec.path.display()
                );
                failed = true;
            }
        }
        for user in &spec.used_by {
            let Some(consumer) = specs.iter().find(|candidate| &candidate.id == user) else {
                eprintln!("xtask: {} is used by unknown `{user}`", spec.path.display());
                failed = true;
                continue;
            };
            if !consumer.depends_on.contains(&spec.id) {
                eprintln!("xtask: `used_by {user}` is not reflected in its depends_on");
                failed = true;
            }
        }
    }
    if !failed {
        println!("xtask: {} documents form a consistent graph", specs.len());
    }
    !failed
}

fn frontmatter(text: &str) -> Option<Vec<(String, Vec<String>)>> {
    let mut lines = text.lines();
    if lines.next()?.trim_end() != "---" {
        return None;
    }
    let mut entries: Vec<(String, Vec<String>)> = Vec::new();
    for line in lines {
        if line.trim_end() == "---" {
            return Some(entries);
        }
        if let Some(item) = line.trim_start().strip_prefix("- ")
            && line.starts_with("  ")
        {
            let value = item.trim().trim_matches('"');
            if let Some((_, values)) = entries.last_mut() {
                values.push(value.to_owned());
            }
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            let key = key.trim().to_owned();
            let value = value.trim().trim_matches('"');
            if value.is_empty() || value == "[]" {
                entries.push((key, Vec::new()));
            } else {
                entries.push((key, vec![value.to_owned()]));
            }
        }
    }
    None
}

fn check_links(repository: &Path, path: &Path, text: &str) -> bool {
    let mut ok = true;
    let mut rest = text;
    while let Some(index) = rest.find("](") {
        let after = &rest[index + 2..];
        let Some(end) = after.find(')') else {
            break;
        };
        let target = after[..end].trim();
        rest = &after[end + 1..];
        if target.is_empty()
            || target.starts_with('#')
            || target.starts_with("http://")
            || target.starts_with("https://")
            || target.starts_with("mailto:")
        {
            continue;
        }
        let target = target.split('#').next().unwrap_or(target).trim_matches('"');
        let resolved = path.parent().unwrap_or(repository).join(target);
        if !resolved.exists() {
            eprintln!(
                "xtask: {} links to missing `{target}`",
                path.strip_prefix(repository).unwrap_or(path).display()
            );
            ok = false;
        }
    }
    ok
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommentSyntax {
    Rust,
    Slash,
    Sql,
    Hash,
}

struct Comment {
    start: usize,
    end: usize,
    text: String,
}

fn check_comments(repository: &Path) -> bool {
    let mut failed = false;
    for (path, lines) in changed_lines(repository) {
        let Some(syntax) = comment_syntax(Path::new(&path)) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(repository.join(&path)) else {
            continue;
        };
        for comment in scan_comments(&text, syntax) {
            if allowed_comment(&comment) {
                continue;
            }
            if let Some(line) = (comment.start..=comment.end).find(|line| lines.contains(line)) {
                eprintln!("xtask: comment in changed source {path}:{line}");
                failed = true;
            }
        }
    }
    if !failed {
        println!("xtask: changed sources contain no new comments");
    }
    !failed
}

fn comment_syntax(path: &Path) -> Option<CommentSyntax> {
    match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "rs" => Some(CommentSyntax::Rust),
        "wgsl" | "hlsl" => Some(CommentSyntax::Slash),
        "sql" => Some(CommentSyntax::Sql),
        "ps1" | "sh" | "bash" | "bat" | "cmd" => Some(CommentSyntax::Hash),
        _ => None,
    }
}

fn allowed_comment(comment: &Comment) -> bool {
    if comment.start > 20 {
        return false;
    }
    let text = comment.text.to_ascii_lowercase();
    text.contains("copyright")
        || text.contains("spdx-license-identifier")
        || text.contains("licensed under")
}

fn changed_lines(repository: &Path) -> BTreeMap<String, BTreeSet<usize>> {
    let mut changed = BTreeMap::new();
    if let Ok(output) = Command::new("git")
        .args(["diff", "--unified=0", "--no-color", "HEAD"])
        .current_dir(repository)
        .output()
    {
        let text = String::from_utf8_lossy(&output.stdout);
        let mut current: Option<String> = None;
        let mut line = 0usize;
        for raw in text.lines() {
            if let Some(path) = raw.strip_prefix("+++ b/") {
                current = Some(path.to_owned());
            } else if raw.starts_with("+++ ") {
                current = None;
            } else if raw.starts_with("@@") {
                line = raw
                    .split('+')
                    .nth(1)
                    .and_then(|part| part.split(',').next())
                    .and_then(|part| part.trim().trim_end_matches("@@").trim().parse().ok())
                    .unwrap_or(0);
            } else if let Some(path) = &current {
                if raw.starts_with('+') {
                    changed
                        .entry(path.clone())
                        .or_insert_with(BTreeSet::new)
                        .insert(line);
                    line += 1;
                } else if raw.starts_with(' ') {
                    line += 1;
                }
            }
        }
    }
    if let Ok(output) = Command::new("git")
        .args(["ls-files", "--others", "--exclude-standard", "-z"])
        .current_dir(repository)
        .output()
    {
        for raw in output.stdout.split(|byte| *byte == 0) {
            let path = String::from_utf8_lossy(raw).into_owned();
            if path.is_empty() {
                continue;
            }
            let full = repository.join(&path);
            let Ok(text) = fs::read_to_string(&full) else {
                continue;
            };
            let lines = changed.entry(path).or_insert_with(BTreeSet::new);
            for line in 1..=text.lines().count() {
                lines.insert(line);
            }
        }
    }
    changed
}

fn scan_comments(text: &str, syntax: CommentSyntax) -> Vec<Comment> {
    let bytes = text.as_bytes();
    let mut comments = Vec::new();
    let mut index = 0;
    let mut line = 1;
    while index < bytes.len() {
        match syntax {
            CommentSyntax::Rust => {
                if let Some(after) = rust_raw_end(bytes, index, &mut line) {
                    index = after;
                    continue;
                }
                if bytes[index] == b'"' {
                    index = skip_quoted(bytes, index, b'"', &mut line);
                    continue;
                }
                if bytes[index] == b'b' && bytes.get(index + 1) == Some(&b'"') {
                    index = skip_quoted(bytes, index + 1, b'"', &mut line);
                    continue;
                }
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
                    let start = index;
                    let mut end = index + 2;
                    while end < bytes.len() && bytes[end] != b'\n' {
                        end += 1;
                    }
                    comments.push(Comment {
                        start: line,
                        end: line,
                        text: text[start..end].to_owned(),
                    });
                    index = end;
                    continue;
                }
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    let start_line = line;
                    let mut depth = 1usize;
                    let mut end = index + 2;
                    while end < bytes.len() && depth > 0 {
                        if bytes[end] == b'\n' {
                            line += 1;
                        } else if bytes[end] == b'/' && bytes.get(end + 1) == Some(&b'*') {
                            depth += 1;
                            end += 1;
                        } else if bytes[end] == b'*' && bytes.get(end + 1) == Some(&b'/') {
                            depth -= 1;
                            end += 1;
                        }
                        end += 1;
                    }
                    comments.push(Comment {
                        start: start_line,
                        end: line,
                        text: text[index..end.min(bytes.len())].to_owned(),
                    });
                    index = end;
                    continue;
                }
            }
            CommentSyntax::Slash => {
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
                    let start = index;
                    let mut end = index + 2;
                    while end < bytes.len() && bytes[end] != b'\n' {
                        end += 1;
                    }
                    comments.push(Comment {
                        start: line,
                        end: line,
                        text: text[start..end].to_owned(),
                    });
                    index = end;
                    continue;
                }
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    let start_line = line;
                    let mut end = index + 2;
                    while end < bytes.len() {
                        if bytes[end] == b'\n' {
                            line += 1;
                        }
                        if bytes[end] == b'*' && bytes.get(end + 1) == Some(&b'/') {
                            end += 1;
                            break;
                        }
                        end += 1;
                    }
                    comments.push(Comment {
                        start: start_line,
                        end: line,
                        text: text[index..end.min(bytes.len())].to_owned(),
                    });
                    index = end + 1;
                    continue;
                }
            }
            CommentSyntax::Sql => {
                if bytes[index] == b'-' && bytes.get(index + 1) == Some(&b'-') {
                    let start = index;
                    let mut end = index + 2;
                    while end < bytes.len() && bytes[end] != b'\n' {
                        end += 1;
                    }
                    comments.push(Comment {
                        start: line,
                        end: line,
                        text: text[start..end].to_owned(),
                    });
                    index = end;
                    continue;
                }
                if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
                    let start_line = line;
                    let mut end = index + 2;
                    while end < bytes.len() {
                        if bytes[end] == b'\n' {
                            line += 1;
                        }
                        if bytes[end] == b'*' && bytes.get(end + 1) == Some(&b'/') {
                            end += 1;
                            break;
                        }
                        end += 1;
                    }
                    comments.push(Comment {
                        start: start_line,
                        end: line,
                        text: text[index..end.min(bytes.len())].to_owned(),
                    });
                    index = end + 1;
                    continue;
                }
                if bytes[index] == b'\'' || bytes[index] == b'"' {
                    index = skip_quoted(bytes, index, bytes[index], &mut line);
                    continue;
                }
            }
            CommentSyntax::Hash => {
                if bytes[index] == b'#' {
                    if line == 1 && bytes.get(index + 1) == Some(&b'!') {
                        index += 2;
                        continue;
                    }
                    let start = index;
                    let mut end = index + 1;
                    while end < bytes.len() && bytes[end] != b'\n' {
                        end += 1;
                    }
                    comments.push(Comment {
                        start: line,
                        end: line,
                        text: text[start..end].to_owned(),
                    });
                    index = end;
                    continue;
                }
                if bytes[index] == b'<' && bytes.get(index + 1) == Some(&b'#') {
                    let start_line = line;
                    let mut end = index + 2;
                    while end < bytes.len() {
                        if bytes[end] == b'\n' {
                            line += 1;
                        }
                        if bytes[end] == b'#' && bytes.get(end + 1) == Some(&b'>') {
                            end += 1;
                            break;
                        }
                        end += 1;
                    }
                    comments.push(Comment {
                        start: start_line,
                        end: line,
                        text: text[index..end.min(bytes.len())].to_owned(),
                    });
                    index = end + 1;
                    continue;
                }
                if bytes[index] == b'\'' || bytes[index] == b'"' {
                    index = skip_quoted(bytes, index, bytes[index], &mut line);
                    continue;
                }
            }
        }
        if bytes[index] == b'\n' {
            line += 1;
        }
        index += 1;
    }
    comments
}

fn skip_quoted(bytes: &[u8], mut index: usize, quote: u8, line: &mut usize) -> usize {
    index += 1;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            *line += 1;
        }
        if bytes[index] == b'\\' {
            index += 2;
            continue;
        }
        if bytes[index] == quote {
            return index + 1;
        }
        index += 1;
    }
    index
}

fn rust_raw_end(bytes: &[u8], index: usize, line: &mut usize) -> Option<usize> {
    let mut cursor = index;
    if matches!(bytes.get(cursor), Some(b'b' | b'c')) {
        cursor += 1;
    }
    if bytes.get(cursor) != Some(&b'r') {
        return None;
    }
    cursor += 1;
    let hashes = cursor;
    while bytes.get(cursor) == Some(&b'#') {
        cursor += 1;
    }
    let count = cursor - hashes;
    if bytes.get(cursor) != Some(&b'"') {
        return None;
    }
    cursor += 1;
    while cursor < bytes.len() {
        if bytes[cursor] == b'\n' {
            *line += 1;
        }
        if bytes[cursor] == b'"'
            && bytes
                .get(cursor + 1..cursor + 1 + count)
                .is_some_and(|tail| tail.iter().all(|byte| *byte == b'#'))
        {
            return Some(cursor + 1 + count);
        }
        cursor += 1;
    }
    Some(cursor)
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
