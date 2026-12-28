//! Static contract tests for T25 / SPEC C26 documentation.
//!
//! These keep the documentation set portable and in sync with the repository:
//! relative Markdown links resolve, the docs index links every guide, the
//! architecture guide lists every Rust source file, the English and Ukrainian
//! READMEs link the same documentation, and AGENTS/CONTRIBUTING point at the
//! maintained guides.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let path = repo_root().join(rel);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()))
}

fn exists_nonempty(rel: &str) {
    let path = repo_root().join(rel);
    let meta = fs::metadata(&path).unwrap_or_else(|err| panic!("missing {}: {err}", path.display()));
    assert!(meta.is_file(), "{} must be a file", path.display());
    assert!(meta.len() > 0, "{} must not be empty", path.display());
}

fn sorted_dir_entries(dir: &Path) -> Vec<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", dir.display()))
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    entries
}

/// Every Markdown file whose relative links are checked.
fn checked_markdown_files() -> Vec<String> {
    let root = repo_root();
    let mut files = Vec::new();
    for path in sorted_dir_entries(&root) {
        if path.extension().and_then(|e| e.to_str()) == Some("md") {
            files.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
    }
    for path in sorted_dir_entries(&root.join("docs")) {
        if path.extension().and_then(|e| e.to_str()) == Some("md") {
            files.push(format!(
                "docs/{}",
                path.file_name().unwrap().to_string_lossy()
            ));
        }
    }
    files
}

fn is_external_link(target: &str) -> bool {
    if target.starts_with("//") {
        return true;
    }
    let Some(colon) = target.find(':') else {
        return false;
    };
    let scheme = &target[..colon];
    !scheme.is_empty()
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// Extract inline Markdown link and image destinations, excluding anchors and
/// external URLs. Fragments are stripped so `file.md#section` checks the file.
fn local_link_targets(markdown: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut rest = markdown;
    while let Some(pos) = rest.find("](") {
        let after = &rest[pos + 2..];
        let end = after
            .find(')')
            .unwrap_or_else(|| panic!("unterminated Markdown link after '](': {after}"));
        let raw = after[..end].trim();
        let dest = if let Some(inner) = raw.strip_prefix('<') {
            inner
                .split_once('>')
                .map(|(dest, _)| dest)
                .unwrap_or(inner)
        } else {
            raw.split_whitespace().next().unwrap_or("")
        };
        let dest = dest.split('#').next().unwrap_or("").trim();
        if !dest.is_empty() && !is_external_link(dest) {
            targets.push(dest.to_string());
        }
        rest = &after[end + 1..];
    }
    targets
}

fn link_targets_for(rel: &str) -> Vec<String> {
    let markdown = read(rel);
    local_link_targets(&markdown)
}

fn normalized_local_target(target: &str) -> String {
    target.replace('\\', "/")
}

fn docs_links_from_readme(rel: &str) -> BTreeSet<String> {
    link_targets_for(rel)
        .into_iter()
        .map(|target| normalized_local_target(&target))
        .filter(|target| target.starts_with("docs/"))
        .collect()
}

fn collect_rust_sources(dir: &Path, root: &Path, files: &mut Vec<String>) {
    for path in sorted_dir_entries(dir) {
        if path.is_dir() {
            collect_rust_sources(&path, root, files);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let rel = path.strip_prefix(root).unwrap();
            files.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

#[test]
fn required_documentation_files_exist_and_are_nonempty() {
    for rel in [
        "README.md",
        "README.uk.md",
        "CONTRIBUTING.md",
        "AGENTS.md",
        "SPEC.md",
        "PLAN.md",
        "PROGRESS.md",
        "docs/README.md",
        "docs/architecture.md",
        "docs/development.md",
        "docs/release.md",
        "docs/maintenance.md",
        "docs/tui-checklist.md",
        "docs/gui-checklist.md",
        "docs/zerotier-walkthrough.md",
    ] {
        exists_nonempty(rel);
    }
}

#[test]
fn local_markdown_links_resolve() {
    let root = repo_root();
    let mut checked = 0usize;
    for rel in checked_markdown_files() {
        let file = root.join(&rel);
        let base = file.parent().unwrap();
        for target in link_targets_for(&rel) {
            let target = normalized_local_target(&target);
            let target_path = if target.starts_with('/') {
                PathBuf::from(&target)
            } else {
                base.join(&target)
            };
            assert!(
                target_path.exists(),
                "{rel}: local link '{target}' does not resolve (looked for {})",
                target_path.display()
            );
            checked += 1;
        }
    }
    assert!(checked > 0, "expected Markdown local links to check");
}

#[test]
fn docs_index_links_required_guides_and_repo_docs() {
    let links: BTreeSet<String> = link_targets_for("docs/README.md")
        .into_iter()
        .map(|target| normalized_local_target(&target))
        .collect();
    for required in [
        "architecture.md",
        "development.md",
        "release.md",
        "maintenance.md",
        "tui-checklist.md",
        "gui-checklist.md",
        "zerotier-walkthrough.md",
        "../README.md",
        "../README.uk.md",
        "../CONTRIBUTING.md",
        "../AGENTS.md",
        "../SPEC.md",
        "../PLAN.md",
        "../PROGRESS.md",
    ] {
        assert!(
            links.contains(required),
            "docs/README.md must link to {required}"
        );
    }
}

#[test]
fn architecture_guide_lists_every_rust_source_file() {
    let root = repo_root();
    let mut sources = Vec::new();
    collect_rust_sources(&root.join("src"), &root, &mut sources);
    assert!(!sources.is_empty(), "expected src/**/*.rs files");
    let architecture = read("docs/architecture.md");
    for source in &sources {
        assert!(
            architecture.contains(source.as_str()),
            "docs/architecture.md must list {source}"
        );
    }
}

#[test]
fn english_and_ukrainian_readmes_link_equivalent_docs() {
    let english = docs_links_from_readme("README.md");
    let ukrainian = docs_links_from_readme("README.uk.md");
    for required in [
        "docs/README.md",
        "docs/architecture.md",
        "docs/development.md",
        "docs/release.md",
        "docs/maintenance.md",
        "docs/tui-checklist.md",
        "docs/gui-checklist.md",
        "docs/zerotier-walkthrough.md",
    ] {
        assert!(
            english.contains(required),
            "README.md must link to {required}"
        );
    }
    assert_eq!(
        english, ukrainian,
        "README.md and README.uk.md must link the same documentation"
    );
}

#[test]
fn contributing_and_agents_reference_maintained_guides() {
    let contributing = read("CONTRIBUTING.md");
    for needle in [
        "docs/README.md",
        "docs/architecture.md",
        "docs/development.md",
        "docs/release.md",
        "docs/maintenance.md",
    ] {
        assert!(
            contributing.contains(needle),
            "CONTRIBUTING.md must reference {needle}"
        );
    }

    let agents = read("AGENTS.md");
    for needle in [
        "docs/README.md",
        "docs/architecture.md",
        "docs/development.md",
        "docs/release.md",
        "docs/maintenance.md",
        ".github/workflows/release.yml",
        "packaging/linux/build-packages.sh",
        "packaging/arch/build-in-container.sh",
    ] {
        assert!(agents.contains(needle), "AGENTS.md must reference {needle}");
    }
}
