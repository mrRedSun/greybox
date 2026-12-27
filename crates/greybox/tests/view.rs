//! The mounted view, through ordinary file operations.
#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

mod common;

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::time::Duration;

use common::{Sample, git, write};

#[test]
fn contents_names_and_sizes_are_translated() {
    let sample = Sample::new();
    let mount = sample.mount();
    assert_eq!(
        mount.read("README.md"),
        "# Myson\n\nMade by myson.com for MYSON users.\n"
    );
    assert_eq!(mount.names("src"), ["MysonClient.ts"]);
    assert_eq!(mount.read("clones/src/myson_lib.c"), "// Myson library\n");
    assert_eq!(
        mount.read("modules/lib/src/myson_lib.c"),
        "// Myson library\n"
    );
    let size = fs::metadata(mount.view.join("README.md")).unwrap().len();
    assert_eq!(
        usize::try_from(size).unwrap(),
        mount.read("README.md").len()
    );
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
    assert_eq!(mount.shell("grep -ril dyson . || true"), "");
}

#[test]
fn edits_restore_the_real_terms() {
    let sample = Sample::new();
    let mount = sample.mount();
    let long = "export class MysonClient { url = 'https://myson.com' }\n".repeat(400);
    fs::write(mount.view.join("src/MysonClient.ts"), &long).unwrap();
    assert_eq!(mount.read("src/MysonClient.ts"), long);
    assert_eq!(
        sample.read("src/DysonClient.ts"),
        long.replace("Myson", "Dyson").replace("myson", "dyson")
    );

    mount.shell("echo 'by MYSON' >> README.md; printf 'x' > src/mysonTest.ts; mkdir -p docs/myson");
    assert!(
        sample
            .read("README.md")
            .ends_with("DYSON users.\nby DYSON\n")
    );
    assert_eq!(sample.read("src/dysonTest.ts"), "x");
    assert!(sample.root().join("docs/dyson").is_dir());

    mount.shell(
        "echo '// for Myson' >> modules/lib/src/myson_lib.c; echo '// Myson' > clones/src/new.c",
    );
    assert_eq!(
        sample.read("modules/lib/src/dyson_lib.c"),
        "// Dyson library\n// for Dyson\n"
    );
    assert_eq!(sample.read("clones/src/new.c"), "// Dyson\n");
}

#[test]
fn a_file_can_be_changed_in_place_and_shortened() {
    let sample = Sample::new();
    let mount = sample.mount();
    let path = mount.view.join("README.md");
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .unwrap();
    file.seek(SeekFrom::Start(2)).unwrap();
    file.write_all(b"MYSON").unwrap();
    // A second handle sees the change before it reaches the disk.
    assert!(fs::read_to_string(&path).unwrap().starts_with("# MYSON\n"));
    file.set_len(8).unwrap();
    file.seek(SeekFrom::Start(0)).unwrap();
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    assert_eq!(text, "# MYSON\n");
    drop(file);
    assert_eq!(sample.read("README.md"), "# DYSON\n");
}

#[test]
fn renames_deletions_and_links_reach_the_checkout() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell(
        "mv src/MysonClient.ts src/MysonApi.ts; mv src myson-src; rm photo.png;
         ln -s myson-src/MysonApi.ts latest; ln -s \"$PWD/README.md\" absolute",
    );
    assert_eq!(
        sample.read("dyson-src/DysonApi.ts"),
        "export class DysonClient {}\n"
    );
    assert!(!sample.root().join("photo.png").exists());
    assert_eq!(
        fs::read_link(sample.root().join("latest"))
            .unwrap()
            .to_str(),
        Some("dyson-src/DysonApi.ts")
    );
    assert_eq!(
        fs::read_link(sample.root().join("absolute")).unwrap(),
        sample.root().join("README.md")
    );
    assert_eq!(
        mount.shell("cat latest; readlink latest"),
        "export class MysonClient {}\nmyson-src/MysonApi.ts\n"
    );
    assert!(mount.shell("cat absolute").contains("Myson"));
}

#[test]
fn an_editor_that_replaces_files_works_even_with_ignored_temporaries() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("echo 'Myson one' > README.md.log; mv README.md.log README.md");
    assert_eq!(sample.read("README.md"), "Dyson one\n");
    mount.shell("echo 'Myson two' > README.new; mv README.new README.md; mv README.md old.log");
    assert!(!sample.root().join("README.md").exists());
    assert!(!sample.root().join("old.log").exists());
    assert_eq!(mount.read("old.log"), "Myson two\n");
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
    m[2:7] = b'MYSON'
    m.flush()
    m.close()
f = open('gone.txt', 'w+')
f.write('Myson')
f.flush()
os.unlink('gone.txt')
f.seek(0)
assert f.read() == 'Myson'
assert os.fstat(f.fileno()).st_size == 5
E",
    );
    assert!(sample.read("README.md").starts_with("# DYSON\n"));
    assert!(!sample.root().join("gone.txt").exists());
}

#[test]
fn hidden_paths_can_be_used_without_touching_the_real_ones() {
    let sample = Sample::new();
    let mount = sample.mount();
    let head = fs::read(sample.root().join(".git/HEAD")).unwrap();
    mount.shell("test ! -e .env; echo 'KEY=2' > .env; cat .env; git init -q . 2>&1; ls .git");
    mount.shell("test ! -e logo.png; echo new > logo.png");
    assert_eq!(sample.read(".env"), "DYSON_KEY=1\n");
    assert_eq!(fs::read(sample.root().join(".git/HEAD")).unwrap(), head);
    assert!(
        fs::read(sample.root().join("logo.png"))
            .unwrap()
            .starts_with(b"\x89PNG")
    );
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
    assert_eq!(sample.read("modules/lib/out/b.o"), "dyson object\n");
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
    write(
        &sample.root(),
        "target/pkg/@dyson/ui/index.js",
        "// DYSON ui\n",
    );
    sample.configure("[files]\nseed = [\".env\", \"target/pkg\"]\n");
    let mount = sample.mount();
    assert_eq!(mount.read(".env"), "MYSON_KEY=1\n");
    assert_eq!(mount.read("target/pkg/@myson/ui/index.js"), "// MYSON ui\n");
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
    assert!(mount.read("README.md").starts_with("# Myson"));
    write(
        &sample.root(),
        "README.md",
        "Dyson from outside, longer than before or not\n",
    );
    write(&sample.root(), "clones/fresh.txt", "dyson\n");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(
        mount.read("README.md"),
        "Myson from outside, longer than before or not\n"
    );
    assert_eq!(mount.read("clones/fresh.txt"), "myson\n");
}

#[test]
fn a_real_term_written_in_the_sandbox_reads_back_as_written() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("echo 'is it Dyson or DySon or Myson?' > guess.txt; echo x > dyson-guess.txt");
    assert_eq!(mount.read("guess.txt"), "is it Dyson or DySon or Myson?\n");
    assert!(mount.names("").contains(&"dyson-guess.txt".to_owned()));
    assert!(!sample.root().join("dyson-guess.txt").exists());
}

#[test]
fn a_directory_with_unseen_files_can_be_removed_and_made_again() {
    let sample = Sample::new();
    let mount = sample.mount();
    write(&sample.root(), "src/.env", "DYSON=1\n");
    mount.shell("rm -r src; test ! -e src; mkdir src; echo Myson > src/a");
    assert_eq!(sample.read("src/a"), "Dyson\n");
    assert_eq!(sample.read("src/.env"), "DYSON=1\n");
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
    fs::write(mount.view.join("large.txt"), "small Myson").unwrap();
    assert_eq!(sample.read("large.txt"), "small Dyson");
}

#[test]
fn a_sandbox_is_used_by_one_process_at_a_time() {
    let sample = Sample::new();
    let _mount = sample.mount();
    let target = sample.directory.path().join("second");
    fs::create_dir(&target).unwrap();
    sample
        .greybox(&["mount", target.to_str().unwrap()])
        .assert()
        .code(2);
}

#[test]
fn git_can_work_on_the_checkout_while_it_is_mounted() {
    let sample = Sample::new();
    let mount = sample.mount();
    mount.shell("echo 'Myson' > src/new.ts");
    git(&sample.root(), &["add", "src"]);
    git(&sample.root(), &["commit", "-qm", "new"]);
    assert_eq!(mount.read("src/new.ts"), "Myson\n");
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
    let mut first = [0; 7];
    process
        .stdout
        .as_mut()
        .unwrap()
        .read_exact(&mut first)
        .unwrap();
    assert_eq!(&first, b"Mounted");
    process.kill().unwrap();
    process.wait().unwrap();
    sample.greybox(&["run", "--", "true"]).assert().success();
}
