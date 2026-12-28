mod attachments;
mod change;
mod cli;
mod commands;
mod confluence;
mod copy;
mod fields;
mod history;
mod http;
mod jira;
mod links;
mod mermaid;
mod pages;
mod parts;
mod save;
mod servers;
mod theme;
mod token;
mod worklog;

use std::fmt::Write as _;
use std::io::{ErrorKind, Write};
use std::process::ExitCode;
use std::slice::from_ref;

use clap::Parser;
use dc_markup::Macros;
use serde::Serialize;
use serde_json::{Value, json};

use cli::{Cli, Grade, Paged, Read, ReadIssue, ReadPage};
use confluence::Names;
use http::{Client, Failure};
use parts::{Long, Output};
use servers::Config;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let writes = matches!(cli.grade, Grade::Write(_));
    match run(cli) {
        Ok(output) => print(&output, writes),
        Err(failure) => {
            eprintln!("error: {}", printable(&failure.message));
            ExitCode::from(failure.code)
        }
    }
}

fn run(cli: Cli) -> Result<Output, Failure> {
    let call = cli.call();
    let config = Config::load().map_err(Failure::refused)?;
    let server = config.select(&call).map_err(Failure::refused)?;
    let connect = || {
        let token = token::load(&config.path, &server, call.product)?;
        Client::new(&server, call.product, token)
    };
    match &cli.grade {
        Grade::Read(command) => {
            read(command, &connect().map_err(Failure::refused)?, server.confluence_macros, call.json)
        }
        Grade::Preview(command) | Grade::Write(command) => commands::run(command, &call, &server, connect),
    }
}

fn read(command: &Read, client: &Client<'_>, macros: &Macros, json: bool) -> Result<Output, Failure> {
    let whole = |text| Ok(Output { text, note: None });
    let choose = |long: &Long, part: &Paged| {
        parts::choose(long, part.part.as_ref()).map_err(|message| Failure::new(Failure::OTHER, message))
    };
    match command {
        Read::Issue(ReadIssue::Show { issue, fields, with_comments, cut, .. }) => {
            let key = jira::key(issue)?;
            let file = cut.save.as_deref().map(save::check).transpose()?;
            let found = jira::show_with_web_links(client, &key, fields)?;
            jira::refuse_unknown(&found, fields)?;
            print_or_json(client, json, &found, || match &file {
                Some(file) => whole(jira::save(client, &found, fields, file, *with_comments)?),
                None => choose(&jira::show_text(client, &found, fields), &cut.parts),
            })
        }
        Read::Issue(ReadIssue::Comment { issue, comment, cut, .. }) => {
            let key = jira::key(issue)?;
            let file = cut.save.as_deref().map(save::check).transpose()?;
            let found = jira::show_comment(client, &key, comment)?;
            print_or_json(client, json, &found, || match &file {
                Some(file) => whole(jira::save_comment(client, &key, &found, file)?),
                None => choose(&jira::comment_text(client, &key, &found)?, &cut.parts),
            })
        }
        Read::Issue(ReadIssue::Attachments { issue, parts, .. }) => {
            let found = jira::attached(client, &jira::key(issue)?)?;
            print_or_json(client, json, &jira::by_age(&found), || {
                choose(&jira::attachments_text(client, &found), parts)
            })
        }
        Read::Issue(ReadIssue::Attachment { issue, name, save, .. }) => {
            let key = jira::key(issue)?;
            let file = save::check_original(save)?;
            whole(jira::save_attachment(client, &key, name, &file)?)
        }
        Read::Issue(ReadIssue::History { issue, parts, .. }) => {
            let found = history::get(client, &jira::key(issue)?)?;
            print_or_json(client, json, &found, || choose(&history::show(client, &found), parts))
        }
        Read::Issue(ReadIssue::Worklog { issue, parts, .. }) => {
            let key = jira::key(issue)?;
            let found = worklog::get(client, &key)?;
            print_or_json(client, json, &found, || choose(&worklog::show(client, &key, &found)?, parts))
        }
        Read::Issue(ReadIssue::Search { query, fields, paging, .. }) => {
            let columns = jira::columns(client, fields)?;
            let found = jira::search(client, query, paging.limit, &columns)?;
            print_or_json(client, json, &found, || whole(jira::search_text(client, &found, paging.limit, &columns)))
        }
        Read::Issue(ReadIssue::Fields { project, kind, .. }) => {
            let found = jira::new_fields(client, project, kind)?;
            print_or_json(client, json, &found, || whole(jira::new_fields_text(client, project, kind, &found)))
        }
        Read::Page(ReadPage::Show { page, version, cut, .. }) => {
            let page = confluence::page(page, client.base)?;
            let file = cut.save.as_deref().map(save::check).transpose()?;
            let found = match version {
                Some(number) => confluence::show_version(client, &page, *number)?,
                None => confluence::show(client, &page)?,
            };
            let names = Names::new(client, from_ref(&found));
            print_or_json(client, json, &found, || match &file {
                Some(file) => whole(confluence::save(client, &found, file, macros, &names)?),
                None => choose(&confluence::show_text(client, &found, macros, &names), &cut.parts),
            })
        }
        Read::Page(ReadPage::History { page, parts, .. }) => {
            let page = confluence::page(page, client.base)?;
            let (page, found) = confluence::history(client, &page)?;
            print_or_json(client, json, &found, || choose(&confluence::history_text(client, &page, &found), parts))
        }
        Read::Page(ReadPage::Attachments { page, parts, .. }) => {
            let page = confluence::page(page, client.base)?;
            let (page, found) = confluence::attachments(client, &page)?;
            print_or_json(client, json, &found, || choose(&confluence::attachments_text(client, &page, &found), parts))
        }
        Read::Page(ReadPage::Attachment { page, name, save, .. }) => {
            let page = confluence::page(page, client.base)?;
            let file = save::check_original(save)?;
            whole(confluence::save_attachment(client, &page, name, &file)?)
        }
        Read::Page(ReadPage::Comments { page, parts, .. }) => {
            let page = confluence::page(page, client.base)?;
            let (page, found) = confluence::comments(client, &page)?;
            let names = Names::new(client, &found);
            print_or_json(client, json, &found, || {
                choose(&confluence::comments_text(client, &page, &found, macros, &names), parts)
            })
        }
        Read::Page(ReadPage::Comment { page, comment, cut, .. }) => {
            let page = confluence::page(page, client.base)?;
            let file = cut.save.as_deref().map(save::check).transpose()?;
            let found = confluence::show_comment(client, &page, comment)?;
            let names = Names::new(client, from_ref(&found));
            print_or_json(client, json, &found, || match &file {
                Some(file) => whole(confluence::save_comment(client, &found, file, macros, &names)?),
                None => choose(&confluence::comment_text(client, &found, macros, &names), &cut.parts),
            })
        }
        Read::Page(ReadPage::Search { query, paging, .. }) => {
            let found = confluence::search(client, query, paging.limit)?;
            print_or_json(client, json, &found, || whole(confluence::search_text(client, &found, paging.limit)))
        }
    }
}

/// The `response` of the server as JSON, or else what `text` gives. That is not asked for without need: it can send
/// requests of its own.
fn print_or_json(
    client: &Client<'_>,
    json: bool,
    response: &impl Serialize,
    text: impl FnOnce() -> Result<Output, Failure>,
) -> Result<Output, Failure> {
    if !json {
        return text();
    }
    let text = json_line(&json!({"server": client.server, "response": response}));
    Ok(Output { text, note: None })
}

/// The first line of a search: how much is shown, and of how much. `most` is the limit that the server used, which can
/// be below `limit`.
fn count(shown: usize, total: &Value, limit: u32, most: &Value, what: &str, server: &str) -> String {
    let total = total.as_u64().unwrap_or(shown as u64);
    let plural = if total == 1 { "" } else { "s" };
    if shown as u64 >= total {
        return format!("{total} {what}{plural} on server {server}\n");
    }
    let advice = match most.as_u64() {
        Some(most) if most < u64::from(limit) => "the server returns no more at once, so narrow the query",
        _ => "raise --limit or narrow the query",
    };
    format!("{shown} of {total} {what}{plural} on server {server}; {advice} for the rest\n")
}

/// Names a body that was read, so that a change can ask for this one and no other.
fn body_hash(body: &str) -> String {
    format!("{:016x}", dc_markup::hash(body.as_bytes()))
}

/// `text` without the control characters that command a terminal. Other users wrote much of it.
fn printable(text: &str) -> String {
    text.replace(|c: char| c.is_control() && !matches!(c, '\n' | '\t'), " ")
}

/// JSON leaves U+007F to U+009F as they are, and they can only be in its strings.
fn json_line(value: &Value) -> String {
    let mut out = String::new();
    for c in value.to_string().chars() {
        let _ = if c.is_control() { write!(out, "\\u{:04x}", u32::from(c)) } else { out.write_char(c) };
    }
    out + "\n"
}

/// `changed` says that `output` is of a change that the server has made.
fn print(output: &Output, changed: bool) -> ExitCode {
    if let Some(note) = &output.note {
        eprintln!("{note}");
    }
    let text = printable(&output.text);
    match std::io::stdout().write_all(text.as_bytes()) {
        // The reader has what it wanted, as with `| head`.
        Err(e) if e.kind() != ErrorKind::BrokenPipe => {
            let made = format!("; the change was made, so do not send it again:\n{}", text.trim_end());
            eprintln!("error: cannot write the result: {e}{}", if changed { &made } else { "" });
            ExitCode::FAILURE
        }
        _ => ExitCode::SUCCESS,
    }
}
