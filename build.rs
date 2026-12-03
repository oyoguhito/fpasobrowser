use std::{env, process::Command};

fn main() {
    // `.git` is a directory in the primary checkout but a text gitdir file in
    // a linked worktree. Ask Git for the actual metadata paths so Cargo can
    // rebuild version information in either layout without treating
    // `.git/HEAD` as a missing path.
    for metadata in ["HEAD", "index"] {
        if let Some(path) = Command::new("git")
            .args(["rev-parse", "--git-path", metadata])
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|path| !path.is_empty())
        {
            println!("cargo:rerun-if-changed={path}");
        }
    }
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");

    let commit = Command::new("git")
        .args(["rev-parse", "--short=12", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| String::from("unknown"));

    let dirty = Command::new("git")
        .args(["status", "--short"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| !output.stdout.is_empty())
        .unwrap_or(false);

    let build_date = env::var("SOURCE_DATE_EPOCH").unwrap_or_else(|_| String::from("local"));

    println!("cargo:rustc-env=FPASOBROWSER_GIT_COMMIT={commit}");
    println!(
        "cargo:rustc-env=FPASOBROWSER_GIT_DIRTY={}",
        if dirty { "dirty" } else { "clean" }
    );
    println!("cargo:rustc-env=FPASOBROWSER_BUILD_DATE={build_date}");
}
