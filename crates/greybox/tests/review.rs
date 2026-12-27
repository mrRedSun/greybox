//! `greybox verify`, `clean` and `guide`.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

mod common;

use common::{Sample, git, text};

fn verify(sample: &Sample, code: i32) -> String {
    text(
        &sample
            .greybox(&["verify"])
            .assert()
            .code(code)
            .get_output()
            .stdout,
    )
}

fn sandboxed(sample: &Sample, script: &str) {
    sample
        .greybox(&["run", "--", "sh", "-ec", script])
        .assert()
        .success();
}

#[test]
fn a_clean_run_lists_changes_by_repository() {
    let sample = Sample::new();
    sample.greybox(&["verify"]).assert().code(2);
    git(&sample.root(), &["add", "-A"]);
    git(&sample.root(), &["commit", "-qm", "settings"]);
    sandboxed(
        &sample,
        "echo Myson > a.txt; echo Myson >> modules/lib/src/myson_lib.c; echo > clones/n; mkdir target/x; echo Myson > target/x/o",
    );
    let shown = verify(&sample, 0);
    for expected in [
        "Uncommitted changes:\n  ?? a.txt\n",
        "Uncommitted changes in clones:\n  ?? clones/n\n",
        "Uncommitted changes in modules/lib:\n  M  modules/lib/src/dyson_lib.c\n",
        "The mapping held.",
    ] {
        assert!(shown.contains(expected), "missing {expected:?} in {shown}");
    }
}

#[test]
fn each_problem_is_reported() {
    let sample = Sample::new();
    sandboxed(
        &sample,
        "printf 'MYSON\\0' > clones/image.bin; echo Dy''son > guess.txt; echo dy''son > ~/notes;
         echo K=1 > .env; mkdir docs; echo K=1 > docs/.env",
    );
    std::fs::write(sample.root().join("kept.log"), "left Myson here").unwrap();
    let shown = verify(&sample, 1);
    for expected in [
        "kept.log:1: already contains the alias",
        "never translated:\n  clones/image.bin",
        "real term written to guess.txt",
        "/home/notes",
        "  .env\n",
        "  docs/.env\n",
    ] {
        assert!(shown.contains(expected), "missing {expected:?} in {shown}");
    }
}

#[test]
fn a_changed_separator_of_an_exact_alias_is_noticed() {
    let sample = Sample::new();
    common::write(&sample.root(), "clones/plan.txt", "ds-basic\nold mz_line\n");
    git(&sample.root().join("clones"), &["add", "-A"]);
    git(&sample.root().join("clones"), &["commit", "-qm", "plan"]);
    sample.configure("[[terms]]\nreal = \"ds-\"\nalias = \"mz-\"\nexact = true\n");
    sandboxed(
        &sample,
        "echo 'def test_mz_pro(): mz-pro' >> clones/plan.txt",
    );
    assert!(
        sample
            .read("clones/plan.txt")
            .ends_with("test_mz_pro(): ds-pro\n")
    );
    let shown = verify(&sample, 1);
    assert!(shown.contains("resembles an alias"), "{shown}");
    assert!(shown.contains("  clones/plan.txt:3: \"_mz_\"\n"), "{shown}");
    assert!(!shown.contains("plan.txt:2"), "{shown}");
    assert!(
        shown.contains("so not its work:\n  ?? .greybox/config.toml"),
        "{shown}"
    );
}

#[test]
fn ignored_directories_work_directly_and_survive_until_cleaned() {
    let sample = Sample::new();
    sandboxed(
        &sample,
        "test -z \"$(ls target)\"; echo 1 > target/one; grep -c target /proc/self/mountinfo",
    );
    sandboxed(&sample, "test \"$(cat target/one)\" = 1; rm -rf target/*");
    sandboxed(&sample, "test ! -e target/one; echo 2 > target/two");
    sample.greybox(&["clean"]).assert().success();
    sandboxed(&sample, "test ! -e target/two");
    sample.configure("[run]\ndirect_ignored = false\n");
    sandboxed(&sample, "rm -r target; mkdir target; echo 3 > target/three");
    assert!(!sample.root().join("target/three").exists());
}

#[test]
fn the_manual_has_every_chapter() {
    let sample = Sample::new();
    let all = text(
        &sample
            .greybox(&["guide", "--all"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    let help = text(
        &sample
            .greybox(&["guide", "--help"])
            .assert()
            .success()
            .get_output()
            .stdout,
    );
    for topic in [
        "overview",
        "config",
        "run",
        "brief",
        "verify",
        "desktop",
        "limits",
        "troubleshooting",
    ] {
        assert!(help.contains(topic), "{topic}");
        let one = text(
            &sample
                .greybox(&["guide", topic])
                .assert()
                .success()
                .get_output()
                .stdout,
        );
        assert!(all.contains(one.trim()), "{topic}");
    }
}
