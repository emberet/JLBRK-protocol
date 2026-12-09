//! Record the git commit this server is built from, shown on the site's Open
//! source page so anyone can match the running code to the public repository.
//! Outside a git checkout (or without git) nothing is recorded.

use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        // A new commit, a checkout or staging changes HEAD or the index; an
        // edit to the server's sources reruns this through the crates folder.
        println!("cargo:rerun-if-changed={dir}/HEAD");
        println!("cargo:rerun-if-changed={dir}/index");
        println!("cargo:rerun-if-changed=../../crates");
    }
    if let Some(sha) = git(&["rev-parse", "HEAD"]).filter(|s| s.len() == 40) {
        println!("cargo:rustc-env=JLBRK_GIT_SHA={sha}");
        let dirty =
            // The live machine's switched config/cluster.toml is never
            // committed (AGENTS.md), so it does not mark the build dirty.
            git(&[
                "status",
                "--porcelain",
                "--untracked-files=no",
                "--",
                ":/",
                ":(top,exclude)config/cluster.toml",
            ])
            .is_some_and(|s| !s.is_empty());
        println!("cargo:rustc-env=JLBRK_GIT_DIRTY={dirty}");
    }
}
