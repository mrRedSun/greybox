//! `greybox init` and `greybox check`.
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

mod common;

use common::{Sample, git, text, write};

#[test]
fn check_accepts_a_repository_with_nested_repositories() {
    let sample = Sample::new();
    let output = sample.greybox(&["check"]).assert().success();
    let shown = text(&output.get_output().stdout);
    for expected in [
        "3 repositories",
        "nested repository: clones",
        "nested repository: modules/lib",
    ] {
        assert!(shown.contains(expected), "{shown}");
    }
    assert!(shown.contains("logo.png"), "{shown}");
    assert!(shown.contains("photo.png"), "{shown}");
    assert!(!shown.contains(".o\n"), "{shown}");
}

#[test]
fn check_names_file_and_line_of_each_conflict() {
    let sample = Sample::new();
    write(
        &sample.root(),
        "clones/src/note.txt",
        "fine\nMyson was here\n",
    );
    write(&sample.root(), "odd.txt", "DySon\n");
    write(&sample.root(), "myson.txt", "");
    write(&sample.root(), "dyson.txt", "");
    let output = sample.greybox(&["check"]).assert().code(1);
    let shown = text(&output.get_output().stdout);
    for expected in [
        "clones/src/note.txt:2: already contains the alias \"Myson\"",
        "odd.txt:1: the spelling \"DySon\" is not covered",
        "myson.txt: file name: already contains the alias",
        "gets the same name as dyson.txt",
    ] {
        assert!(shown.contains(expected), "missing {expected:?} in {shown}");
    }
}

#[test]
fn check_leaves_ignored_and_hidden_files_out() {
    let sample = Sample::new();
    write(&sample.root(), "target/x.txt", "Myson");
    write(&sample.root(), "modules/lib/out/x.txt", "Myson");
    write(&sample.root(), "secret/x.txt", "Myson");
    sample.configure("[files]\nhide = [\"secret/\"]\n");
    sample.greybox(&["check"]).assert().success();
    write(&sample.root(), "kept.log", "Myson");
    sample.greybox(&["check"]).assert().code(1);
}

#[test]
fn a_clone_deep_in_an_ignored_directory_can_be_included() {
    let sample = Sample::new();
    write(&sample.root(), "target/deep/clone/a.txt", "Dyson");
    git(&sample.root().join("target/deep/clone"), &["init", "-q"]);
    sample.configure("[repos]\ninclude = [\"target/deep/clone\"]\n");
    let output = sample.greybox(&["check"]).assert().success();
    assert!(text(&output.get_output().stdout).contains("target/deep/clone"));
}

#[test]
fn init_sets_up_once_and_keeps_the_configuration() {
    let sample = Sample::new();
    std::fs::remove_dir_all(sample.root().join(".greybox")).unwrap();
    sample.greybox(&["check"]).assert().code(2);
    sample.greybox(&["init"]).assert().success();
    assert!(
        sample
            .read(".greybox/config.toml")
            .contains("Found: \"dyson-app\"")
    );
    assert!(
        sample
            .read(".claude/skills/greybox/SKILL.md")
            .contains("name: greybox")
    );

    sample.configure("");
    sample.greybox(&["init"]).assert().success();
    assert!(sample.read(".greybox/config.toml").contains("Myson"));
    sample.greybox(&["check"]).assert().success();
}
