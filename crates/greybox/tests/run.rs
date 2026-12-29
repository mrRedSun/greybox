//! `greybox run`: what an agent finds, and what comes back.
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
fn the_users_system_is_there_and_the_real_checkout_is_not() {
    let sample = Sample::new();
    let script = "
        cat ~/secret; echo; git config --global user.name; echo $AGENT_KEY
        basename $PWD; echo $OLDPWD; ls -A ~/../qux*n-app | wc -l
        ls -d .git modules/lib/.git 2>&1 | grep -c 'No such'
        cat /proc/*/cmdline | tr '\\0' '\\n' | grep -c 'qux[o]n-app'
        true";
    let mut command = sandboxed(&sample, script);
    command.env("AGENT_KEY", "k").env("OLDPWD", sample.root().join("src/QuxonOld"));
    let shown = output(&mut command);
    let old = sample.root().join("src/QuxonOld");
    let expected = format!("x\nQuxon Employee\nk\nquxon-app\n{}\n0\n2\n0\n", old.display());
    assert_eq!(shown, expected);
    let inside = "test $(basename $PWD) = mux''on-app && test ! -e $OLDPWD && \
                  case $OLDPWD in $PWD/src/Mux''onOld) ;; *) exit 1 ;; esac";
    let mut command = sandboxed(&sample, inside);
    command.env("OLDPWD", old).assert().success();
}

#[test]
fn a_program_of_the_repository_runs_in_the_view() {
    use std::os::unix::fs::PermissionsExt;
    let sample = Sample::new();
    write(&sample.root(), "quxon.sh", "#!/bin/sh\npwd; echo Quxon > made\n");
    let program = sample.root().join("quxon.sh");
    std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut command = sample.greybox(&["run", "--", "./quxon.sh"]);
    assert_eq!(output(&mut command), format!("{}\n", sample.root().display()));
    assert_eq!(sample.read("made"), "Quxon\n");
}

#[test]
fn what_the_agent_leaves_running_ends_with_it() {
    let sample = Sample::new();
    let begin = Instant::now();
    sandboxed(&sample, "sleep 60 >/dev/null 2>&1 & exit 0").assert().success();
    assert!(begin.elapsed() < Duration::from_secs(20));
    assert!(!mounts().contains(sample.directory.path().to_str().unwrap()));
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
