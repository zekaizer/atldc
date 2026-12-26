mod cli;
mod servers;

use std::process::ExitCode;

use clap::Parser;

use cli::Cli;
use servers::Config;

fn main() -> ExitCode {
    let call = Cli::parse().call();
    let config = match Config::load() {
        Ok(config) => config,
        Err(error) => return refuse(&error),
    };
    match config.select(&call) {
        Ok(server) => {
            eprintln!("error: this command is not implemented yet (server {}, {})", server.name, server.base);
            ExitCode::FAILURE
        }
        Err(error) => refuse(&error),
    }
}

/// Exit code 2, as clap uses for a call it rejects: nothing was sent.
fn refuse(error: &str) -> ExitCode {
    eprintln!("error: {error}");
    ExitCode::from(2)
}
