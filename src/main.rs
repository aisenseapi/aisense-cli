//! aisense, the AI SENSE command line: tunnel, the free tools by name, and licenses for the notices of the code it is
//! compiled from.
mod control;
mod forward;
mod headers;
mod keys;
mod local;
mod relay;
mod stop;
mod tools;

use clap::{Args, Parser, Subcommand, ValueEnum};
use std::io::{ErrorKind, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

/// Written by licenses.mjs from the packages in Cargo.lock. `node licenses.mjs --check` fails when it is not theirs.
const LICENSES: &str = include_str!("../vendor/THIRD-PARTY-LICENSES.txt");

const AFTER: &str = "\
Every free AI SENSE tool is a command too. What it takes is written name=value:

  aisense tools hash
  aisense hash_data --help
  aisense hash_data algorithm=sha256 data=hello";

#[derive(Parser)]
#[command(name = "aisense", version, about = "The AI SENSE command line", after_help = AFTER)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Give a service on this machine a temporary public address
    Tunnel(TunnelArgs),
    /// List the free tools, or find one by a word
    Tools {
        /// Words in the name or the description of the tool
        words: Vec<String>,
    },
    /// Print the licenses of the code this program is compiled from
    Licenses,
    #[command(external_subcommand)]
    Tool(Vec<String>),
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum ModeArg {
    Webhook,
    Preview,
}

#[derive(Args)]
pub struct TunnelArgs {
    /// The port of your service on 127.0.0.1, from 1024 to 65535
    port: u16,
    /// The one path that can be called, such as /hooks/demo
    #[arg(long, default_value = "/")]
    path: String,
    /// What the address is for
    #[arg(long, value_enum, default_value_t = ModeArg::Webhook)]
    mode: ModeArg,
    /// Let anyone with the link call the path. Without it a caller needs the visitor key
    #[arg(long)]
    public: bool,
    /// Close after one delivered call
    #[arg(long, conflicts_with = "max_requests")]
    once: bool,
    /// Close after this many calls, from 1 to 10000
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=10000))]
    max_requests: Option<u32>,
    /// How long the tunnel lives, from one minute to 24 hours: 90s, 15m, 2h
    #[arg(long, default_value = "60m", value_parser = parse_ttl)]
    ttl: u32,
    /// Write the visitor key of a private tunnel to this new file
    #[arg(long, value_name = "FILE")]
    visitor_key_file: Option<PathBuf>,
}

impl TunnelArgs {
    fn preview(&self) -> bool {
        self.mode == ModeArg::Preview
    }

    fn requests(&self) -> u32 {
        if self.once { 1 } else { self.max_requests.unwrap_or(1000) }
    }
}

/// 90s, 15m, 2h or plain seconds, inside what the service allows.
fn parse_ttl(text: &str) -> Result<u32, String> {
    let (digits, unit) = match text.char_indices().find(|(_, c)| !c.is_ascii_digit()) {
        Some((at, _)) => text.split_at(at),
        None => (text, "s"),
    };
    let factor = match unit {
        "s" => 1,
        "m" => 60,
        "h" => 3600,
        _ => return Err("use a number with s, m or h, such as 15m".to_string()),
    };
    let seconds = digits.parse::<u32>().ok().and_then(|n| n.checked_mul(factor)).ok_or("use a number with s, m or h, such as 15m")?;
    if (60..=86_400).contains(&seconds) { Ok(seconds) } else { Err("a tunnel lives from one minute to 24 hours".to_string()) }
}

#[tokio::main]
async fn main() -> ExitCode {
    let command = Cli::parse().command;
    // One provider of cryptography for every TLS connection this program makes.
    let _ = rustls::crypto::ring::default_provider().install_default();
    let done = match command {
        Command::Tunnel(args) => {
            #[cfg(all(windows, feature = "lab"))]
            hear_ctrl_c();
            relay::run(args).await
        }
        Command::Tools { words } => tools::list(&words, &place()).await.and_then(say),
        Command::Tool(words) => tools::call(&words, &place()).await.and_then(say),
        Command::Licenses => say(tools::Said { out: LICENSES.into(), ..Default::default() }),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("aisense: {message}");
            ExitCode::FAILURE
        }
    }
}

fn place() -> tools::Place {
    tools::Place {
        ends: control::endpoints(),
        copy: tools::copy_file(),
        folder: PathBuf::new(),
        terminal: std::io::stdout().is_terminal(),
        stdin: || tools::read_some(std::io::stdin().lock()),
    }
}

/// A reader that has seen enough, such as `| head`, is no error. A full disk is one, for then the answer is lost.
fn say(said: tools::Said) -> Result<(), String> {
    let mut out = std::io::stdout().lock();
    let written = out.write_all(&said.out).and_then(|()| out.flush());
    if let Some(note) = said.note {
        eprintln!("{note}");
    }
    match (written, said.wrong) {
        (Err(error), _) if error.kind() != ErrorKind::BrokenPipe => Err(format!("The answer could not be written: {}.", error.kind())),
        (_, Some(wrong)) => Err(wrong),
        _ => Ok(()),
    }
}

/// The test chain alone: what runs the tests may have turned Ctrl+C off for everything it starts, and a program
/// inherits that. A release leaves it as it was, so `start /b` keeps its meaning.
#[cfg(all(windows, feature = "lab"))]
fn hear_ctrl_c() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetConsoleCtrlHandler(handler: Option<unsafe extern "system" fn(u32) -> i32>, add: i32) -> i32;
    }
    // SAFETY: with no handler and 0 the call only turns Ctrl+C on again for this process.
    unsafe { SetConsoleCtrlHandler(None, 0) };
}

#[cfg(test)]
mod tests {
    use super::{parse_ttl, LICENSES};

    #[test]
    fn the_licenses_name_every_package_the_program_asks_for() {
        let manifest = include_str!("../Cargo.toml");
        let asked = manifest.split("[dependencies]").nth(1).unwrap().split("\n[").next().unwrap();
        let names: Vec<&str> = asked.lines().filter_map(|line| line.split_once(" = ")).map(|(name, _)| name).collect();
        assert!(names.contains(&"tokio") && names.len() > 5, "{names:?}");
        for name in names {
            assert!(LICENSES.contains(&format!("\n  {name} ")), "{name}");
        }
    }

    #[test]
    fn a_lifetime_is_read_in_seconds_minutes_and_hours() {
        assert_eq!(parse_ttl("90s"), Ok(90));
        assert_eq!(parse_ttl("15m"), Ok(900));
        assert_eq!(parse_ttl("2h"), Ok(7200));
        assert_eq!(parse_ttl("600"), Ok(600));
        assert_eq!(parse_ttl("24h"), Ok(86_400));
        for bad in ["59s", "25h", "0", "", "m", "1d", "1.5h", "-5m", "99999999999h"] {
            assert!(parse_ttl(bad).is_err(), "{bad}");
        }
    }
}
