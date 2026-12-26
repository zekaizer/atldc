mod cli;
mod confluence;
mod http;
mod jira;
mod servers;
mod storage;
mod token;

use std::io::{ErrorKind, Write};
use std::process::ExitCode;

use clap::Parser;
use serde_json::{Value, json};

use cli::{Cli, Grade, Read, ReadIssue, ReadPage};
use http::{Client, Failure};
use servers::Config;

/// As clap uses for a call it rejects: nothing was sent.
const REFUSED: u8 = 2;

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(text) => print(&text),
        Err(failure) => {
            eprintln!("error: {}", failure.message);
            ExitCode::from(failure.code)
        }
    }
}

fn run(cli: Cli) -> Result<String, Failure> {
    let refused = |message| Failure::new(REFUSED, message);
    let call = cli.call();
    let config = Config::load().map_err(refused)?;
    let server = config.select(&call).map_err(refused)?;
    let token =
        if call.sends { Some(token::load(&config.path, &server, call.product).map_err(refused)?) } else { None };
    let (Grade::Read(read), Some(token)) = (cli.grade, token) else {
        let message = format!("this command is not implemented yet (server {}, {})", server.name, server.base);
        return Err(Failure::new(Failure::OTHER, message));
    };

    let client = Client::new(&server, call.product, token).map_err(refused)?;
    let (response, text): (Value, fn(&Client<'_>, &Value) -> String) = match &read {
        Read::Issue(ReadIssue::Show { issue, .. }) => {
            (jira::show(&client, &jira::key(issue).map_err(refused)?)?, jira::show_text)
        }
        Read::Issue(ReadIssue::Search { query, paging, .. }) => {
            (jira::search(&client, query, paging.limit)?, jira::search_text)
        }
        Read::Page(ReadPage::Show { page, .. }) => {
            (confluence::show(&client, &confluence::page(page, server.base).map_err(refused)?)?, confluence::show_text)
        }
        Read::Page(ReadPage::Search { query, paging, .. }) => {
            (confluence::search(&client, query, paging.limit)?, confluence::search_text)
        }
    };
    if call.json {
        return Ok(format!("{}\n", json!({"server": server.name, "response": response})));
    }
    Ok(text(&client, &response))
}

/// The first line of a search: how much is shown, and of how much.
fn count(shown: usize, total: &Value, what: &str, server: &str) -> String {
    let total = total.as_u64().unwrap_or(shown as u64);
    let plural = if total == 1 { "" } else { "s" };
    if shown as u64 >= total {
        return format!("{total} {what}{plural} on server {server}\n");
    }
    format!("{shown} of {total} {what}{plural} on server {server}; raise --limit or narrow the query for the rest\n")
}

fn print(text: &str) -> ExitCode {
    match std::io::stdout().write_all(text.as_bytes()) {
        // The reader has what it wanted, as with `| head`.
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            eprintln!("error: cannot write the result: {e}");
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}
