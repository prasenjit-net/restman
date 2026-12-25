mod app;
mod bootstrap;
mod cli;
mod model;
mod platform;
mod runner;
mod ui;

use clap::Parser;
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = cli::Cli::parse();
    if let Some(cli::Command::Run(args)) = cli.command {
        return runner::run(&args);
    }
    match bootstrap::run(cli.collection) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("restman: {error}");
            ExitCode::from(2)
        }
    }
}
