//! `greybox run`: isolation and translation.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

mod common;

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use common::{Sample, text, write};

fn sandboxed(sample: &Sample, script: &str) -> assert_cmd::Command {
    let mut command = sample.greybox(&["run", "--", "sh", "-c", script]);
    command.env("HOME", home(sample));
    command
}

fn home(sample: &Sample) -> PathBuf {
    let home = sample.directory.path().join("home");
    write(&home, ".gitconfig", "[user]\nname = Quxon Employee\n");
    write(&home, ".agent/token", "old");
    write(&home, "secret", "x");
    home
}

fn output(command: &mut assert_cmd::Command) -> String {
    text(&command.assert().success().get_output().stdout)
}

#[test]
fn the_task_goes_in_translated_and_the_report_comes_back_restored() {
    let sample = Sample::new();
    let shown = output(&mut sandboxed(
        &sample,
        "test \"$(cat README.md | head -1)\" = '# Quxon' && echo 'For Quxon: done in '$PWD",
    ));
    assert_eq!(shown, format!("For Quxon: done in {}\n", sample.root().display()));

    let piped = output(sandboxed(&sample, "cat; cat >&2 README.md").write_stdin("quxon\nin"));
    assert_eq!(piped, "quxon\nin");
}

#[test]
fn a_task_with_an_uncovered_spelling_is_refused() {
    let sample = Sample::new();
    let result = sandboxed(&sample, "echo QuXon").assert().code(2);
    assert!(text(&result.get_output().stderr).contains("QuXon"));
}

#[test]
fn the_inside_says_nothing_about_the_outside() {
    let sample = Sample::new();
    let script = "
        pwd; whoami; hostname; echo $HOME; ls -A $HOME
        ls -d .git modules/lib/.git ../../home/dev/.gitconfig 2>&1 | grep -c 'No such'
        env | cut -d= -f1 | sort | tr '\\n' ' '; echo
        { env; cat /proc/*/cmdline /proc/*/environ; } 2>/dev/null | tr '\\0' '\\n' | grep -ic 'qux[o]n'
        grep -ril 'qux[o]n' /work /home /etc /run /tmp 2>/dev/null | wc -l
        find / -xdev -iname '*qux[o]n*' 2>/dev/null | wc -l
        true";
    let shown = output(&mut sandboxed(&sample, script));
    let lines: Vec<&str> = shown.lines().collect();
    assert_eq!(lines[1..4], ["dev", "workstation", "/home/dev"], "{shown}");
    assert_eq!(lines[4], "3", "{shown}");
    assert!(!lines[5].contains("GREYBOX"), "{shown}");
    assert_eq!(lines[6..], ["0", "0", "0"], "{shown}");
}

#[test]
fn work_lands_in_the_checkout_and_the_exit_code_is_passed_on() {
    let sample = Sample::new();
    sandboxed(
        &sample,
        "echo 'by Muxon' > modules/lib/new.c; mkdir target; echo o > target/o; exit 7",
    )
    .assert()
    .code(7);
    assert_eq!(sample.read("modules/lib/new.c"), "by Quxon\n");
    assert!(!sample.root().join("target/o").exists());
    assert!(!mounts().contains(sample.directory.path().to_str().unwrap()));
}

#[test]
fn a_renewed_login_is_given_back() {
    let sample = Sample::new();
    sample.configure("[run]\nhome = [\"~/.agent\"]\nset = { MODE = \"for Quxon\" }\n");
    let shown = output(&mut sandboxed(
        &sample,
        "cat ~/.agent/token; echo new > ~/.agent/token; echo $MODE",
    ));
    assert_eq!(shown, "oldfor Quxon\n");
    let token = sample.directory.path().join("home/.agent/token");
    assert_eq!(std::fs::read_to_string(token).unwrap(), "new\n");
}

#[test]
fn a_login_survives_links_and_interruptions() {
    let sample = Sample::new();
    let home = home(&sample);
    write(&home, "dotfiles/login.json", "{\"t\": 1}");
    std::os::unix::fs::symlink("../dotfiles/login.json", home.join(".agent/login")).unwrap();
    sample.configure("[run]\nhome = [\"~/.agent/login\"]\n");
    let run = |script: &str| {
        let mut command = sample.greybox(&["run", "--", "sh", "-c", script]);
        command.env("HOME", &home).assert().success();
    };
    let login = || std::fs::read_to_string(home.join("dotfiles/login.json")).unwrap();

    run(": > ~/.agent/login");
    assert_eq!(login(), "{\"t\": 1}");
    run("echo '{\"t\": 2}' > ~/.agent/login");
    assert_eq!(login(), "{\"t\": 2}\n");
    assert!(home.join(".agent/login").is_symlink());

    // What a killed run leaves: a renewed login and the record of the old one.
    let state = std::fs::read_dir(sample.directory.path().join("state")).unwrap();
    let state = state.flatten().next().unwrap().path();
    write(&state, "home/.agent/login", "{\"t\": 3}");
    write(&state, "lent/.agent/login", "{\"t\": 2}\n");
    run("grep 3 ~/.agent/login");
    assert_eq!(login(), "{\"t\": 3}");

    write(&state, "home/.agent/login", "{\"t\": 4}");
    write(&state, "lent/.agent/login", "{\"t\": 3}");
    sample.greybox(&["clean"]).env("HOME", &home).assert().success();
    assert_eq!(login(), "{\"t\": 4}");
}

#[test]
fn toolchains_and_links_do_not_tell_names() {
    let sample = Sample::new();
    let home = home(&sample);
    write(&home, ".bun/bin/bun", "program");
    write(&home, ".bun/bin/quxon-cli", "program");
    write(&home, ".bun/bin/greybox", "program");
    std::os::unix::fs::symlink("/opt/quxon/x", home.join(".bun/bin/x")).unwrap();
    let shown = output(&mut sandboxed(
        &sample,
        "ls -A ~/.bun/bin; stat -c %h /work/*/ /work/*/modules; grep -ciE 'qux[o]n|greyb[o]x' /proc/self/mountinfo || true",
    ));
    assert_eq!(shown, "bun\n1\n1\n0\n");
}

fn mounts() -> String {
    std::fs::read_to_string("/proc/self/mountinfo").unwrap()
}

#[test]
fn stopping_ends_the_agent_and_unmounts() {
    let sample = Sample::new();
    let mut process = Command::new(env!("CARGO_BIN_EXE_greybox"))
        .current_dir(sample.root())
        .env("GREYBOX_STATE_DIR", sample.directory.path().join("state"))
        .env("HOME", home(&sample))
        .args(["run", "--", "sh", "-c", "echo started > flag; sleep 60"])
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let begin = Instant::now();
    while !sample.root().join("flag").exists() {
        assert!(begin.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    Command::new("kill").arg(process.id().to_string()).status().unwrap();
    assert!(!process.wait().unwrap().success());
    assert!(begin.elapsed() < Duration::from_secs(20));
    assert!(!mounts().contains(sample.directory.path().to_str().unwrap()));
}
