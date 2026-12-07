use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use syn::{Attribute, Expr, Lit, Meta, Token, UseTree, punctuated::Punctuated, visit::Visit};

const DOMAIN: &[&str] = &[
    "appearance",
    "integrations",
    "localization",
    "media_session",
    "model",
    "music",
    "playback",
    "playlist",
    "profile",
    "providers",
    "runtime",
    "soloist",
    "state",
    "storage",
    "telemetry",
    "video",
    "visual",
];

const PROVIDER_DEPENDENCIES: &[&str] = &["localization", "model", "profile", "telemetry"];
type Edges = BTreeMap<String, BTreeSet<String>>;

#[derive(Default)]
struct Graph {
    edges: Edges,
    gpui: BTreeMap<String, BTreeSet<PathBuf>>,
    root_imports: BTreeSet<String>,
}

pub(super) fn check(app: &Path) -> bool {
    let Some(graph) = load(app) else {
        return false;
    };
    let errors = graph.violations();
    for error in &errors {
        eprintln!("xtask: {error}");
    }
    if errors.is_empty() {
        println!("xtask: domain layers keep the declared dependency direction");
    }
    errors.is_empty()
}

pub(super) fn print(app: &Path) -> ExitCode {
    let Some(graph) = load(app) else {
        return ExitCode::FAILURE;
    };
    for (layer, dependencies) in &graph.edges {
        let mut dependencies = dependencies.iter().map(String::as_str).collect::<Vec<_>>();
        if graph.gpui.contains_key(layer) {
            dependencies.push("gpui (external)");
        }
        if dependencies.is_empty() {
            println!("{layer}:");
        } else {
            println!("{layer}: {}", dependencies.join(", "));
        }
    }
    ExitCode::SUCCESS
}

fn load(app: &Path) -> Option<Graph> {
    let source = app.join("src");
    let mut graph = Graph::default();
    let result = read_module(app, &source.join("lib.rs"), &source, &[], &mut graph);
    if let Err(error) = result {
        eprintln!("xtask: {error}");
        return None;
    }
    let layers = graph.edges.keys().cloned().collect::<BTreeSet<_>>();
    for dependencies in graph.edges.values_mut() {
        dependencies.retain(|dependency| layers.contains(dependency));
    }
    Some(graph)
}

fn read_module(
    app: &Path,
    path: &Path,
    directory: &Path,
    module: &[String],
    graph: &mut Graph,
) -> Result<(), String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let file = syn::parse_file(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    if test_only(&file.attrs) {
        return Ok(());
    }
    let mut scan = Scan {
        module: module.to_vec(),
        imports: BTreeSet::new(),
        imports_root: false,
        imports_gpui: false,
        children: Vec::new(),
    };
    scan.visit_file(&file);
    if let Some(layer) = module.first() {
        scan.imports.remove(layer);
        graph
            .edges
            .entry(layer.clone())
            .or_default()
            .extend(scan.imports);
        if scan.imports_root {
            graph.root_imports.insert(layer.clone());
        }
        if scan.imports_gpui {
            graph
                .gpui
                .entry(layer.clone())
                .or_default()
                .insert(path.strip_prefix(app).unwrap_or(path).to_owned());
        }
    }
    for (names, override_path) in scan.children {
        let nested = &names[module.len()..];
        let (name, parents) = nested.split_last().expect("a child has a module name");
        let directory = parents
            .iter()
            .fold(directory.to_owned(), |path, parent| path.join(parent));
        let child_dir = directory.join(name);
        let child = if let Some(override_path) = override_path {
            if parents.is_empty() {
                path.with_file_name(override_path)
            } else {
                directory.join(override_path)
            }
        } else {
            let flat = child_dir.with_extension("rs");
            if flat.is_file() {
                flat
            } else {
                child_dir.join("mod.rs")
            }
        };
        read_module(app, &child, &child_dir, &names, graph)?;
    }
    Ok(())
}

impl Graph {
    fn violations(&self) -> Vec<String> {
        let mut errors = Vec::new();
        for layer in DOMAIN {
            if let Some(files) = self.gpui.get(*layer) {
                for file in files {
                    let file = file.to_string_lossy().replace('\\', "/");
                    errors.push(format!("GPUI import in domain layer {file}"));
                }
            }
        }
        for from in ["model", "profile"] {
            if let Some(dependencies) = self.edges.get(from) {
                for to in dependencies {
                    errors.push(format!("forbidden dependency {from} -> {to}"));
                }
            }
        }
        if let Some(dependencies) = self.edges.get("localization") {
            for to in dependencies.iter().filter(|to| to.as_str() != "model") {
                errors.push(format!("forbidden dependency localization -> {to}"));
            }
        }
        for layer in &self.root_imports {
            if DOMAIN.contains(&layer.as_str())
                || dependency_path(&self.edges, "providers", layer).is_some()
            {
                errors.push(format!("unresolved whole-crate import in {layer}"));
            }
        }
        if let Some(dependencies) = self.edges.get("providers") {
            for to in dependencies {
                if !PROVIDER_DEPENDENCIES.contains(&to.as_str()) {
                    errors.push(format!("forbidden dependency providers -> {to}"));
                }
            }
        }
        for to in ["music", "ui", "visual"] {
            if let Some(path) = dependency_path(&self.edges, "providers", to) {
                errors.push(format!("forbidden dependency {}", path.join(" -> ")));
            }
        }
        if let Some(dependencies) = self.edges.get("music") {
            for to in ["ui", "visual"] {
                if dependencies.contains(to) {
                    errors.push(format!("forbidden dependency music -> {to}"));
                }
            }
        }
        errors
    }
}

fn dependency_path<'a>(edges: &'a Edges, from: &'a str, to: &str) -> Option<Vec<&'a str>> {
    let mut seen = BTreeSet::from([from]);
    let mut queue = VecDeque::from([vec![from]]);
    while let Some(path) = queue.pop_front() {
        let node = path[path.len() - 1];
        if node == to {
            return Some(path);
        }
        for dependency in edges.get(node).into_iter().flatten() {
            if seen.insert(dependency) {
                let mut next = path.clone();
                next.push(dependency);
                queue.push_back(next);
            }
        }
    }
    None
}

struct Scan {
    module: Vec<String>,
    imports: BTreeSet<String>,
    imports_root: bool,
    imports_gpui: bool,
    children: Vec<(Vec<String>, Option<PathBuf>)>,
}

impl Scan {
    fn path(&mut self, segments: &[String]) {
        let Some(first) = segments.first().map(String::as_str) else {
            return;
        };
        let root_target = match first {
            "crate" => Some(1),
            "super" => {
                let levels = segments
                    .iter()
                    .take_while(|part| part.as_str() == "super")
                    .count();
                (levels == self.module.len()).then_some(levels)
            }
            "gpui" | "gpui_platform" => {
                self.imports_gpui = true;
                None
            }
            _ => None,
        };
        if let Some(index) = root_target {
            match segments.get(index).map(String::as_str) {
                None | Some("*" | "self") => self.imports_root = true,
                Some(target) => {
                    self.imports.insert(target.to_owned());
                }
            }
        }
    }

    fn import(&mut self, tree: &UseTree, prefix: &mut Vec<String>) {
        match tree {
            UseTree::Group(group) => {
                for tree in &group.items {
                    self.import(tree, prefix);
                }
            }
            UseTree::Path(path) => {
                prefix.push(path.ident.to_string());
                self.import(&path.tree, prefix);
                prefix.pop();
            }
            leaf => {
                prefix.push(match leaf {
                    UseTree::Name(name) => name.ident.to_string(),
                    UseTree::Rename(rename) => rename.ident.to_string(),
                    UseTree::Glob(_) => "*".to_owned(),
                    _ => unreachable!(),
                });
                self.path(prefix);
                prefix.pop();
            }
        }
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if test_only(&item.attrs) {
            return;
        }
        self.module.push(item.ident.to_string());
        if let Some((_, items)) = &item.content {
            for item in items {
                self.visit_item(item);
            }
        } else {
            let path = item.attrs.iter().find_map(|attr| match &attr.meta {
                Meta::NameValue(meta) if meta.path.is_ident("path") => match &meta.value {
                    Expr::Lit(expr) => match &expr.lit {
                        Lit::Str(value) => Some(PathBuf::from(value.value())),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            });
            self.children.push((self.module.clone(), path));
        }
        self.module.pop();
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !test_only(&item.attrs) {
            syn::visit::visit_item_fn(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if !test_only(&item.attrs) {
            syn::visit::visit_item_impl(self, item);
        }
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if !test_only(&item.attrs) {
            self.import(&item.tree, &mut Vec::new());
        }
    }

    fn visit_path(&mut self, path: &'ast syn::Path) {
        let segments = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect::<Vec<_>>();
        self.path(&segments);
        syn::visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, item: &'ast syn::Macro) {
        if item
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "tr" || segment.ident == "trf")
        {
            self.imports.insert("localization".into());
        }
        syn::visit::visit_macro(self, item);
    }

    fn visit_visibility(&mut self, _: &'ast syn::Visibility) {}
}

fn test_only(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attr| {
        attr.path().is_ident("test")
            || (attr.path().is_ident("cfg") && attr.parse_args::<Meta>().is_ok_and(requires_test))
    })
}

fn requires_test(meta: Meta) -> bool {
    match meta {
        Meta::Path(path) => path.is_ident("test"),
        Meta::List(list) if list.path.is_ident("all") || list.path.is_ident("any") => {
            let all = list.path.is_ident("all");
            let Ok(entries) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
            else {
                return false;
            };
            if all {
                entries.into_iter().any(requires_test)
            } else {
                entries.into_iter().all(requires_test)
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_grouped_root_and_relative_dependencies_but_ignores_test_code() {
        let source = syn::parse_file(
            r#"
                pub use crate::{music::ObjectRef as Reference, model::{self, ProviderId}};
                mod nested {
                    use super::super::storage::Store;
                    use super::transport::Agent;
                }
                #[cfg(any(all(test, windows), all(test, unix)))]
                use crate::ui::MainView;
                #[cfg(not(test))]
                fn read() -> crate::telemetry::Snapshot { unimplemented!() }
                const TEXT: &str = "crate::playback::Queue";
            "#,
        )
        .unwrap();
        let mut scan = Scan {
            module: vec!["providers".to_owned()],
            imports: BTreeSet::new(),
            imports_root: false,
            imports_gpui: false,
            children: Vec::new(),
        };
        scan.visit_file(&source);
        assert_eq!(
            scan.imports.iter().map(String::as_str).collect::<Vec<_>>(),
            ["model", "music", "storage", "telemetry"]
        );
    }

    #[test]
    fn rejects_transitive_cycle_via_storage_even_when_providers_do_not_import_music() {
        let mut graph = Graph::default();
        graph
            .edges
            .insert("providers".into(), BTreeSet::from(["storage".into()]));
        graph
            .edges
            .insert("storage".into(), BTreeSet::from(["music".into()]));
        graph
            .edges
            .insert("music".into(), BTreeSet::from(["providers".into()]));
        let errors = graph.violations();
        assert!(
            errors
                .iter()
                .any(|error| error == "forbidden dependency providers -> storage -> music"),
            "{errors:?}"
        );
        assert!(
            errors
                .iter()
                .any(|error| error == "forbidden dependency providers -> storage"),
            "{errors:?}"
        );
        graph.edges.get_mut("providers").unwrap().remove("storage");
        assert!(graph.violations().is_empty());
    }

    #[test]
    fn provider_allowlist_rejects_dependencies_that_do_not_reach_music() {
        let mut graph = Graph::default();
        graph.edges.insert(
            "providers".into(),
            PROVIDER_DEPENDENCIES
                .iter()
                .map(|dependency| (*dependency).to_owned())
                .collect(),
        );
        assert!(graph.violations().is_empty());
        graph
            .edges
            .get_mut("providers")
            .unwrap()
            .insert("storage".into());
        assert_eq!(
            graph.violations(),
            ["forbidden dependency providers -> storage"]
        );
    }

    #[test]
    fn repository_layers_match_the_declared_boundaries() {
        let app = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("xtask lives inside the application");
        let graph = load(app).expect("read the application module graph");
        assert!(graph.violations().is_empty(), "{:?}", graph.violations());
        assert_eq!(
            graph
                .edges
                .get("providers")
                .map(|dependencies| dependencies.iter().map(String::as_str).collect::<Vec<_>>()),
            Some(vec!["localization", "model", "profile", "telemetry"])
        );
    }
}
