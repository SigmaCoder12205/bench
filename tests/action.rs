//! `action/pr-check.sh`, the script behind the GitHub Action, run against a scratch Git repository.
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
};

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "bench test")
        .env("GIT_AUTHOR_EMAIL", "bench@example.invalid")
        .env("GIT_COMMITTER_NAME", "bench test")
        .env("GIT_COMMITTER_EMAIL", "bench@example.invalid")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

fn commit_program(dir: &Path, body: &str, message: &str) -> String {
    let path = dir.join("prog.sh");
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    git(dir, &["add", "prog.sh"]);
    git(dir, &["commit", "--quiet", "-m", message]);
    git(dir, &["rev-parse", "HEAD"])
}

fn check(dir: &Path, out: &Path, base: &str, env: &[(&str, &str)]) -> Output {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("action/pr-check.sh");
    let mut command = Command::new("bash");
    command
        .arg(script)
        .current_dir(dir)
        .env("BENCH", env!("CARGO_BIN_EXE_bench"))
        .env("BENCH_ARGS", "./prog.sh --runs 5 --warmup 0")
        .env("BASE", base)
        .env("OUT_DIR", out)
        .env("GITHUB_OUTPUT", out.join("github-output"))
        .env_remove("GITHUB_STEP_SUMMARY");
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().unwrap()
}

#[test]
fn pr_check_benchmarks_base_and_head_in_one_checkout() {
    let repo = tempfile::tempdir().unwrap();
    let dir = repo.path();
    git(dir, &["init", "--quiet"]);
    let base = commit_program(dir, "#!/bin/sh\nexit 0\n", "fast");
    let head = commit_program(dir, "#!/bin/sh\nsleep 0.03\n", "slow");
    let out = tempfile::tempdir().unwrap();
    let out = out.path();

    let output = check(dir, out, &base, &[("REGRESSION", "wall=50")]);
    assert_eq!(output.status.code(), Some(3), "{output:?}");
    let summary = fs::read_to_string(out.join("summary.md")).unwrap();
    assert!(summary.starts_with("### bench: regression\n"), "{summary}");
    assert!(
        summary.contains(&format!(
            "Commit `{}` against base `{}`.",
            &head[..12],
            &base[..12]
        )),
        "{summary}"
    );
    assert!(summary.contains("**50% exceeded**"), "{summary}");
    // Without GITHUB_STEP_SUMMARY the summary is printed.
    assert!(String::from_utf8_lossy(&output.stdout).contains("### bench: regression"));
    let outputs = fs::read_to_string(out.join("github-output")).unwrap();
    assert!(
        outputs.contains("status=regression\nexit-code=3\n"),
        "{outputs}"
    );
    assert!(out.join("base.json").is_file() && out.join("head.json").is_file());
    // The checkout is back on the current commit.
    assert_eq!(git(dir, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(dir, &["status", "--porcelain"]), "");

    // Advisory thresholds and a custom label; the build command runs for both commits.
    fs::remove_file(out.join("github-output")).unwrap();
    let log = out.join("build.log");
    let build = format!("echo built >> '{}'", log.display());
    let output = check(
        dir,
        out,
        &base,
        &[
            ("WARN_REGRESSION", "wall=50"),
            ("NAME", "startup"),
            ("BUILD", &build),
        ],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let summary = fs::read_to_string(out.join("summary.md")).unwrap();
    assert!(
        summary.starts_with("### startup: no regression\n"),
        "{summary}"
    );
    assert!(summary.contains("warning: 50% exceeded"), "{summary}");
    assert_eq!(fs::read_to_string(&log).unwrap(), "built\nbuilt\n");
    assert!(fs::read_to_string(out.join("github-output"))
        .unwrap()
        .contains("status=ok\nexit-code=0\n"));

    // A base commit that cannot be built is a warning, not a failure of the pull request.
    let output = check(
        dir,
        out,
        &base,
        &[("BUILD", "git diff --quiet HEAD~1 HEAD")],
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let summary = fs::read_to_string(out.join("summary.md")).unwrap();
    assert!(summary.starts_with("### bench: no baseline\n"), "{summary}");
    assert_eq!(git(dir, &["rev-parse", "HEAD"]), head);

    // A current commit that cannot be built fails the check, even with an old head.json around.
    let build = format!("test \"$(git rev-parse HEAD)\" != {head}");
    let output = check(dir, out, &base, &[("BUILD", &build)]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let summary = fs::read_to_string(out.join("summary.md")).unwrap();
    assert!(
        summary.starts_with("### bench: measurement failed\n"),
        "{summary}"
    );
    assert!(!out.join("head.json").exists());

    // Modified tracked files are refused before anything is checked out.
    fs::write(dir.join("prog.sh"), "#!/bin/sh\n").unwrap();
    let output = check(dir, out, &base, &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("tracked files are modified"));
    assert_eq!(
        fs::read_to_string(dir.join("prog.sh")).unwrap(),
        "#!/bin/sh\n"
    );

    // An all-zero base (a push that created the branch) has nothing to compare with.
    git(dir, &["checkout", "--quiet", "prog.sh"]);
    let output = check(dir, out, &"0".repeat(40), &[]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("no base commit"));
}
