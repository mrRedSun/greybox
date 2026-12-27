//! `greybox init` and `greybox check`.
#![allow(clippy::unwrap_used, clippy::panic, reason = "a failed step fails the test")]

mod common;

use common::{Sample, git, text, write};

#[test]
fn check_accepts_a_repository_with_nested_repositories() {
    let sample = Sample::new();
    let output = sample.greybox(&["check"]).assert().success();
    let shown = text(&output.get_output().stdout);
    for expected in ["3 repositories (with clones, modules/lib)", "✓ Ready", "→ Next: greybox run"]
    {
        assert!(shown.contains(expected), "{shown}");
    }
    assert!(shown.contains("logo.png"), "{shown}");
    assert!(shown.contains("photo.png"), "{shown}");
    assert!(!shown.contains(".o\n"), "{shown}");
    assert!(!shown.contains('\u{1b}'), "{shown}");
}

#[test]
fn check_names_file_and_line_of_each_conflict() {
    let sample = Sample::new();
    write(&sample.root(), "clones/src/note.txt", "fine\nMuxon was here\n");
    write(&sample.root(), "odd.txt", "QuXon\n");
    write(&sample.root(), "muxon.txt", "");
    write(&sample.root(), "quxon.txt", "");
    let output = sample.greybox(&["check"]).assert().code(1);
    let shown = text(&output.get_output().stdout);
    for expected in [
        "✗ Alias \"Muxon\" is already used here, 2 times\n    clones/src/note.txt:2\n    muxon.txt (file name)\n",
        "Choose another alias for \"Quxon\". Not used here: ",
        "✗ Spelling \"QuXon\" is not covered, once\n    odd.txt:1\n",
        "      [[terms]]\n      real = \"QuXon\"\n      alias = \"Q",
        "same name as muxon.txt\n    quxon.txt (file name)\n",
        "3 problems to settle",
    ] {
        assert!(shown.contains(expected), "missing {expected:?} in {shown}");
    }
}

#[test]
fn check_leaves_ignored_and_hidden_files_out() {
    let sample = Sample::new();
    write(&sample.root(), "target/x.txt", "Muxon");
    write(&sample.root(), "modules/lib/out/x.txt", "Muxon");
    write(&sample.root(), "secret/x.txt", "Muxon");
    sample.configure("[files]\nhide = [\"secret/\"]\n");
    sample.greybox(&["check"]).assert().success();
    write(&sample.root(), "kept.log", "Muxon");
    sample.greybox(&["check"]).assert().code(1);
}

#[test]
fn a_clone_deep_in_an_ignored_directory_can_be_included() {
    let sample = Sample::new();
    write(&sample.root(), "target/deep/clone/a.txt", "Quxon");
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
    assert!(sample.read(".greybox/config.toml").contains("Found: \"quxon-app\""));
    assert!(sample.read(".claude/skills/greybox/SKILL.md").contains("name: greybox"));

    sample.configure("");
    sample.greybox(&["init"]).assert().success();
    assert!(sample.read(".greybox/config.toml").contains("Muxon"));
    sample.greybox(&["check"]).assert().success();
}

#[test]
fn check_reports_everything_wrong_with_the_configuration_at_once() {
    let sample = Sample::new();
    let config = |text: &str| write(&sample.root(), ".greybox/config.toml", text);
    let check =
        |code| text(&sample.greybox(&["check"]).assert().code(code).get_output().stdout.clone());
    config(
        "[[terms]]\nreal = Quxon\nalias = \"Muxon\"\n[[terms]]\nreal = \"One\"\nalias = \"Same\"\n\
         [[terms]]\nreal = \"Two\"\nalias = \"Same\"\n[files]\nhidden = []\nhide = [\"a{b\"]\n\
         seed = [\"/etc\"]\n[repos]\ninclude = [\"src\"]\n",
    );
    let shown = check(2);
    for expected in [
        "  2 │ real = Quxon",
        "share the alias \"Same\"",
        "✗ Unknown field `hidden`",
        " 11 │ hidden = []",
        "\"a{b\"",
        "files.seed: \"/etc\"",
        "\"src\" is not a repository",
    ] {
        assert!(shown.contains(expected), "missing {expected:?} in {shown}");
    }
    let refused = sample.greybox(&["run", "--", "true"]).assert().code(2);
    assert!(text(&refused.get_output().stderr).contains("share the alias"));

    // With only terms wrong, the aliases of the others are looked up already.
    config(
        "[[terms]]\nreal = \"Quxon\"\nalias = \"Made\"\n[[terms]]\nreal = \"One\"\nalias = \"Same\"\n\
         [[terms]]\nreal = \"Two\"\nalias = \"Same\"\n",
    );
    let shown = check(2);
    assert!(shown.contains("share the alias \"Same\""), "{shown}");
    assert!(
        shown.contains("Alias \"Made\" is already used here, once\n    README.md:3\n"),
        "{shown}"
    );
}

#[test]
fn what_check_proposes_settles_the_problem() {
    let sample = Sample::new();
    let check =
        |code| text(&sample.greybox(&["check"]).assert().code(code).get_output().stdout.clone());
    let config = |text: &str| write(&sample.root(), ".greybox/config.toml", text);

    // With only the real name, aliases are proposed.
    config("[[terms]]\nreal = \"Quxon\"\n");
    let shown = check(2);
    let proposal = shown.split("Not used here: ").nth(1).unwrap_or_else(|| panic!("{shown}"));
    let alias = proposal.split([',', '\n']).next().unwrap().to_owned();
    let term = format!("[[terms]]\nreal = \"Quxon\"\nalias = \"{alias}\"\n");
    config(&term);
    check(0);

    // The entry for an odd spelling can be pasted.
    write(&sample.root(), "odd.txt", "QuXon and qUXON\n");
    let shown = check(1);
    let entries: Vec<&str> = shown.lines().filter_map(|line| line.strip_prefix("      ")).collect();
    assert_eq!(entries.len(), 8, "{shown}");
    config(&format!("{term}{}\n", entries.join("\n")));
    check(0);

    // An alias in use is not proposed.
    write(&sample.root(), "used.txt", format!("x{alias}x"));
    let shown = check(1);
    let proposals = shown.split("Not used here: ").nth(1).unwrap();
    assert!(!proposals.lines().next().unwrap().contains(&alias), "{shown}");
}

#[test]
fn all_proposals_of_one_run_fit_together() {
    let sample = Sample::new();
    write(&sample.root(), "odd.txt", "QuXon QUxon quxoN\nBox\n");
    let config = |text: &str| write(&sample.root(), ".greybox/config.toml", text);
    config("[[terms]]\nreal = \"Quxon\"\nalias = \"Box\"\n");
    let shown = text(&sample.greybox(&["check"]).assert().code(1).get_output().stdout.clone());
    let proposal = shown.split("Not used here: ").nth(1).unwrap_or_else(|| panic!("{shown}"));
    let alias = proposal.split([',', '\n']).next().unwrap();
    let entries: Vec<&str> = shown.lines().filter_map(|line| line.strip_prefix("      ")).collect();
    assert_eq!(entries.len(), 12, "{shown}");
    let entries = entries.join("\n");
    config(&format!("[[terms]]\nreal = \"Quxon\"\nalias = \"{alias}\"\n{entries}\n"));
    sample.greybox(&["check"]).assert().success();
}

#[test]
fn check_can_list_every_place() {
    let sample = Sample::new();
    for number in 10..30 {
        write(&sample.root(), &format!("notes/{number}.md"), "Muxon\n");
    }
    let check = |arguments: &[&str]| {
        text(&sample.greybox(arguments).assert().code(1).get_output().stdout.clone())
    };
    let short = check(&["check"]);
    assert!(
        short.contains("notes/17.md:1\n    ... and 12 more files; --all lists them\n"),
        "{short}"
    );
    assert!(check(&["check", "--all"]).contains("notes/29.md:1\n"));
}
