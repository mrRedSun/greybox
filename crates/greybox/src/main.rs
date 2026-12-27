//! Command line of greybox.

mod check;
mod content;
mod desktop;
mod init;
mod login;
mod names;
mod out;
mod project;
mod run;
mod session;
mod state;
mod tree;
mod view;
mod walls;

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::out::tell;
use crate::project::Project;

#[derive(Debug, Parser)]
#[command(name = "greybox", version, about, max_term_width = 100)]
struct Cli {
    /// Directory in the repository to work on
    #[arg(
        short = 'C',
        long,
        global = true,
        default_value = ".",
        value_name = "DIR"
    )]
    root: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create .greybox/config.toml and install the skill for agents
    Init,
    /// Prove that every file and name translates there and back
    Check,
    /// Run an agent, or any command, isolated in the translated view
    Run {
        /// Which sandbox of this checkout to use
        #[arg(long, default_value = "default")]
        name: String,
        /// The command and its arguments; names in them are translated
        #[arg(required = true, trailing_var_arg = true, allow_hyphen_values = true)]
        command: Vec<String>,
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
        Command::Check => {
            let project = Project::load(&cli.root)?;
            let report = check::check(&project)?;
            check::print(&project, &report);
            if !report.findings.is_empty() {
                return Ok(ExitCode::from(1));
            }
        }
        Command::Run { name, command } => {
            return Ok(ExitCode::from(run::run(&cli.root, name, command)?));
        }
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
            tell(format_args!("{error:#}"));
            ExitCode::from(2)
        }
    }
}
