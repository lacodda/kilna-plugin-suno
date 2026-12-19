//! kilna-plugin-suno: makes a kilna song's takes in Suno.
//!
//! An executable named `kilna-plugin-*`, run once per call. `--manifest` says
//! what it offers; `run` reads one call from stdin and answers on stdout. It
//! talks to Suno's official MCP server on the person's own account: a song's
//! style and lyrics go out, the songs come back as takes to choose from, and
//! the kept one is downloaded. The sign-in lives in the folder kilna hands the
//! plugin, never in a space.

mod auth;
mod browser;
mod mcp;
mod order;
mod protocol;
mod songs;
mod web;
mod words;

use std::io::Read;
use std::process::ExitCode;

use protocol::{Invocation, Outcome};

fn main() -> ExitCode {
    match std::env::args().nth(1).as_deref() {
        Some("--manifest") => {
            println!("{}", protocol::manifest());
            ExitCode::SUCCESS
        }
        Some("run") => match serde_json::to_string(&run()) {
            Ok(line) => {
                println!("{line}");
                ExitCode::SUCCESS
            }
            Err(cause) => {
                eprintln!("could not write the outcome: {cause}");
                ExitCode::FAILURE
            }
        },
        Some("--version") => {
            println!("kilna-plugin-suno {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "kilna-plugin-suno is run by kilna: `--manifest`, or `run` with a call on stdin."
            );
            ExitCode::FAILURE
        }
    }
}

fn run() -> Outcome {
    let mut input = String::new();
    if let Err(cause) = std::io::stdin().read_to_string(&mut input) {
        return Outcome::failed(format!("could not read the call: {cause}"));
    }
    let call: Invocation = match serde_json::from_str(&input) {
        Ok(call) => call,
        Err(cause) => {
            return Outcome::failed(format!("the call is not one kilna makes: {cause}"));
        }
    };
    let mut web = web::Web::new();
    let mut world = songs::World {
        transport: &mut web,
        pause: &std::thread::sleep,
        open: &browser::open,
        tell: &protocol::progress,
        now: jiff::Timestamp::now().as_second(),
    };
    songs::run(&call, &mut world)
}
