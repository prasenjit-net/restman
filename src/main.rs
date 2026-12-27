mod app;
mod bootstrap;
mod cli;
mod code;
mod files;
mod format;
mod history;
mod load;
mod model;
mod platform;
mod report;
mod run;
mod runner;
mod search;
mod sender;
mod settings;
mod ui;
mod workspace;

use clap::Parser;
use std::process::ExitCode;

fn main() -> ExitCode {
    let cli = cli::Cli::parse();
    match cli.command {
        Some(cli::Command::Run(args)) => return runner::run(&args),
        Some(cli::Command::Load(args)) => return load::run(*args),
        Some(cli::Command::Licenses) => {
            println!("{}", restman_engine::SANDBOX_LICENSE);
            println!(
                "{}",
                include_str!("../assets/fonts/SchibstedGrotesk-OFL.txt")
            );
            println!("{}", include_str!("../assets/fonts/CommitMono-OFL.txt"));
            return ExitCode::SUCCESS;
        }
        None => {}
    }
    match bootstrap::run(cli.collection) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("restman: {error}");
            #[cfg(target_os = "windows")]
            platform::show_failure(&error.to_string());
            ExitCode::from(2)
        }
    }
}
