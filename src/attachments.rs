//! Files that are attached to an issue or a page as they are.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use dc_markup::Image;
use serde_json::Value;
use unicode_normalization::UnicodeNormalization;

use crate::change::{Steps, UNCHANGED};
use crate::confluence::{self, Page};
use crate::http::{Client, Failure, Request, below};
use crate::jira;

/// The servers choose the kind of such a file by its name.
pub const ANY_TYPE: &str = "application/octet-stream";

/// Whether a server gives an attached file this name, and no part of it. Jira ends a name at `";` and drops the spaces
/// around it. So does Confluence, which also drops what is before a `/` and decodes a word as in the header of a mail.
pub fn is_kept(name: &str) -> bool {
    !name.is_empty()
        && !name.contains(|c: char| c.is_control() || matches!(c, '"' | '/'))
        && name.trim_matches(' ') == name
        && !name.split(' ').any(is_encoded)
}

/// Whether `word` starts as `=?UTF-8?B?67O06rOg?=` does, with a charset, an encoding and a text.
fn is_encoded(word: &str) -> bool {
    let mut parts = word.strip_prefix("=?").into_iter().flat_map(|rest| rest.splitn(3, '?'));
    parts.nth(2).is_some_and(|text| text.contains("?="))
}

/// `name` in the one form that all its forms have in common. An `é` can be one character, or two as in the names from macOS,
/// and nobody sees which.
pub fn composed(name: &str) -> String {
    name.nfc().collect()
}

/// Reads the files, each under the name that it has without its folder.
pub fn read(paths: &[PathBuf]) -> Result<Vec<Image>, Failure> {
    paths.iter().map(|path| read_one(path)).collect()
}

fn read_one(path: &Path) -> Result<Image, Failure> {
    let unread = |e| Failure::refused(format!("cannot read {path:?}: {e}; {UNCHANGED}"));
    // A pipe has no name for the server, and a device no end.
    if !path.metadata().map_err(unread)?.is_file() {
        return Err(Failure::refused(format!("{path:?} is no file; {UNCHANGED}")));
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()).filter(|name| is_kept(name)) else {
        return Err(Failure::refused(format!(
            "a server may change the name of {path:?}; rename it, without quotes, control characters, spaces at its ends \
             and words such as =?UTF-8?B?YQ==?=, and in UTF-8; {UNCHANGED}"
        )));
    };
    Ok(Image { name: name.to_owned(), media_type: ANY_TYPE.into(), content: fs::read(path).map_err(unread)? })
}

/// Attaches the files to the issue `key`.
pub fn to_issue(client: &Client<'_>, key: &str, files: Vec<Image>) -> Result<Steps, Failure> {
    let rules = client.get(&["rest", "api", "2", "attachment", "meta"], &[], "enabled")?;
    if rules["enabled"] == false {
        return Err(Failure::refused(format!("server {} takes no attachments; {UNCHANGED}", client.server)));
    }
    // Jira answers a file above this with a 404, or not at all.
    let most = rules["uploadLimit"].as_u64().unwrap_or(u64::MAX);
    let large = files.iter().filter(|file| file.content.len() as u64 > most);
    let large: Vec<_> = large.map(|file| format!("{} has {}", file.name, file.content.len())).collect();
    if !large.is_empty() {
        let (server, large) = (client.server, large.join(", "));
        return Err(Failure::refused(format!(
            "server {server} takes no file of more than {most} bytes: {large}; {UNCHANGED}"
        )));
    }
    let issue = jira::attached(client, key)?;
    let step = |file: Image| {
        let name = composed(&file.name);
        let has_name = |known: &&&Value| known["filename"].as_str().is_some_and(|known| composed(known) == name);
        let note = match jira::by_age(&issue).iter().filter(has_name).count() {
            0 => String::new(),
            1 => ", beside 1 other with this name".to_owned(),
            others => format!(", beside {others} others with this name"),
        };
        let line = format!("Attachment {}: - -> {} bytes{note}\n", file.name, file.content.len());
        (line, Request::attach(jira::attachments_url(client.base, key), file))
    };
    let steps = files.into_iter().map(step).collect();
    Ok(Steps { name: jira::name(&issue), url: client.url(&["browse", key]), steps })
}

/// Attaches the files to the page. With `new_version` a file that it has under the same name gets another version.
pub fn to_page(client: &Client<'_>, page: &Page, files: Vec<Image>, new_version: bool) -> Result<Steps, Failure> {
    let mut names = HashSet::new();
    // Confluence finds a name in any case.
    if let Some(twice) = files.iter().find(|file| !names.insert(composed(&file.name).to_lowercase())) {
        let name = &twice.name;
        return Err(Failure::refused(format!("two of the files have the name {name}; {UNCHANGED}")));
    }
    let (id, name) = confluence::named(client, page)?;
    let (mut steps, mut taken) = (Vec::new(), Vec::new());
    for mut file in files {
        let url = confluence::attachments_url(client.base, &id);
        let Some(old) = confluence::attachment(client, &id, &file.name)? else {
            let line = format!("Attachment {}: - -> {} bytes\n", file.name, file.content.len());
            steps.push((line, Request::attach(url, file)));
            continue;
        };
        let known = jira::text(&old["title"]);
        if !new_version {
            taken.push(known);
            continue;
        }
        let title = old["title"].as_str().unwrap_or_default();
        if composed(title) != composed(&file.name) {
            let given = &file.name;
            return Err(Failure::refused(format!(
                "{name} has {given} already, but the name is {known} there; rename the file; {UNCHANGED}"
            )));
        }
        // With another form, Confluence would rename what the page shows by this one.
        title.clone_into(&mut file.name);
        let number = old["version"]["number"].as_u64().unwrap_or_default();
        let (before, now) = (&old["extensions"]["fileSize"], file.content.len());
        let line =
            format!("Attachment {known}: {before} bytes, version {number} -> {now} bytes, version {}\n", number + 1);
        steps.push((line, Request::attach(below(&url, &[&jira::text(&old["id"]), "data"]), file)));
    }
    if !taken.is_empty() {
        return Err(Failure::refused(format!(
            "{name} has {} already; --new-version replaces such a file and keeps the old one as an earlier version; \
             {UNCHANGED}",
            taken.join(" and ")
        )));
    }
    Ok(Steps { name, url: confluence::page_link(client, &id), steps })
}

/// Deletes the attachment `wanted`, which is a name or an id, of the issue `key`.
pub fn delete_from_issue(client: &Client<'_>, key: &str, wanted: &str) -> Result<Steps, Failure> {
    let issue = jira::attached(client, key)?;
    let (newest, others) = jira::named(&issue, wanted)?;
    if !others.is_empty() {
        let all = [newest].into_iter().chain(others);
        let all = all.map(|one| format!("{} ({} bytes, {})", jira::text(&one["id"]), one["size"], jira::added(one)));
        let all: Vec<_> = all.collect();
        return Err(Failure::refused(format!(
            "issue {key} has {} attachments with the name {wanted}; give the id of one: {}; {UNCHANGED}",
            all.len(),
            all.join(", ")
        )));
    }
    let (id, size, added) = (jira::text(&newest["id"]), &newest["size"], jira::added(newest));
    let name = jira::text(&newest["filename"]);
    let line = format!("Attachment {name}: {size} bytes, id {id}, {added} -> deleted for good\n");
    let request = Request::delete(jira::attachment_url(client.base, &id));
    Ok(Steps { name: jira::name(&issue), url: client.url(&["browse", key]), steps: vec![(line, request)] })
}

/// Deletes the attachment `wanted` of the page with all its versions.
pub fn delete_from_page(client: &Client<'_>, page: &Page, wanted: &str) -> Result<Steps, Failure> {
    let (id, name) = confluence::named(client, page)?;
    let found = confluence::known_attachment(client, &id, wanted)?;
    let (size, version) = (&found["extensions"]["fileSize"], &found["version"]);
    let old = format!("{size} bytes, version {}, {}", version["number"], confluence::modified(version));
    // The number does not say how many there are, as one of them can be deleted alone.
    let earlier = match version["number"].as_u64() {
        Some(1) => 0,
        _ => confluence::versions(client, &jira::text(&found["id"]))?.len().saturating_sub(1),
    };
    let earlier = match earlier {
        0 => String::new(),
        1 => ", with 1 earlier version".to_owned(),
        several => format!(", with {several} earlier versions"),
    };
    let line = format!("Attachment {}: {old} -> in the trash of its space{earlier}\n", jira::text(&found["title"]));
    let request = Request::delete(confluence::url_of(client.base, &found));
    Ok(Steps { name, url: confluence::page_link(client, &id), steps: vec![(line, request)] })
}
