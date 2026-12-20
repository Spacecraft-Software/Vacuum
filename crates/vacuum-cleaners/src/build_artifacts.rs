// SPDX-FileCopyrightText: 2026 Mohamed Hammad <Mohamed.Hammad@SpacecraftSoftware.org>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Dev build-artifact cleaner: regenerable output directories.

use vacuum_core::{
    Candidate, Category, Cleaner, Result, Risk, ScanContext, Target, dir_size, find_pruned_dirs,
};

/// Directory base names treated as regenerable build output.
const BUILD_DIR_NAMES: &[&str] = &[
    "target",        // Rust (requires a sibling Cargo.toml; see MARKERS)
    "node_modules",  // Node
    ".next",         // Next.js
    ".nuxt",         // Nuxt
    "dist",          // bundlers
    "build",         // many build systems (requires a sibling build file; see MARKERS)
    "__pycache__",   // CPython
    ".gradle",       // Gradle
    ".dart_tool",    // Dart / Flutter
    ".parcel-cache", // Parcel
    ".turbo",        // Turborepo
    "_build",        // Elixir / dune
];

/// Generic directory names that count as build output only beside a file that
/// shows a build system produced them.
///
/// `target` and `build` are ordinary words: documentation trees, vendored
/// sources and notes use them for directories that hold real content (a
/// vendored skill catalogue keeps upstream pages under `references/.../build/`,
/// for instance). Treating every such directory as regenerable deleted that
/// content, so a match is kept only when its parent holds one of the listed
/// files. Names absent from this table are specific enough to need no marker.
const MARKERS: &[(&str, &[&str])] = &[
    ("target", &["Cargo.toml"]),
    (
        "build",
        &[
            "build.gradle",
            "build.gradle.kts",
            "settings.gradle",
            "settings.gradle.kts",
            "CMakeLists.txt",
            "meson.build",
            "Makefile",
            "makefile",
            "GNUmakefile",
            "configure.ac",
            "configure.in",
            "build.xml",
            "SConstruct",
            "setup.py",
            "pyproject.toml",
            "package.json",
            "pubspec.yaml",
        ],
    ),
];

/// Whether `path` is build output: its name is in [`BUILD_DIR_NAMES`] and, for
/// a generic name, its parent holds one of that name's [`MARKERS`] as a regular
/// file (a directory named `Makefile` is not a build file).
///
/// The scan walks into a directory this rejects, so real output nested in a
/// content `build/` (its own `node_modules/`, say) is still found.
fn is_build_output(path: &std::path::Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if !BUILD_DIR_NAMES.contains(&name) {
        return false;
    }
    let Some((_, markers)) = MARKERS.iter().find(|(generic, _)| *generic == name) else {
        return true;
    };
    path.parent()
        .is_some_and(|parent| markers.iter().any(|marker| parent.join(marker).is_file()))
}

/// Finds regenerable developer build artifacts (`target/`, `node_modules`, …).
#[derive(Debug, Clone, Copy)]
pub struct BuildArtifacts;

impl Cleaner for BuildArtifacts {
    fn id(&self) -> &'static str {
        "build-artifacts"
    }

    fn name(&self) -> &'static str {
        "Dev build artifacts"
    }

    fn category(&self) -> Category {
        Category::BuildArtifacts
    }

    fn scan(&self, ctx: &ScanContext) -> Result<Vec<Candidate>> {
        let mut candidates = Vec::new();

        for root in &ctx.roots {
            // `target` and `build` only beside a build file; see MARKERS.
            for path in find_pruned_dirs(root, is_build_output) {
                let bytes = dir_size(&path);
                if bytes == 0 {
                    continue;
                }

                candidates.push(Candidate {
                    cleaner_id: self.id().to_owned(),
                    category: Category::BuildArtifacts,
                    label: path.display().to_string(),
                    detail: Some("regenerable build output".to_owned()),
                    bytes,
                    regenerable: true,
                    trash_ok: true,
                    risk: Risk::Safe,
                    target: Target::Path { path },
                });
            }
        }

        candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate.bytes));
        Ok(candidates)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use vacuum_core::{Cleaner, ScanContext, Target};

    use super::BuildArtifacts;

    #[test]
    fn detects_rust_target_with_cargo_sibling() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(proj.join("target")).unwrap();
        fs::write(proj.join("Cargo.toml"), b"[package]").unwrap();
        fs::write(proj.join("target/artifact"), vec![0_u8; 4096]).unwrap();

        let ctx = ScanContext::new(vec![tmp.path().to_path_buf()]);
        let found = BuildArtifacts.scan(&ctx).unwrap();
        assert_eq!(found.len(), 1);
        match &found[0].target {
            Target::Path { path } => assert_eq!(path.file_name().unwrap(), "target"),
            other => panic!("expected a path target, got {other:?}"),
        }
    }

    #[test]
    fn ignores_bare_target_without_cargo() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("misc/target")).unwrap();
        fs::write(tmp.path().join("misc/target/data"), vec![0_u8; 4096]).unwrap();

        let ctx = ScanContext::new(vec![tmp.path().to_path_buf()]);
        let found = BuildArtifacts.scan(&ctx).unwrap();
        let labels: Vec<&str> = found.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, Vec::<&str>::new());
    }

    /// A `build/` directory of documents, with no build system beside it, is
    /// content, not output. This is the shape of a vendored skill catalogue
    /// that keeps upstream pages under `references/android/build/`.
    #[test]
    fn ignores_bare_build_without_a_build_file() {
        let tmp = tempfile::tempdir().unwrap();
        let docs = tmp.path().join("skills/agp/references/android/build");
        fs::create_dir_all(docs.join("releases")).unwrap();
        fs::write(docs.join("releases/notes.md"), vec![b'x'; 4096]).unwrap();

        let ctx = ScanContext::new(vec![tmp.path().to_path_buf()]);
        let found = BuildArtifacts.scan(&ctx).unwrap();
        assert!(found.is_empty(), "unexpected candidates: {found:?}");
    }

    #[test]
    fn detects_build_beside_each_kind_of_build_file() {
        for marker in [
            "build.gradle.kts",
            "CMakeLists.txt",
            "meson.build",
            "makefile",
            "configure.in",
            "package.json",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let proj = tmp.path().join("proj");
            fs::create_dir_all(proj.join("build")).unwrap();
            fs::write(proj.join(marker), b"").unwrap();
            fs::write(proj.join("build/out.o"), vec![0_u8; 4096]).unwrap();

            let ctx = ScanContext::new(vec![tmp.path().to_path_buf()]);
            let found = BuildArtifacts.scan(&ctx).unwrap();
            assert_eq!(found.len(), 1, "no candidate beside {marker}");
        }
    }

    /// A directory that merely carries a build file's name is not one.
    #[test]
    fn a_directory_named_like_a_build_file_is_not_a_marker() {
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().join("proj");
        fs::create_dir_all(proj.join("Makefile")).unwrap();
        fs::create_dir_all(proj.join("build")).unwrap();
        fs::write(proj.join("build/page.md"), vec![b'x'; 4096]).unwrap();

        let ctx = ScanContext::new(vec![tmp.path().to_path_buf()]);
        let found = BuildArtifacts.scan(&ctx).unwrap();
        assert!(found.is_empty(), "unexpected candidates: {found:?}");
    }

    /// A rejected `build/` is walked, so output nested inside it is found.
    #[test]
    fn finds_output_nested_in_a_content_build_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let nested = tmp.path().join("repo/build/tools/node_modules");
        fs::create_dir_all(nested.join("pkg")).unwrap();
        fs::write(nested.join("pkg/index.js"), vec![0_u8; 4096]).unwrap();

        let ctx = ScanContext::new(vec![tmp.path().to_path_buf()]);
        let found = BuildArtifacts.scan(&ctx).unwrap();
        let paths: Vec<_> = found
            .iter()
            .filter_map(|c| match &c.target {
                Target::Path { path } => Some(path.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(paths, vec![nested]);
    }

    /// Names that are specific to one tool need no marker.
    #[test]
    fn detects_node_modules_without_a_marker() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("app/node_modules/x")).unwrap();
        fs::write(tmp.path().join("app/node_modules/x/i.js"), vec![0_u8; 4096]).unwrap();

        let ctx = ScanContext::new(vec![tmp.path().to_path_buf()]);
        assert_eq!(BuildArtifacts.scan(&ctx).unwrap().len(), 1);
    }
}
