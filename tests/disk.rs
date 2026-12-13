//! The commit's tree on disk: exported once, byte for byte, from the commit and not the checkout.

use std::path::Path;
use std::process::Command;

use maint_scorecard::disk::Disk;
use maint_scorecard::tree::Tree;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap_or_else(|e| unreachable!("git: {e}"));
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn the_export_holds_the_commits_exact_bytes_once() {
    let repo = tempfile::tempdir().unwrap_or_else(|e| unreachable!("tempdir: {e}"));
    let invalid = b"ok \xff\xfe bytes\n";
    std::fs::create_dir_all(repo.path().join("src")).unwrap_or_else(|e| unreachable!("{e}"));
    std::fs::write(repo.path().join("src/a.bin"), invalid).unwrap_or_else(|e| unreachable!("{e}"));
    git(repo.path(), &["init", "-q", "-b", "main"]);
    git(repo.path(), &["add", "-A"]);
    git(repo.path(), &["commit", "-q", "-m", "one"]);
    std::fs::write(repo.path().join("src/a.bin"), "changed after the commit\n")
        .unwrap_or_else(|e| unreachable!("{e}"));

    let tree = Tree::read(repo.path(), "HEAD", 1 << 20).map_err(|e| e.to_string());
    let tree = tree.unwrap_or_else(|e| unreachable!("{e}"));
    let disk = Disk::new(repo.path(), &tree);
    let first = disk.tree_dir().map_err(|e| e.to_string());
    let first = first.map(|dir| dir.map(Path::to_path_buf));
    let second = disk.tree_dir().map_err(|e| e.to_string());
    let second = second.map(|dir| dir.map(Path::to_path_buf));
    assert_eq!(first, second, "the second call reuses the first export");
    let dir = first
        .ok()
        .flatten()
        .unwrap_or_else(|| unreachable!("no export"));
    assert_eq!(
        std::fs::read(dir.join("src/a.bin")).ok(),
        Some(invalid.to_vec())
    );
}

#[test]
fn a_tree_with_no_repository_has_no_directory() {
    assert_eq!(Disk::none().tree_dir().map_err(|e| e.to_string()), Ok(None));
    assert!(Disk::none().repo().is_none());
}
