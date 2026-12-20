// SPDX-FileCopyrightText: 2026 Mohamed Hammad <Mohamed.Hammad@SpacecraftSoftware.org>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Deletion safety guards.
//!
//! Every path-based deletion passes through [`check_deletable`], which enforces
//! the project's hard invariants: never delete through a symlink, never touch a
//! protected system location, and never act outside the allowed roots.

use std::path::{Path, PathBuf};

use crate::cleaner::{Candidate, Target};
use crate::error::{Result, VacuumError};

/// Path prefixes Vacuum will never delete under, regardless of the root list.
///
/// These are reclaimed (if at all) only through their owning tools — e.g. the
/// Nix store via `nix-collect-garbage`, never via a raw `rm`.
pub const DENY_PREFIXES: &[&str] = &[
    "/boot", "/etc", "/usr", "/bin", "/sbin", "/lib", "/lib64", "/nix", "/proc", "/sys", "/dev",
    "/run", "/var/lib", "/opt", "/srv", "/root",
];

/// The default scan/delete root: the user's home directory.
///
/// Returns an empty list if `$HOME` is unset, which makes every path-based
/// deletion fail closed (outside roots) rather than open.
pub fn default_roots() -> Vec<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .into_iter()
        .collect()
}

/// Verify that `path` may be deleted given the allowed `roots`.
///
/// # Errors
///
/// Returns [`VacuumError::Symlink`] if the entry itself is a symlink,
/// [`VacuumError::ProtectedPath`] if it resolves under a [`DENY_PREFIXES`]
/// entry or is the filesystem root, and [`VacuumError::OutsideRoots`] if it
/// resolves outside every allowed root.
pub fn check_deletable(path: &Path, roots: &[PathBuf]) -> Result<()> {
    // 1. Never delete through a symlink — inspect the link itself, not its target.
    let meta = std::fs::symlink_metadata(path).map_err(|source| VacuumError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    if meta.file_type().is_symlink() {
        return Err(VacuumError::Symlink(path.to_path_buf()));
    }

    // 2. Resolve symlinks in the ancestry so a linked parent cannot smuggle the
    //    target outside the allowed roots or into a protected location.
    let real = std::fs::canonicalize(path).map_err(|source| VacuumError::Io {
        path: path.to_path_buf(),
        source,
    })?;

    // 3. Never the filesystem root.
    if real.parent().is_none() {
        return Err(VacuumError::ProtectedPath(real));
    }

    // 4. Never under a protected system prefix.
    if DENY_PREFIXES.iter().any(|deny| real.starts_with(deny)) {
        return Err(VacuumError::ProtectedPath(real));
    }

    // 5. Must resolve within at least one allowed root.
    let allowed = roots
        .iter()
        .any(|root| std::fs::canonicalize(root).is_ok_and(|canonical| real.starts_with(canonical)));
    if !allowed {
        return Err(VacuumError::OutsideRoots(real));
    }

    Ok(())
}

/// `path` made absolute (against the working directory) and resolved as far
/// as it exists: the deepest existing ancestor is canonicalized and the
/// missing rest appended. Two spellings of one location, one of them not yet
/// created, then compare equal.
fn resolve(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute.as_path();
    let mut rest = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            return rest.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                existing = parent;
            }
            _ => return absolute,
        }
    }
}

/// The `exclude` entry that removing `path` would touch, if any.
///
/// Removing `path` touches an excluded location when `path` lies inside it,
/// and also when `path` *contains* it: deleting a parent directory would take
/// the excluded subtree with it. Both sides are made absolute and resolved as
/// far as they exist (symlinks in the ancestry followed), so an exclusion
/// still holds for a path that has not been created yet, and a relative entry
/// is read against the working directory.
pub fn excluded_by<'a>(path: &Path, exclude: &'a [PathBuf]) -> Option<&'a Path> {
    let real = resolve(path);
    exclude.iter().map(PathBuf::as_path).find(|excluded| {
        let excluded_real = resolve(excluded);
        real.starts_with(&excluded_real) || excluded_real.starts_with(&real)
    })
}

/// Refuse `path` if removing it would touch an `exclude` entry.
///
/// # Errors
///
/// Returns [`VacuumError::Excluded`] naming the colliding entry.
pub fn check_not_excluded(path: &Path, exclude: &[PathBuf]) -> Result<()> {
    match excluded_by(path, exclude) {
        Some(excluded) => Err(VacuumError::Excluded {
            path: path.to_path_buf(),
            excluded: excluded.to_path_buf(),
        }),
        None => Ok(()),
    }
}

/// Whether acting on `candidate` would touch an `exclude` entry.
///
/// Used to drop such candidates right after a scan, so they are never listed
/// or offered. Command candidates name no path and are never excluded.
pub fn candidate_excluded(candidate: &Candidate, exclude: &[PathBuf]) -> bool {
    if exclude.is_empty() {
        return false;
    }
    match &candidate.target {
        Target::Path { path } => excluded_by(path, exclude).is_some(),
        // Only `paths` are removed; `root` names the batch and bounds it, so
        // an exclusion elsewhere under `root` does not hide the batch.
        Target::Batch { paths, .. } => paths
            .iter()
            .any(|path| excluded_by(path, exclude).is_some()),
        Target::Command { .. } => false,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{
        DENY_PREFIXES, candidate_excluded, check_deletable, check_not_excluded, excluded_by,
        resolve,
    };
    use crate::{Candidate, Category, Risk, Target};

    #[test]
    fn exclusion_covers_inside_and_containing_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let keep = tmp.path().join("repo/android-skills");
        fs::create_dir_all(keep.join("x/build")).unwrap();
        let exclude = vec![keep.clone()];

        // Inside the excluded tree.
        assert!(excluded_by(&keep.join("x/build"), &exclude).is_some());
        // A parent whose removal would take the excluded tree with it.
        assert!(excluded_by(&tmp.path().join("repo"), &exclude).is_some());
        // A sibling is unaffected.
        fs::create_dir_all(tmp.path().join("repo/other")).unwrap();
        assert!(excluded_by(&tmp.path().join("repo/other"), &exclude).is_none());
        // A name that merely shares a prefix is unaffected (component match).
        fs::create_dir_all(tmp.path().join("repo/android-skills-old")).unwrap();
        assert!(excluded_by(&tmp.path().join("repo/android-skills-old"), &exclude).is_none());

        let err = check_not_excluded(&keep.join("x/build"), &exclude).unwrap_err();
        assert_eq!(err.code(), "EXCLUDED_PATH");
    }

    /// An entry that does not exist yet, or is written relative, still
    /// covers the directory that would contain it.
    #[test]
    fn missing_and_relative_exclusions_resolve() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("repo/target");
        fs::create_dir_all(&target).unwrap();
        let exclude = vec![target.join("keep")]; // not created
        assert!(excluded_by(&target, &exclude).is_some());

        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert_eq!(
            resolve(std::path::Path::new("no-such-dir/keep")),
            cwd.join("no-such-dir/keep")
        );
    }

    /// A batch is excluded by the paths it removes, not by the root that
    /// names it.
    #[test]
    fn batch_is_judged_by_its_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        fs::create_dir_all(target.join("release")).unwrap();
        fs::create_dir_all(target.join("debug/incremental/a")).unwrap();
        let batch = Candidate {
            cleaner_id: "cargo-prune".to_owned(),
            category: Category::BuildArtifacts,
            label: "dead units".to_owned(),
            detail: None,
            bytes: 1,
            regenerable: true,
            trash_ok: true,
            risk: Risk::Safe,
            target: Target::Batch {
                root: target.clone(),
                paths: vec![target.join("debug/incremental/a")],
            },
        };
        assert!(!candidate_excluded(&batch, &[target.join("release")]));
        assert!(candidate_excluded(&batch, &[target.join("debug")]));
    }

    #[test]
    fn allows_path_within_root() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("build");
        fs::create_dir(&target).unwrap();
        let roots = vec![tmp.path().to_path_buf()];
        assert!(check_deletable(&target, &roots).is_ok());
    }

    #[test]
    fn rejects_outside_roots() {
        let tmp = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let target = other.path().join("x");
        fs::create_dir(&target).unwrap();
        let roots = vec![tmp.path().to_path_buf()];
        let err = check_deletable(&target, &roots).unwrap_err();
        assert_eq!(err.code(), "OUTSIDE_ROOTS");
    }

    #[test]
    fn rejects_symlink() {
        let tmp = tempfile::tempdir().unwrap();
        let real = tmp.path().join("real");
        fs::create_dir(&real).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let roots = vec![tmp.path().to_path_buf()];
        let err = check_deletable(&link, &roots).unwrap_err();
        assert_eq!(err.code(), "SYMLINK_REFUSED");
    }

    #[test]
    fn deny_prefixes_cover_nix_store() {
        assert!(DENY_PREFIXES.contains(&"/nix"));
    }
}
