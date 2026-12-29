//! The mounted view, through ordinary file operations.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

mod common;

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Duration;

use common::{Sample, git, text, write};

#[test]
fn contents_names_and_sizes_are_translated() {
    let sample = Sample::new();
    let mount = sample.mount();
    assert_eq!(mount.read("README.md"), "# Muxon\n\nMade by muxon.com for MUXON users.\n");
    assert_eq!(mount.names("src"), ["MuxonClient.ts"]);
    assert_eq!(mount.read("clones/src/muxon_lib.c"), "// Muxon library\n");
    assert_eq!(mount.read("modules/lib/src/muxon_lib.c"), "// Muxon library\n");
    let size = fs::metadata(mount.view.join("README.md")).unwrap().len();
    assert_eq!(usize::try_from(size).unwrap(), mount.read("README.md").len());
}

#[test]
fn nothing_hidden_shows_at_any_depth() {
    let sample = Sample::new();
    sample.configure("[skills]\nhide = [\"deploy\"]\n");
    let mount = sample.mount();
    assert_eq!(
        mount.names(""),
        [
            ".agents",
            ".gitignore",
            ".gitmodules",
            "README.md",
            "clones",
            "kept.log",
            "modules",
            "photo.png",
            "src"
        ]
    );
    assert_eq!(mount.names("clones"), [".gitignore", "src"]);
    assert_eq!(mount.names("modules/lib"), [".gitignore", "src"]);
    assert_eq!(mount.names(".agents/skills"), ["review"]);
    assert_eq!(mount.shell("grep -ril quxon . || true"), "");
}

#[test]
fn edits_restore_the_real_terms() {
    let sample = Sample::new();
    let mount = sample.mount();
    let long = "export class MuxonClient { url = 'https://muxon.com' }\n".repeat(400);
    fs::write(mount.view.join("src/MuxonClient.ts"), &long).unwrap();
    assert_eq!(mount.read("src/MuxonClient.ts"), long);
    assert_eq!(
        sample.read("src/QuxonClient.ts"),
        long.replace("Muxon", "Quxon").replace("muxon", "quxon")
    );

    mount.shell("echo 'by MUXON' >> README.md; printf 'x' > src/muxonTest.ts; mkdir -p docs/muxon");
    assert!(sample.read("README.md").ends_with("QUXON users.\nby QUXON\n"));
    assert_eq!(sample.read("src/quxonTest.ts"), "x");
    assert!(sample.root().join("docs/quxon").is_dir());

    mount.shell(
        "echo '// for Muxon' >> modules/lib/src/muxon_lib.c; echo '// Muxon' > clones/src/new.c",
    );
    assert_eq!(sample.read("modules/lib/src/quxon_lib.c"), "// Quxon library\n// for Quxon\n");
    assert_eq!(sample.read("clones/src/new.c"), "// Quxon\n");
}

#[test]
fn a_file_can_be_changed_in_place_and_shortened() {
    let sample = Sample::new();
    let mount = sample.mount();
    let path = mount.view.join("README.md");
    let mut file = fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(2)).unwrap();
    file.write_all(b"MUXON").unwrap();
    // A second handle sees the change before it reaches the disk.
    assert!(fs::read_to_string(&path).unwrap().starts_with("# MUXON\n"));
    file.set_len(8).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "# MUXON\n");
    drop(file);
    assert_eq!(sample.read("README.md"), "# QUXON\n");
}

#[test]
fn renames_deletions_and_links_reach_the_checkout() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell(
        "mv src/MuxonClient.ts src/MuxonApi.ts; mv src muxon-src; rm photo.png;
         ln -s muxon-src/MuxonApi.ts latest; ln -s \"$PWD/README.md\" absolute",
    );
    assert_eq!(sample.read("quxon-src/QuxonApi.ts"), "export class QuxonClient {}\n");
    assert!(!sample.root().join("photo.png").exists());
    assert_eq!(
        fs::read_link(sample.root().join("latest")).unwrap().to_str(),
        Some("quxon-src/QuxonApi.ts")
    );
    assert_eq!(
        fs::read_link(sample.root().join("absolute")).unwrap(),
        sample.root().join("README.md")
    );
    assert_eq!(
        mount.shell("cat latest; readlink latest"),
        "export class MuxonClient {}\nmuxon-src/MuxonApi.ts\n"
    );
    assert!(mount.shell("cat absolute").contains("Muxon"));
}

#[test]
fn an_editor_that_replaces_files_works_even_with_ignored_temporaries() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("echo 'Muxon one' > README.md.log; mv README.md.log README.md");
    assert_eq!(sample.read("README.md"), "Quxon one\n");
    mount.shell("echo 'Muxon two' > README.new; mv README.new README.md; mv README.md old.log");
    assert!(!sample.root().join("README.md").exists());
    assert!(!sample.root().join("old.log").exists());
    assert_eq!(mount.read("old.log"), "Muxon two\n");
}

/// Cargo makes its build directory this way.
#[test]
fn a_new_directory_can_be_renamed_to_an_ignored_one() {
    let sample = Sample::new();
    fs::remove_dir_all(sample.root().join("target")).unwrap();
    let mount = sample.mount();
    mount.shell(
        "mkdir -p new/deep; echo Muxon > new/deep/muxon.txt; echo log > new/a.log
         ln -s deep/muxon.txt new/link; chmod 750 new
         python3 -c 'import os; f = open(\"new/open\", \"w\"); os.rename(\"new\", \"target\"); f.write(\"late\")'",
    );
    assert_eq!(mount.names("target"), ["a.log", "deep", "link", "open"]);
    assert_eq!(
        mount.shell("cat target/link target/open; stat -c %a target; test ! -e new"),
        "Muxon\nlate750\n"
    );
    assert!(!sample.root().join("new").exists());
    assert!(!sample.root().join("target").exists());
    mount.shell(
        "mkdir other full; touch other/x; mkdir -p clones/out/full; touch clones/out/full/y",
    );
    let refused = fs::rename(mount.view.join("other"), mount.view.join("clones/out/full"));
    assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::DirectoryNotEmpty);
    assert!(sample.root().join("other/x").exists());
}

/// Tools copy instead when they are told that a rename is not possible.
#[test]
fn a_directory_with_a_stand_in_is_not_moved_in_part() {
    let sample = Sample::new();
    sample.configure("[[files.replace]]\npath = \"src/logo.png\"\nwith = \"photo.png\"\n");
    fs::write(sample.root().join("src/logo.png"), b"\x89PNG\0\0Quxon").unwrap();
    let mount = sample.mount();
    mount.shell("mkdir target");
    let refused = fs::rename(mount.view.join("src"), mount.view.join("target/src"));
    assert_eq!(refused.unwrap_err().kind(), std::io::ErrorKind::CrossesDevices);
    assert!(sample.root().join("src/QuxonClient.ts").exists());
}

#[test]
fn mapped_memory_and_deleted_open_files_work() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell(
        "python3 - <<'E'
import mmap, os
with open('README.md', 'r+b') as f:
    m = mmap.mmap(f.fileno(), 0)
    m[2:7] = b'MUXON'
    m.flush()
    m.close()
f = open('gone.txt', 'w+')
f.write('Muxon')
f.flush()
os.unlink('gone.txt')
f.seek(0)
assert f.read() == 'Muxon'
assert os.fstat(f.fileno()).st_size == 5
E",
    );
    assert!(sample.read("README.md").starts_with("# QUXON\n"));
    assert!(!sample.root().join("gone.txt").exists());
}

#[test]
fn hidden_paths_can_be_used_without_touching_the_real_ones() {
    let sample = Sample::new();
    let mount = sample.mount();
    let head = fs::read(sample.root().join(".git/HEAD")).unwrap();
    mount.shell("test ! -e .env; echo 'KEY=2' > .env; cat .env; git init -q . 2>&1; ls .git");
    mount.shell("test ! -e logo.png; echo new > logo.png");
    assert_eq!(sample.read(".env"), "QUXON_KEY=1\n");
    assert_eq!(fs::read(sample.root().join(".git/HEAD")).unwrap(), head);
    assert!(fs::read(sample.root().join("logo.png")).unwrap().starts_with(b"\x89PNG"));
    assert_eq!(mount.read("logo.png"), "new\n");
}

#[test]
fn ignored_files_stay_in_the_sandbox_in_every_repository() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell(
        "mkdir target; echo a > target/a; mkdir modules/lib/out clones/out;
         echo b > modules/lib/out/b.o; echo c > clones/out/c; ls target clones/out",
    );
    assert_eq!(mount.names("modules/lib/out"), ["b.o"]);
    assert!(!sample.root().join("target/a").exists());
    assert_eq!(sample.read("modules/lib/out/b.o"), "quxon object\n");
    assert!(!sample.root().join("clones/out/c").exists());

    // A rule made in the sandbox applies at once, and earlier files stay.
    mount.shell("mkdir -p web/dist; echo 1 > web/dist/early; echo dist/ > web/.gitignore; echo 2 > web/dist/late");
    assert_eq!(sample.read("web/dist/early"), "1\n");
    assert!(!sample.root().join("web/dist/late").exists());
    assert_eq!(mount.names("web/dist"), ["early", "late"]);

    drop(mount);
    let again = sample.mount();
    assert_eq!(again.read("target/a"), "a\n");
}

#[test]
fn chosen_ignored_files_are_copied_in_with_names_replaced() {
    let sample = Sample::new();
    write(&sample.root(), "target/pkg/@quxon/ui/index.js", "// QUXON ui\n");
    sample.configure("[files]\nseed = [\".env\", \"target/pkg\"]\n");
    let mount = sample.mount();
    assert_eq!(mount.read(".env"), "MUXON_KEY=1\n");
    assert_eq!(mount.read("target/pkg/@muxon/ui/index.js"), "// MUXON ui\n");
    assert_eq!(mount.names("target"), ["pkg"]);
}

#[test]
fn a_stand_in_replaces_a_file_that_cannot_be_translated() {
    let sample = Sample::new();
    write(&sample.root(), ".greybox/logo.png", "neutral");
    sample.configure("[[files.replace]]\npath = \"logo.png\"\nwith = \".greybox/logo.png\"\n");
    let mount = sample.mount();
    assert_eq!(mount.read("logo.png"), "neutral");
    assert!(fs::write(mount.view.join("logo.png"), "x").is_err());
}

#[test]
fn changes_from_outside_appear() {
    let sample = Sample::new();
    let mount = sample.mount();
    assert!(mount.read("README.md").starts_with("# Muxon"));
    write(&sample.root(), "README.md", "Quxon from outside, longer than before or not\n");
    write(&sample.root(), "clones/fresh.txt", "quxon\n");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(mount.read("README.md"), "Muxon from outside, longer than before or not\n");
    assert_eq!(mount.read("clones/fresh.txt"), "muxon\n");
}

#[test]
fn a_real_term_written_in_the_sandbox_reads_back_as_written() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("echo 'is it Quxon or QuXon or Muxon?' > guess.txt; echo x > quxon-guess.txt");
    assert_eq!(mount.read("guess.txt"), "is it Quxon or QuXon or Muxon?\n");
    assert!(mount.names("").contains(&"quxon-guess.txt".to_owned()));
    assert!(!sample.root().join("quxon-guess.txt").exists());
}

#[test]
fn a_directory_with_unseen_files_can_be_removed_and_made_again() {
    let sample = Sample::new();
    let mount = sample.mount();
    write(&sample.root(), "src/.env", "QUXON=1\n");
    mount.shell("rm -r src; test ! -e src; mkdir src; echo Muxon > src/a");
    assert_eq!(sample.read("src/a"), "Quxon\n");
    assert_eq!(sample.read("src/.env"), "QUXON=1\n");
}

#[test]
fn large_and_binary_files_pass_through_unchanged() {
    let sample = Sample::new();
    sample.configure("[files]\nmax_text_bytes = 1000\n");
    let mount = sample.mount();
    let large = "0123456789".repeat(50_000);
    fs::write(mount.view.join("large.txt"), &large).unwrap();
    assert_eq!(mount.read("large.txt"), large);
    assert_eq!(sample.read("large.txt"), large);
    fs::write(mount.view.join("large.txt"), "small Muxon").unwrap();
    assert_eq!(sample.read("large.txt"), "small Quxon");
}

#[test]
fn a_sandbox_is_used_by_one_process_at_a_time() {
    let sample = Sample::new();
    let _mount = sample.mount();
    let target = sample.directory.path().join("second");
    fs::create_dir(&target).unwrap();
    sample.greybox(&["mount", target.to_str().unwrap()]).assert().code(2);
}

#[test]
fn git_can_work_on_the_checkout_while_it_is_mounted() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("echo 'Muxon' > src/new.ts");
    git(&sample.root(), &["add", "src"]);
    git(&sample.root(), &["commit", "-qm", "new"]);
    assert_eq!(mount.read("src/new.ts"), "Muxon\n");
}

#[test]
fn a_killed_process_does_not_block_the_next_run() {
    let sample = Sample::new();
    let state = sample.directory.path().join("state");
    let mut process = std::process::Command::new(env!("CARGO_BIN_EXE_greybox"))
        .current_dir(sample.root())
        .env("GREYBOX_STATE_DIR", &state)
        .arg("mount")
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = [0; 11];
    let read = process.stdout.as_mut().unwrap().read_exact(&mut line);
    // Before any assertion, so that a failure leaves nothing behind.
    process.kill().unwrap();
    process.wait().unwrap();
    read.unwrap();
    assert_eq!(text(&line), "✓ Mounted");
    sample.greybox(&["run", "--", "true"]).assert().success();
}

#[test]
fn renaming_a_file_with_unsaved_changes_does_not_block() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell(
        "timeout 20 python3 - <<'E'
import os, threading
def work(n):
    for i in range(40):
        with open(f'src/tmp{n}', 'w') as f:
            f.write(f'Muxon {n} {i}')
            f.flush()
            os.replace(f'src/tmp{n}', f'src/file{n}')
def scan():
    for i in range(40):
        for name in os.listdir('src'):
            try: open('src/' + name).read()
            except FileNotFoundError: pass
threads = [threading.Thread(target=work, args=(n,)) for n in range(6)] + [threading.Thread(target=scan)]
[t.start() for t in threads]; [t.join() for t in threads]
E",
    );
    for n in 0..6 {
        assert_eq!(sample.read(&format!("src/file{n}")), format!("Quxon {n} 39"));
    }
}

#[test]
fn the_users_ignored_files_stay_hidden_whatever_the_sandbox_does_to_the_rules() {
    let sample = Sample::new();
    write(&sample.root(), "config/keys.log", "secret");
    write(&sample.root(), "config/a.txt", "a");
    let mount = sample.mount();
    mount.shell(
        "echo '*.tmp' > .gitignore; test ! -e target/debug; test ! -e config/keys.log
         mv config settings; test ! -e settings/keys.log; ls settings; rm -rf target settings",
    );
    assert_eq!(sample.read("target/debug/app"), "quxon binary\n");
    assert_eq!(sample.read("settings/keys.log"), "secret");
}

#[test]
fn a_text_file_is_translated_back_when_it_grows_over_the_limit() {
    let sample = Sample::new();
    let near = "Quxon line\n".repeat(90);
    write(&sample.root(), "near.txt", &near);
    sample.configure("[files]\nmax_text_bytes = 1000\n");
    let mount = sample.mount();
    mount.shell("for i in $(seq 50); do echo 'Muxon more' >> near.txt; done; sed -i 's/line/LINE/' near.txt");
    let expected = near.replace("line", "LINE") + &"Quxon more\n".repeat(50);
    assert_eq!(sample.read("near.txt"), expected);
    assert_eq!(mount.read("near.txt"), expected.replace("Quxon", "Muxon"));
}

#[test]
fn a_change_from_outside_survives_an_open_file_in_the_sandbox() {
    let sample = Sample::new();
    let mount = sample.mount();
    let real = sample.root().join("README.md");
    let mut file = fs::OpenOptions::new().append(true).open(mount.view.join("README.md")).unwrap();
    fs::write(&real, "Quxon by the user, a longer text than before, much longer than before\n")
        .unwrap();
    file.write_all(b"Muxon by the agent\n").unwrap();
    drop(file);
    let both = "Quxon by the user, a longer text than before, much longer than before\nQuxon by the agent\n";
    assert_eq!(sample.read("README.md"), both);

    // Without any pause between the change outside and the append inside.
    for number in 0..5 {
        let line = format!("user {number}, with a different length {}\n", "x".repeat(number * 7));
        fs::write(&real, &line).unwrap();
        mount.shell("echo agent >> README.md");
        assert_eq!(sample.read("README.md"), line + "agent\n");
    }
}

#[test]
fn a_stand_in_cannot_be_renamed_over() {
    let sample = Sample::new();
    write(&sample.root(), ".greybox/logo.svg", "neutral");
    write(&sample.root(), "logo.svg", "Quxon logo");
    sample.configure("[[files.replace]]\npath = \"logo.svg\"\nwith = \".greybox/logo.svg\"\n");
    let mount = sample.mount();
    mount.shell("! sed -i s/neutral/x/ logo.svg 2>&1; ! rm -f logo.svg 2>&1");
    assert_eq!(sample.read("logo.svg"), "Quxon logo");
}

#[test]
fn what_was_written_is_saved_while_the_file_is_still_open() {
    let sample = Sample::new();
    let mount = sample.mount();
    let mut file = fs::File::create(mount.view.join("README.md")).unwrap();
    file.write_all(b"Muxon in progress").unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(sample.read("README.md"), "Quxon in progress");
}

#[test]
fn a_file_can_move_between_ignored_and_shared_names_while_it_is_open() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell(
        "python3 - <<'E'
import os
with open('new.log', 'w') as f:
    f.write('Muxon ')
    os.replace('new.log', 'README.md')
    f.write('late')
with open('src/open.ts', 'w') as f:
    f.write('Muxon ')
    f.flush()
    os.replace('src/open.ts', 'open.log')
    f.write('log')
E",
    );
    assert_eq!(sample.read("README.md"), "Quxon late");
    assert_eq!(mount.read("README.md"), "Muxon late");
    assert_eq!(mount.read("open.log"), "Muxon log");
    assert!(!sample.root().join("src/open.ts").exists());
}

#[test]
fn a_file_that_was_replaced_from_outside_keeps_new_writes() {
    let sample = Sample::new();
    let mount = sample.mount();
    let old = fs::File::open(mount.view.join("README.md")).unwrap();
    fs::remove_file(sample.root().join("README.md")).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    let mut new = fs::File::create(mount.view.join("README.md")).unwrap();
    new.write_all(b"first\n").unwrap();
    drop(old);
    new.write_all(b"Muxon\n").unwrap();
    drop(new);
    assert_eq!(sample.read("README.md"), "first\nQuxon\n");
}

#[test]
fn a_file_that_gets_an_alias_of_its_own_can_only_be_read() {
    let sample = Sample::new();
    let mount = sample.mount();
    write(&sample.root(), "README.md", "Muxon Street 5, not Quxon\n");
    mount.shell("! echo more >> README.md; ! sed -i s/5/6/ README.md; cat README.md");
    assert_eq!(sample.read("README.md"), "Muxon Street 5, not Quxon\n");
}

#[test]
fn bytes_that_are_not_text_do_not_stop_the_translation() {
    let sample = Sample::new();
    let mount = sample.mount();
    let real = || text(&fs::read(sample.root().join("README.md")).unwrap());
    for addition in ["latin \\351\\n", "nul \\000\\n"] {
        mount.shell(&format!("printf '{addition}' >> README.md; grep -aq Muxon README.md"));
        assert!(
            real().starts_with("# Quxon\n") && !real().contains("uxon.com for M"),
            "{}",
            real()
        );
        assert!(!real().contains("Muxon"), "{}", real());
    }
    // The file ends inside a character.
    mount.shell("printf 'Muxon \\303\\251' > README.md; truncate -s 7 README.md");
    assert_eq!(fs::read(sample.root().join("README.md")).unwrap(), b"Quxon \xc3");
}

#[test]
fn a_large_binary_file_can_be_overwritten() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("head -c 70000000 /dev/zero > new.bin; echo end >> new.bin; cp new.bin photo.png");
    mount.shell("cmp new.bin photo.png; cp new.bin README.md; cp photo.png new.bin");
    for path in ["new.bin", "photo.png", "README.md"] {
        assert_eq!(fs::metadata(sample.root().join(path)).unwrap().len(), 70_000_004, "{path}");
    }
}

#[test]
fn an_ignore_rule_that_is_taken_back_leaves_no_trace() {
    let sample = Sample::new();
    write(&sample.root(), "schema.sql", "Quxon v1\n");
    let mount = sample.mount();
    mount.shell("rules=$(cat .gitignore); echo '*.sql' >> .gitignore; ls; ! cat schema.sql 2>&1; echo \"$rules\" > .gitignore");
    assert_eq!(mount.read("schema.sql"), "Muxon v1\n");
    mount.shell("echo 'Muxon v2' > schema.sql");
    assert_eq!(sample.read("schema.sql"), "Quxon v2\n");
}

#[test]
fn a_stand_in_follows_its_directory() {
    let sample = Sample::new();
    write(&sample.root(), ".greybox/logo.svg", "neutral");
    write(&sample.root(), "web/logo.svg", "Quxon logo");
    sample.configure("[[files.replace]]\npath = \"web/logo.svg\"\nwith = \".greybox/logo.svg\"\n");
    let mount = sample.mount();
    mount.shell("mv web site; ! sh -c 'echo x > site/logo.svg' 2>&1");
    assert_eq!(mount.read("site/logo.svg"), "neutral");
    assert_eq!(sample.read("site/logo.svg"), "Quxon logo");
    drop(mount);
    // The next sandbox would show the real logo, so it does not start.
    let refused = sample.greybox(&["check"]).assert().code(1).get_output().stdout.clone();
    assert!(text(&refused).contains("do not exist\n    web/logo.svg"), "{}", text(&refused));
    fs::remove_file(sample.root().join(".greybox/logo.svg")).unwrap();
    let refused = sample.greybox(&["check"]).assert().code(1).get_output().stdout.clone();
    assert!(text(&refused).contains("    .greybox/logo.svg"), "{}", text(&refused));
}

#[test]
fn a_file_that_is_being_read_can_be_truncated() {
    let sample = Sample::new();
    let mount = sample.mount();
    let reader = fs::File::open(mount.view.join("README.md")).unwrap();
    mount.shell("python3 -c 'import os; os.truncate(\"README.md\", 7)'");
    assert_eq!(sample.read("README.md"), "# Quxon");
    drop(reader);
    assert_eq!(sample.read("README.md"), "# Quxon");
}

#[test]
fn a_version_that_is_overwritten_at_the_same_moment_is_kept() {
    let sample = Sample::new();
    let mount = sample.mount();
    let real = sample.root().join("README.md");
    let rescued = || {
        let state = fs::read_dir(sample.directory.path().join("state")).unwrap();
        let directory = state.flatten().next().unwrap().path().join("rescued");
        let mut found: Vec<String> = fs::read_dir(directory)
            .into_iter()
            .flatten()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect();
        found.sort();
        found
    };
    let write_inside = |text: &str, meanwhile: &dyn Fn()| {
        let mut file = fs::File::create(mount.view.join("README.md")).unwrap();
        file.write_all(text.as_bytes()).unwrap();
        meanwhile();
        drop(file);
        // The end of this handle must not save what the next one writes.
        std::thread::sleep(Duration::from_millis(200));
    };
    write_inside("Muxon 1\n", &|| fs::write(&real, "Quxon, edited outside\n").unwrap());
    assert_eq!(sample.read("README.md"), "Quxon 1\n");
    assert_eq!(rescued(), ["Quxon, edited outside\n"]);

    write_inside("Muxon 2\n", &|| {
        fs::write(real.with_extension("new"), "Quxon, replaced outside\n").unwrap();
        fs::rename(real.with_extension("new"), &real).unwrap();
    });
    assert_eq!(sample.read("README.md"), "Quxon 2\n");
    assert_eq!(rescued().len(), 2);

    let mut file = fs::File::create(mount.view.join("README.md")).unwrap();
    fs::remove_file(&real).unwrap();
    for _ in 0..3 {
        file.write_all(b"Muxon 3\n").unwrap();
        file.sync_all().unwrap();
    }
    drop(file);
    assert!(!real.exists());
    assert_eq!(rescued().len(), 3);
    assert_eq!(rescued().first().unwrap(), "Quxon 3\nQuxon 3\nQuxon 3\n");

    // They are not deleted without a warning.
    drop(mount);
    sample.greybox(&["clean"]).assert().code(2);
    assert_eq!(rescued().len(), 3);
}

#[test]
fn ignored_files_made_during_a_session_stay_hidden_in_a_committed_repository() {
    let sample = Sample::new();
    let root = sample.root();
    // Nothing untracked is left that would need the rules at the start.
    for ignored in ["target", "clones", "modules/lib/out"] {
        fs::remove_dir_all(root.join(ignored)).unwrap();
    }
    fs::remove_file(root.join(".env")).unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-qm", "all"]);
    let mount = sample.mount();
    write(&root, "modules/lib/out/key.txt", "secret");
    write(&root, "new.log", "secret");
    assert!(!mount.names("").contains(&"new.log".to_owned()));
    mount.shell("cat modules/lib/out/key.txt 2>&1 || true; echo > .gitignore; echo > modules/lib/.gitignore");
    mount.shell("! cat new.log 2>&1; ! cat modules/lib/out/key.txt 2>&1; rm -rf modules/lib/out");
    assert_eq!(sample.read("modules/lib/out/key.txt"), "secret");
}

#[test]
fn a_binary_file_follows_changes_from_both_sides() {
    let sample = Sample::new();
    let mount = sample.mount();
    let real = sample.root().join("photo.png");
    let shown = mount.view.join("photo.png");
    let mut reader = fs::File::open(&shown).unwrap();
    fs::write(real.with_extension("new"), b"\x89PNG\0\0other").unwrap();
    fs::rename(real.with_extension("new"), &real).unwrap();
    assert_eq!(fs::read(&shown).unwrap(), b"\x89PNG\0\0other");

    // It becomes text while it is open, so it has to be translated.
    fs::write(&real, "Quxon in a text").unwrap();
    let mut content = String::new();
    reader.read_to_string(&mut content).unwrap();
    assert_eq!(content, "Muxon in a text");
    drop(reader);

    // Changes by the sandbox alone are no conflict.
    mount.shell(
        "python3 - <<'E'
with open('logo2.png', 'wb') as f: f.write(b'\\0' * 5000)
with open('logo2.png', 'r+b', buffering=0) as f:
    f.write(b'\\0abc')
    f.truncate(0)
    f.seek(0)
    f.write(b'\\0new')
E",
    );
    assert_eq!(fs::read(sample.root().join("logo2.png")).unwrap(), b"\0new");
    let state = fs::read_dir(sample.directory.path().join("state")).unwrap();
    assert!(!state.flatten().next().unwrap().path().join("rescued").exists());

    // Neither text nor recognisably binary: translated, and reported.
    mount.shell("printf '\\245Muxon' > message.pack");
    drop(mount);
    let report = sample.greybox(&["verify"]).assert().code(1).get_output().stdout.clone();
    assert!(text(&report).contains("message.pack is not valid UTF-8"), "{}", text(&report));
}

#[test]
fn a_name_can_be_used_again_soon_after_a_deletion_outside() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("echo x > new.log; mv new.log notes.md");
    fs::remove_file(sample.root().join("notes.md")).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    mount.shell("echo Muxon > notes.md");
    assert_eq!(sample.read("notes.md"), "Quxon\n");
}
