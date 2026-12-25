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
    /// Run a collection from the command line
    Run(Box<RunArgs>),
    /// Show the licenses of the bundled script sandbox and fonts
    Licenses,
}

/// Exits with 0 when everything passed, 1 when a request, test or script
/// failed, and 2 when the run could not start. An HTTP error status is not a
/// failure by itself; test for it in a script.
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
    /// Data file (JSON or CSV) with variables for each iteration
    #[arg(short = 'd', long, value_name = "FILE")]
    pub(crate) iteration_data: Option<PathBuf>,
    /// How many times to run the collection [default: once, or once per data row]
    #[arg(short = 'n', long, value_name = "N",
          value_parser = clap::builder::RangedU64ValueParser::<usize>::new().range(1..))]
    pub(crate) iteration_count: Option<usize>,
    /// What to report, separated by commas
    #[arg(short, long, value_enum, value_delimiter = ',', default_value = "cli")]
    pub(crate) reporters: Vec<Reporter>,
    /// File for the JSON report
    #[arg(long, value_name = "FILE", default_value = "restman-report.json")]
    pub(crate) reporter_json_export: PathBuf,
    /// File for the JUnit report
    #[arg(long, value_name = "FILE", default_value = "restman-report.xml")]
    pub(crate) reporter_junit_export: PathBuf,
    /// Save the environment as the run left it
    #[arg(long, value_name = "FILE")]
    pub(crate) export_environment: Option<PathBuf>,
    /// Save the globals as the run left them
    #[arg(long, value_name = "FILE")]
    pub(crate) export_globals: Option<PathBuf>,
    /// Stop after the first request with a failure
    #[arg(long)]
    pub(crate) bail: bool,
    /// Pause between requests, in milliseconds
    #[arg(long, value_name = "MS", default_value_t = 0)]
    pub(crate) delay_request: u64,
    /// Time limit for each request, in milliseconds
    #[arg(long, value_name = "MS")]
    pub(crate) timeout_request: Option<u64>,
    /// Time limit for each script, in milliseconds; 0 for none
    #[arg(long, value_name = "MS", default_value_t = 60_000)]
    pub(crate) timeout_script: u64,
    /// Do not verify TLS certificates
    #[arg(short = 'k', long)]
    pub(crate) insecure: bool,
    /// Client certificate to show to every host, in PEM format
    #[arg(long, value_name = "FILE")]
    pub(crate) ssl_client_cert: Option<PathBuf>,
    /// Private key of the client certificate, if it is in another file
    #[arg(long, value_name = "FILE", requires = "ssl_client_cert")]
    pub(crate) ssl_client_key: Option<PathBuf>,
    /// Passphrase of the private key
    #[arg(long, value_name = "TEXT", requires = "ssl_client_cert")]
    pub(crate) ssl_client_passphrase: Option<String>,
    /// JSON file saying which client certificate to show to which hosts
    #[arg(long, value_name = "FILE")]
    pub(crate) ssl_client_cert_list: Option<PathBuf>,
    /// PEM file with more certificate authorities to trust
    #[arg(long, value_name = "FILE")]
    pub(crate) ssl_extra_ca_certs: Option<PathBuf>,
    /// Proxy for all requests [default: HTTP_PROXY and HTTPS_PROXY]
    #[arg(long, value_name = "URL")]
    pub(crate) proxy: Option<String>,
    /// HTTP version for requests that do not set one
    #[arg(long, value_enum, value_name = "VERSION", default_value = "1.1")]
    pub(crate) http_version: Version,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Version {
    #[value(name = "1.1")]
    Http1,
    /// HTTP/2 where the server offers it
    Auto,
    /// HTTP/2 only
    #[value(name = "2")]
    Http2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Reporter {
    /// Progress and results in the terminal
    Cli,
    /// A JSON file laid out like Newman's
    Json,
    /// A JUnit XML file for CI systems
    Junit,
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
        assert_eq!(args.iteration_count, Some(2));
        assert_eq!(args.reporters, [Reporter::Cli]);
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
