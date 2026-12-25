//! Command-line arguments. Option names follow Newman where it has them.
use clap::{Args, Parser, Subcommand};
use std::path::PathBuf;

/// A native API client for Postman collections.
///
/// Without a command, opens the desktop app.
#[derive(Debug, Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
pub(crate) struct Cli {
    /// Postman v2.1 collection to open in the desktop app
    pub(crate) collection: Option<PathBuf>,
    #[command(subcommand)]
    pub(crate) command: Option<Command>,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Send a collection's requests from the command line
    Run(Box<RunArgs>),
}

/// Exits with 0 when every request got a response, 1 when any failed, and 2
/// when the run could not start. An HTTP error status counts as a response.
#[derive(Debug, Args)]
pub(crate) struct RunArgs {
    /// Postman v2.1 collection file
    pub(crate) collection: PathBuf,
    /// Environment file
    #[arg(short, long, value_name = "FILE")]
    pub(crate) environment: Option<PathBuf>,
    /// Globals file
    #[arg(short, long, value_name = "FILE")]
    pub(crate) globals: Option<PathBuf>,
    /// Set an environment variable; repeatable
    #[arg(long, value_name = "KEY=VALUE", value_parser = key_value)]
    pub(crate) env_var: Vec<(String, String)>,
    /// Set a global variable; repeatable
    #[arg(long, value_name = "KEY=VALUE", value_parser = key_value)]
    pub(crate) global_var: Vec<(String, String)>,
    /// Run only this folder or request, by name or id; repeatable
    #[arg(long, value_name = "NAME")]
    pub(crate) folder: Vec<String>,
    /// How many times to run the collection
    #[arg(short = 'n', long, value_name = "N", default_value_t = 1,
          value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..))]
    pub(crate) iteration_count: usize,
    /// Stop at the first failed request
    #[arg(long)]
    pub(crate) bail: bool,
    /// Pause between requests, in milliseconds
    #[arg(long, value_name = "MS", default_value_t = 0)]
    pub(crate) delay_request: u64,
    /// Time limit for each request, in milliseconds
    #[arg(long, value_name = "MS")]
    pub(crate) timeout_request: Option<u64>,
    /// Do not verify TLS certificates
    #[arg(short = 'k', long)]
    pub(crate) insecure: bool,
    /// Return redirect responses instead of following them
    #[arg(long)]
    pub(crate) ignore_redirects: bool,
    /// Where relative file paths in request bodies start [default: current directory]
    #[arg(long, value_name = "DIR")]
    pub(crate) working_dir: Option<PathBuf>,
    /// Also print response bodies
    #[arg(long)]
    pub(crate) verbose: bool,
}

fn key_value(text: &str) -> Result<(String, String), String> {
    match text.split_once('=') {
        Some((key, value)) if !key.is_empty() => Ok((key.into(), value.into())),
        _ => Err("expected KEY=VALUE".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn the_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_path_opens_the_app_and_commands_are_not_paths() {
        let cli = Cli::parse_from(["restman", "a.json"]);
        assert!(cli.command.is_none() && cli.collection == Some("a.json".into()));
        assert!(Cli::parse_from(["restman"]).collection.is_none());
        let cli = Cli::parse_from(["restman", "run", "a.json", "--env-var", "a=b=c", "-n", "2"]);
        let Some(Command::Run(args)) = cli.command else {
            panic!("expected the run command");
        };
        assert_eq!(args.env_var, [("a".to_owned(), "b=c".to_owned())]);
        assert_eq!(args.iteration_count, 2);
        for bad in [
            &["run"][..],
            &["run", "a", "--env-var", "x"],
            &["run", "a", "-n", "0"],
        ] {
            let args = ["restman"].iter().chain(bad);
            assert!(Cli::try_parse_from(args).is_err(), "{bad:?}");
        }
    }
}
