//! Command-line arguments. Option names follow Newman where it has them.
use crate::load::{
    Limit,
    values::{MOST_USERS, Pause, Rate, duration, pause, percent, rate, stage},
};
use clap::{Args, Parser, Subcommand};
use restman_engine::Stage;
use std::{path::PathBuf, time::Duration};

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
    /// Send a collection's requests as many users at once
    Load(Box<LoadArgs>),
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
    #[command(flatten)]
    pub(crate) source: SourceArgs,
    /// How many times to run the collection [default: once, or once per data row]
    #[arg(short = 'n', long, value_name = "N", value_parser = count())]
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
    /// Time limit for each request, in milliseconds
    #[arg(long, value_name = "MS")]
    pub(crate) timeout_request: Option<u64>,
    #[command(flatten)]
    pub(crate) network: NetworkArgs,
    /// Also print response bodies
    #[arg(long)]
    pub(crate) verbose: bool,
}

/// What to send, and with which variables.
#[derive(Debug, Args)]
pub(crate) struct SourceArgs {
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
    /// Run only this folder or request, by name, by path such as "Users / Log in",
    /// or by id; repeatable
    #[arg(long, value_name = "NAME")]
    pub(crate) folder: Vec<String>,
    /// Data file (JSON or CSV) with variables for each iteration
    #[arg(short = 'd', long, value_name = "FILE")]
    pub(crate) iteration_data: Option<PathBuf>,
    /// Pause between requests, in milliseconds
    #[arg(long, value_name = "MS", default_value_t = 0)]
    pub(crate) delay_request: u64,
    /// Time limit for each script, in milliseconds; 0 for none
    #[arg(long, value_name = "MS", default_value_t = 60_000)]
    pub(crate) timeout_script: u64,
    /// Where relative file paths in request bodies start [default: current directory]
    #[arg(long, value_name = "DIR")]
    pub(crate) working_dir: Option<PathBuf>,
}

/// How to connect.
#[derive(Debug, Args)]
pub(crate) struct NetworkArgs {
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
}

/// Any response counts as passed, whatever its status. A request fails if there
/// is no response, or if a test or an error in its post-response scripts says
/// so. Response times are HTTP only: scripts and opening connections do not
/// count.
///
/// Exits with 0 when the test passed, 1 when a request failed or, if there are
/// any, a limit was broken, and 2 when the test could not start.
#[derive(Debug, Args)]
#[command(after_help = LOAD_HELP)]
pub(crate) struct LoadArgs {
    /// Postman v2.1 collection file
    pub(crate) collection: Option<PathBuf>,
    /// YAML file with any of these options, by their long names; those given
    /// here win
    #[arg(short, long, value_name = "FILE")]
    pub(crate) config: Option<PathBuf>,

    /// Users at once, up to 1000; with a rate, the most there may be [default
    /// with --rate: 100]
    #[arg(short, long, value_name = "N", default_value_t = 10, help_heading = LOAD,
          default_value_if("rate", clap::builder::ArgPredicate::IsPresent, "100"),
          value_parser = clap::value_parser!(u32).range(1..=MOST_USERS as i64))]
    pub(crate) users: u32,
    /// How long the test takes, ramps included, such as 45s or 1h30m [default:
    /// 30s without a number of iterations]
    #[arg(long, value_name = "TIME", value_parser = duration, help_heading = LOAD)]
    pub(crate) duration: Option<Duration>,
    /// How many times to go through the collection, all users together
    #[arg(short = 'n', long, value_name = "N", value_parser = count(), help_heading = LOAD)]
    pub(crate) iteration_count: Option<usize>,
    /// How many times each user goes through the collection
    #[arg(long, value_name = "N", value_parser = count(), help_heading = LOAD)]
    pub(crate) iterations_per_user: Option<usize>,
    /// Time until all users have started
    #[arg(long, value_name = "TIME", value_parser = duration, default_value = "0s", help_heading = LOAD)]
    pub(crate) ramp_up: Duration,
    /// Time in which the users leave at the end
    #[arg(long, value_name = "TIME", value_parser = duration, default_value = "0s", help_heading = LOAD,
          requires = "duration")]
    pub(crate) ramp_down: Duration,
    /// Change to this many users within this time; repeatable, and instead of
    /// users, duration and ramps
    #[arg(long, value_name = "TIME:USERS", value_parser = stage, help_heading = LOAD,
          conflicts_with_all = ["users", "duration", "ramp_up", "ramp_down"])]
    pub(crate) stage: Vec<Stage>,
    /// Start this many iterations a second, such as 200/s or 90/m and up to
    /// 1000/s, however slow the server is; ramps then change the rate
    #[arg(long, value_name = "RATE", value_parser = rate, help_heading = LOAD,
          conflicts_with_all = ["stage", "iterations_per_user", "delay_iteration"])]
    pub(crate) rate: Option<Rate>,
    /// Pause of a user between iterations; 1s-5s picks a random one each time
    #[arg(long, value_name = "TIME", value_parser = pause, default_value = "0s", help_heading = LOAD)]
    pub(crate) delay_iteration: Pause,
    /// How long requests may take to finish after the end
    #[arg(long, value_name = "TIME", value_parser = duration, default_value = "10s", help_heading = LOAD)]
    pub(crate) grace: Duration,

    /// Run this folder or request once before the test, and start every
    /// iteration with the variables and cookies it leaves behind
    #[arg(long, value_name = "NAME", help_heading = STATE)]
    pub(crate) setup: Option<String>,
    /// How long a user keeps variables and cookies
    #[arg(long, value_enum, default_value = "iteration", help_heading = STATE)]
    pub(crate) keep: KeepArg,
    /// How to choose the row of the data file for each iteration
    #[arg(long, value_enum, default_value = "sequential", help_heading = STATE)]
    pub(crate) data_order: DataOrder,
    /// Open a new connection for each request
    #[arg(long, help_heading = STATE)]
    pub(crate) no_connection_reuse: bool,

    /// The test fails if this is true, such as "p95>500ms", "failed>1%" or
    /// "p99[Log in]>2s"; repeatable
    #[arg(long, value_name = "LIMIT", help_heading = RESULT)]
    pub(crate) fail_if: Vec<Limit>,
    /// The same, but also end the test early when this has been true for 5
    /// seconds, counting everything so far; repeatable
    #[arg(long, value_name = "LIMIT", help_heading = RESULT)]
    pub(crate) abort_if: Vec<Limit>,
    /// Write the result to this JSON file
    #[arg(long, value_name = "FILE", help_heading = RESULT)]
    pub(crate) report: Option<PathBuf>,
    /// Write the result to this web page, to read or to send to others
    #[arg(long, value_name = "FILE", help_heading = RESULT)]
    pub(crate) html: Option<PathBuf>,
    /// Which percentiles of the response time to show, separated by commas
    #[arg(long, value_name = "LIST", value_delimiter = ',', default_value = "50,90,95,99",
          value_parser = percent, help_heading = RESULT)]
    pub(crate) percentiles: Vec<f64>,
    /// Put the beginning of failed responses in the report
    #[arg(long, help_heading = RESULT)]
    pub(crate) failure_details: bool,
    /// What to print while the test runs
    #[arg(long, value_enum, default_value = "auto", help_heading = RESULT)]
    pub(crate) progress: ProgressArg,
    /// Check everything and show the settings, but send nothing
    #[arg(long, help_heading = RESULT)]
    pub(crate) dry_run: bool,

    #[command(flatten, next_help_heading = "Requests")]
    pub(crate) source: SourceArgs,
    /// Time limit for each request, in milliseconds; 0 for none
    #[arg(
        long,
        value_name = "MS",
        default_value_t = 30_000,
        help_heading = "Requests"
    )]
    pub(crate) timeout_request: u64,
    /// How many script engines to use [default: one for most CPU cores]; more
    /// can help if scripts wait for pm.sendRequest
    #[arg(long, value_name = "N", value_parser = count(), help_heading = "Requests")]
    pub(crate) script_engines: Option<usize>,
    #[command(flatten, next_help_heading = "Connections")]
    pub(crate) network: NetworkArgs,

    /// Take settings and commands from standard input, as the app does
    #[arg(long, hide = true)]
    pub(crate) controlled: bool,
}

const LOAD: &str = "Load";
const STATE: &str = "Variables and connections";
const RESULT: &str = "Result";
const LOAD_HELP: &str = "\
Limits:
  avg, max, p95 and other percentiles take a time, failed and no-response a
  number or a percentage, and rate a number of requests per second. Without
  --fail-if, no request may fail.

Example of a configuration file:
  collection: shop.json
  env-var:
    key: ${SHOP_KEY}     # from the environment variables of the process
  stage:
    - 1m: 50
    - 5m: 50
  fail-if:
    - p95>500ms";

fn count() -> impl clap::builder::TypedValueParser<Value = usize> {
    clap::builder::RangedU64ValueParser::<usize>::new().range(1..)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum KeepArg {
    /// Every iteration starts afresh
    Iteration,
    /// From one iteration to the next; never shared with other users
    User,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum DataOrder {
    /// One after another, and again from the start
    Sequential,
    Random,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum ProgressArg {
    /// A live line in a terminal, otherwise lines
    Auto,
    /// A line every 10 seconds
    Lines,
    /// One JSON object per line, every second
    Json,
    /// Only the result
    None,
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
        assert_eq!(args.source.env_var, [("a".to_owned(), "b=c".to_owned())]);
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
