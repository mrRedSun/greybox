//! A branded sample repository with a submodule and a plain clone.
#![allow(dead_code, reason = "each test program uses a part of these helpers")]
#![allow(clippy::unwrap_used, reason = "a failed step fails the test")]

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Sample {
    pub directory: tempfile::TempDir,
}

pub fn git(directory: &Path, arguments: &[&str]) {
    let status = Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args([
            "-c",
            "protocol.file.allow=always",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(arguments)
        .output()
        .unwrap();
    assert!(status.status.success(), "git {arguments:?}: {status:?}");
}

pub fn write(root: &Path, path: &str, content: impl AsRef<[u8]>) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, content).unwrap();
}

fn repository(directory: &Path, files: &[(&str, &str)]) {
    std::fs::create_dir_all(directory).unwrap();
    git(directory, &["init", "-q"]);
    for (path, content) in files {
        write(directory, path, content);
    }
    git(directory, &["add", "-A"]);
    git(directory, &["commit", "-qm", "start"]);
}

impl Sample {
    pub fn new() -> Self {
        let sample = Self {
            directory: tempfile::tempdir().unwrap(),
        };
        let root = sample.root();
        let library = sample.directory.path().join("library");
        repository(
            &library,
            &[
                (".gitignore", "out/\n"),
                ("src/dyson_lib.c", "// Dyson library\n"),
            ],
        );
        repository(
            &root,
            &[
                (".gitignore", "/target/\nclones/\n*.log\n.env\nkept.log\n"),
                (
                    "README.md",
                    "# Dyson\n\nMade by dyson.com for DYSON users.\n",
                ),
                ("src/DysonClient.ts", "export class DysonClient {}\n"),
                (".agents/skills/deploy/SKILL.md", "Deploy to Dyson\n"),
                (".agents/skills/review/SKILL.md", "Review for Dyson\n"),
            ],
        );
        git(
            &root,
            &[
                "submodule",
                "add",
                "-q",
                library.to_str().unwrap(),
                "modules/lib",
            ],
        );
        write(&root, "kept.log", "tracked although ignored\n");
        git(&root, &["add", "-f", "kept.log"]);
        git(&root, &["commit", "-qm", "library"]);
        git(&root, &["clone", "-q", library.to_str().unwrap(), "clones"]);
        write(&root, "clones/out/a.o", "dyson object\n");
        write(&root, "modules/lib/out/b.o", "dyson object\n");
        write(&root, "target/debug/app", "dyson binary\n");
        write(&root, ".env", "DYSON_KEY=1\n");
        write(&root, "logo.png", b"\x89PNG\0\0Dyson logo");
        write(&root, "photo.png", b"\x89PNG\0\0nothing");
        sample.configure("");
        sample
    }

    /// The path of the sample carries the brand, as real ones do.
    pub fn root(&self) -> PathBuf {
        self.directory
            .path()
            .canonicalize()
            .unwrap()
            .join("dyson-app")
    }

    pub fn configure(&self, more: &str) {
        let terms = "[[terms]]\nreal = \"Dyson\"\nalias = \"Myson\"\n";
        write(
            &self.root(),
            ".greybox/config.toml",
            format!("{terms}{more}"),
        );
    }

    pub fn greybox(&self, arguments: &[&str]) -> assert_cmd::Command {
        let mut command = assert_cmd::Command::cargo_bin("greybox").unwrap();
        command
            .current_dir(self.root())
            .env("GREYBOX_STATE_DIR", self.directory.path().join("state"))
            .args(arguments);
        command
    }

    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.root().join(path)).unwrap()
    }
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// A mounted view, ended with the signal that Ctrl-C sends.
pub struct Mount {
    process: std::process::Child,
    pub view: PathBuf,
}

impl Sample {
    pub fn mount(&self) -> Mount {
        let view = self.directory.path().canonicalize().unwrap().join("view");
        std::fs::create_dir_all(&view).unwrap();
        let mut process = Command::new(env!("CARGO_BIN_EXE_greybox"))
            .current_dir(self.root())
            .env("GREYBOX_STATE_DIR", self.directory.path().join("state"))
            .arg("mount")
            .arg(&view)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let output = process.stdout.take().unwrap();
        std::io::BufRead::read_line(&mut std::io::BufReader::new(output), &mut line).unwrap();
        assert!(line.starts_with("Mounted"), "{line}");
        Mount { process, view }
    }
}

impl Mount {
    pub fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.view.join(path)).unwrap()
    }

    pub fn names(&self, path: &str) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.view.join(path))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    pub fn shell(&self, script: &str) -> String {
        let output = Command::new("sh")
            .args(["-ec", script])
            .current_dir(&self.view)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{script}: {}",
            text(&output.stderr)
        );
        text(&output.stdout)
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        let id = self.process.id().to_string();
        Command::new("kill").args(["-INT", &id]).status().unwrap();
        let ended = self.process.wait().unwrap();
        if !std::thread::panicking() {
            assert!(ended.success(), "mount ended with {ended}");
        }
    }
}
