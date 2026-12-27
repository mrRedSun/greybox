//! Command line of greybox.

mod advice;
mod check;
mod content;
mod desktop;
mod faults;
mod guide;
mod init;
mod login;
mod names;
mod out;
mod places;
mod project;
mod run;
mod session;
mod state;
mod tree;
mod verify;
mod view;
mod walls;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::out::{Tone, tell};
use crate::places::Extent;
use crate::project::{Draft, Project};

#[derive(Debug, Parser)]
#[command(
    name = "greybox",
    version,
    about,
    max_term_width = 100,
    styles = out::HELP,
    after_help = "Procedure: init, fill in .greybox/config.toml, check, run, verify.\n\
                  Start with `greybox guide`."
)]
struct Cli {
    /// Directory in the repository to work on
    #[arg(short = 'C', long, global = true, default_value = ".", value_name = "DIR")]
    root: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create .greybox/config.toml and install the skill for agents
    Init,
    /// Prove that every file and name translates there and back
    Check {
        /// List every place, however many there are
        #[arg(long)]
        all: bool,
    },
    /// Run an agent, or any command, isolated in the translated view
    Run {
        /// Which sandbox of this checkout to use
        #[arg(long, default_value = "default")]
        name: String,
        /// The command and its arguments; names in them are translated
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
    },
    /// Report on a run: changes, names that did not translate, leaks
    Verify {
        /// Which sandbox of this checkout to look at
        #[arg(long, default_value = "default")]
        name: String,
        /// List every place, however many there are
        #[arg(long)]
        all: bool,
    },
    /// Delete a sandbox's own files: home, dependencies, build output
    Clean {
        /// Which sandbox of this checkout to delete
        #[arg(long, default_value = "default")]
        name: String,
    },
    /// Read the manual, written for agents
    Guide {
        /// Chapter
        topic: Option<guide::Topic>,
        /// Print every chapter
        #[arg(long, conflicts_with = "topic")]
        all: bool,
    },
    /// Mount the translated view as a folder, without isolation, until Ctrl-C
    Mount {
        /// An existing empty directory outside the repository
        target: Option<PathBuf>,
        /// Which sandbox of this checkout to use
        #[arg(long, default_value = "default")]
        name: String,
    },
}

fn execute(cli: &Cli) -> Result<ExitCode> {
    match &cli.command {
        Command::Init => init::init(&cli.root)?,
        Command::Check { all } => {
            let extent = Extent::from(*all);
            let project = match Project::draft(&cli.root)? {
                Draft::Ready(project) => project,
                Draft::Faulty(faulty) => {
                    check::print_faults(&faulty, extent)?;
                    return Ok(ExitCode::from(2));
                }
            };
            let report = check::check(&project)?;
            check::print(&project, &report, extent)?;
            if !report.findings.is_empty() {
                return Ok(ExitCode::from(1));
            }
        }
        Command::Run { name, command } => {
            return Ok(ExitCode::from(run::run(&cli.root, name, command)?));
        }
        Command::Verify { name, all } => {
            if verify::verify(&cli.root, name, Extent::from(*all))? {
                return Ok(ExitCode::from(1));
            }
        }
        Command::Clean { name } => verify::clean(&cli.root, name)?,
        Command::Guide { topic, all } => guide::print(*topic, *all),
        Command::Mount { target, name } => {
            session::mount_until_stopped(&cli.root, name, target.as_deref())?;
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match execute(&Cli::parse()) {
        Ok(code) => code,
        Err(error) => {
            tell(Tone::Bad, format_args!("{error:#}"));
            ExitCode::from(2)
        }
    }
}
