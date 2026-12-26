mod cli;
mod servers;
mod token;

use std::process::ExitCode;

use clap::Parser;

use cli::Cli;
use servers::{Call, Config};

fn main() -> ExitCode {
    let call = Cli::parse().call();
    match run(&call) {
        Ok(()) => ExitCode::FAILURE,
        Err(error) => refuse(&error),
    }
}

fn run(call: &Call) -> Result<(), String> {
    let config = Config::load()?;
    let server = config.select(call)?;
    if call.sends {
        token::load(&config.path, &server, call.product)?;
    }
    eprintln!("error: this command is not implemented yet (server {}, {})", server.name, server.base);
    Ok(())
}

/// Exit code 2, as clap uses for a call it rejects: nothing was sent.
fn refuse(error: &str) -> ExitCode {
    eprintln!("error: {error}");
    ExitCode::from(2)
}
