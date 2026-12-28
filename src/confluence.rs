use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use dc_markup::{
    Body, Converted, Files, Image, Macros, NewMacro, USER_KEY, Users, callout_of, is_user, storage_to_markdown,
};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use url::Url;

use crate::change::{self, Attachment, Contents, Old};
use crate::http::{Client, Failure, Request, below};
use crate::jira::{MOST_USERS, cannot_mention, no_mention, one_line, quote};
use crate::parts::Long;
use crate::save::{self, Text};
use crate::servers::Selected;
use crate::{attachments, theme};

#[derive(Debug, PartialEq)]
pub enum Page {
    Id(String),
    Titled { space: String, title: String },
}

/// The page that `target` names: an id, or the URL of a page below `base`.
pub fn page(target: &str, base: &Url) -> Result<Page, Failure> {
    let found = match Url::parse(target) {
        Ok(url) => from_url(&url, base),
        Err(_) => id(target),
    };
    let problem = "does not give a page id; use the id, or a URL with pageId=";
    found.ok_or_else(|| Failure::refused(format!("{target:?} {problem}")))
}

fn id(text: &str) -> Option<Page> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| Page::Id(text.to_owned()))
}

fn from_url(url: &Url, base: &Url) -> Option<Page> {
    let parameter = |name| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
    if let Some(text) = parameter("pageId") {
        return id(&text);
    }
    let path = url.path().strip_prefix(base.path().trim_end_matches('/'))?;
    match path.trim_matches('/').split('/').collect::<Vec<_>>()[..] {
        ["spaces", _, "pages", page, ..] => id(page),
        ["x", code] => tiny(code),
        ["display", space, title] => Some(Page::Titled { space: decode(space)?, title: decode(title)? }),
        ["pages", "viewpage.action"] => {
            Some(Page::Titled { space: parameter("spaceKey")?, title: parameter("title")? })
        }
        _ => None,
    }
}

/// In a page URL `+` is a space and `%2B` is a plus.
fn decode(segment: &str) -> Option<String> {
    Some(percent_decode_str(&segment.replace('+', " ")).decode_utf8().ok()?.into_owned())
}

/// A short link is the id as little-endian bytes in base64, with `-` for `/`, `_` for `+` and no trailing `A`.
fn tiny(code: &str) -> Option<Page> {
    if code.is_empty() || code.len() > 10 {
        return None;
    }
    let mut id: u64 = 0;
    for (index, byte) in code.bytes().enumerate() {
        let digit = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'_' => 62,
            b'-' => 63,
            _ => return None,
        };
        // Base64 puts the high bits first, the id has its low byte first: place bit by bit.
        for bit in 0..6 {
            if digit >> (5 - bit) & 1 == 1 {
                let at = index * 6 + bit;
                id |= 1u64.checked_shl((at / 8 * 8 + 7 - at % 8) as u32)?;
            }
        }
    }
    Some(Page::Id(id.to_string()))
}

pub fn search(client: &Client<'_>, cql: &str, limit: u32) -> Result<Value, Failure> {
    let expand = "content.space,content.ancestors,content.version";
    let query = [("cql", cql), ("limit", &limit.to_string()), ("expand", expand)];
    client.get(&["rest", "api", "search"], &query, "results")
}

pub fn search_text(client: &Client<'_>, found: &Value, limit: u32) -> String {
    let results = found["results"].as_array().map_or(&[][..], Vec::as_slice);
    let mut out = crate::count(results.len(), &found["totalSize"], limit, &found["limit"], "result", client.server);
    if !results.is_empty() {
        out += "ID | TYPE | SPACE | MODIFIED | TITLE\n";
    }
    for result in results {
        let content = &result["content"];
        let first = |values: [&Value; 2]| one_line(values.iter().find_map(|v| v.as_str()).unwrap_or("-"));
        let id = first([&content["id"], &Value::Null]);
        let kind = first([&content["type"], &result["entityType"]]);
        let space = first([&content["space"]["key"], &result["space"]["key"]]);
        let modified = first([&result["lastModified"], &Value::Null]);
        let title = first([&content["title"], &result["title"]]);
        out += &format!("{id} | {kind} | {space} | {modified} | {title}\n");
    }
    out
}

pub fn show(client: &Client<'_>, page: &Page) -> Result<Value, Failure> {
    find(client, page, "body.storage,version,space,ancestors,metadata.labels,children.attachment")
}

/// The page as it was at the version `number`. An old one has the status `historical`. It comes without a parent, labels
/// and attachments, as those are of the present page.
pub fn show_version(client: &Client<'_>, page: &Page, number: u32) -> Result<Value, Failure> {
    let mut present = show(client, page)?;
    if present["version"]["number"] == number {
        return Ok(present);
    }
    let mut old = old_version(client, &text(&present["id"]), number)?;
    // The links in the body need its key.
    old["space"] = present["space"].take();
    Ok(old)
}

/// The page `id` as it was at the version `number`, which is not the present one.
pub fn old_version(client: &Client<'_>, id: &str, number: u32) -> Result<Value, Failure> {
    let query = [("status", "historical"), ("version", &number.to_string()), ("expand", "body.storage,version")];
    client.get(&["rest", "api", "content", id], &query, "id").map_err(|failure| {
        let note = format!("page {id} has no version {number}; read page history lists those that it has");
        if failure.status == Some(404) { failure.and(&note) } else { failure }
    })
}

fn find(client: &Client<'_>, page: &Page, expand: &str) -> Result<Value, Failure> {
    let expand = ("expand", expand);
    let refused = |failure: Failure| {
        if failure.status != Some(403) {
            return failure;
        }
        let url = match page {
            Page::Id(id) => page_link(client, id),
            Page::Titled { space, title } => client.url(&["display", space, title]),
        };
        failure.and(&format!(
            "the server refuses the page to the REST API, which does not mean that it is missing; a browser may show it at {url}"
        ))
    };
    match page {
        Page::Id(id) => client.get(&["rest", "api", "content", id], &[expand], "id").map_err(refused),
        Page::Titled { space, title } => {
            let query = [("spaceKey", space.as_str()), ("title", title), expand];
            let mut found = client.get(&["rest", "api", "content"], &query, "results").map_err(refused)?;
            let first = found["results"].get_mut(0).map(Value::take);
            let message = format!("no page {title:?} in space {space} on server {}", client.server);
            first.ok_or_else(|| Failure::new(Failure::NOT_FOUND, message))
        }
    }
}

/// What a request for a comment is to expand.
const COMMENT: &str =
    "body.storage,version,space,container,ancestors,history,extensions.inlineProperties,extensions.resolution";

/// The page, without its body, and all its comments with the replies.
pub fn comments(client: &Client<'_>, page: &Page) -> Result<(Value, Vec<Value>), Failure> {
    let page = find(client, page, "space")?;
    let comments = all_comments(client, &text(&page["id"]), COMMENT)?;
    Ok((page, comments))
}

/// The page, without its body, and all that is attached to it.
pub fn attachments(client: &Client<'_>, page: &Page) -> Result<(Value, Vec<Value>), Failure> {
    let page = find(client, page, "space")?;
    let attached = all_attachments(client, &text(&page["id"]))?;
    Ok((page, attached))
}

/// The page, without its body, and all its versions, the newest first.
pub fn history(client: &Client<'_>, page: &Page) -> Result<(Value, Vec<Value>), Failure> {
    let page = find(client, page, "space")?;
    let versions = versions(client, &text(&page["id"]))?;
    Ok((page, versions))
}

/// All versions of the page or attachment `id`, the newest first.
pub fn versions(client: &Client<'_>, id: &str) -> Result<Vec<Value>, Failure> {
    // Confluence 7.19 and 9.2 list them only here, and not below /rest/api.
    client.all(&["rest", "experimental", "content", id, "version"], &[("limit", "100")], "results")
}

pub fn history_text(client: &Client<'_>, page: &Value, versions: &[Value]) -> Long {
    let mut out = format!("Versions: {}, the newest first\nVERSION | MODIFIED | NOTE\n", versions.len());
    for version in versions {
        let note = version["message"].as_str().filter(|note| !note.is_empty()).unwrap_or("-");
        out += &format!("{} | {} | {}\n", version["number"], modified(version), one_line(note));
    }
    Long { what: "list of versions", head: page_line(client, page), body: out, markdown: false }
}

pub fn all_attachments(client: &Client<'_>, page: &str) -> Result<Vec<Value>, Failure> {
    let path = ["rest", "api", "content", page, "child", "attachment"];
    client.all(&path, &[("limit", "100"), ("expand", "version")], "results")
}

pub fn attachments_text(client: &Client<'_>, page: &Value, attached: &[Value]) -> Long {
    let mut out = format!("Attachments: {}\n", attached.len());
    if !attached.is_empty() {
        out += "TYPE | BYTES | VERSION | MODIFIED | NAME\n";
    }
    for attachment in attached {
        let (extensions, version) = (&attachment["extensions"], &attachment["version"]);
        let kind = text(&extensions["mediaType"]);
        let (bytes, number, name) = (&extensions["fileSize"], &version["number"], text(&attachment["title"]));
        out += &format!("{kind} | {bytes} | {number} | {} | {name}\n", modified(version));
    }
    Long { what: "list of attachments", head: page_line(client, page), body: out, markdown: false }
}

/// The attachment `name` of the page. The server finds a name in any case, but only in the Unicode form that it has there.
/// If the page has none of that, one with another form is the one that is meant.
pub fn attachment(client: &Client<'_>, page: &str, name: &str) -> Result<Option<Value>, Failure> {
    let path = ["rest", "api", "content", page, "child", "attachment"];
    let mut found = client.get(&path, &[("filename", name), ("expand", "version")], "results")?;
    // A blank name can count as none, and the server then gives any attachment.
    let any_form = |name: &str| attachments::composed(name).to_lowercase();
    let is_same = |found: &Value| found["title"].as_str().is_some_and(|title| any_form(title) == any_form(name));
    let found = found["results"].get_mut(0).map(Value::take).filter(is_same);
    // ASCII has one form.
    if found.is_some() || name.is_ascii() {
        return Ok(found);
    }
    Ok(all_attachments(client, page)?.into_iter().find(is_same))
}

/// As `attachment`, but fails if the page has none of this name.
pub fn known_attachment(client: &Client<'_>, page: &str, name: &str) -> Result<Value, Failure> {
    attachment(client, page, name)?.ok_or_else(|| {
        let message = format!("page {page} has no attachment {name:?}; read page attachments lists what it has");
        Failure::new(Failure::NOT_FOUND, message)
    })
}

/// Writes the attachment `name` of the page to `file` as it is.
pub fn save_attachment(client: &Client<'_>, page: &Page, name: &str, file: &Path) -> Result<String, Failure> {
    let page = page_id(Some(client), page)?;
    let found = known_attachment(client, &page, name)?;
    let name = found["title"].as_str().unwrap_or(name);
    let size = found["extensions"]["fileSize"].as_u64().unwrap_or_default();
    let (url, name) = (attachment_file(client, &page, name), one_line(name));
    save::original(file, |write| client.copy(&url, size, write))
        .map_err(|failure| failure.and(&format!("the attachment {name} was not saved")))?;
    let (kind, version) = (text(&found["extensions"]["mediaType"]), &found["version"]);
    Ok(format!(
        "Attachment {name} on page {page} (server {})\n\nType: {kind}\nVersion: {}, {}\n\nFile ({size} bytes): saved to {}\n",
        client.server,
        version["number"],
        modified(version),
        file.display()
    ))
}

/// The comments on the page with the replies.
fn all_comments(client: &Client<'_>, page: &str, expand: &str) -> Result<Vec<Value>, Failure> {
    let path = ["rest", "api", "content", page, "child", "comment"];
    client.all(&path, &[("depth", "all"), ("limit", "100"), ("expand", expand)], "results")
}

pub fn show_comment(client: &Client<'_>, page: &Page, id: &str) -> Result<Value, Failure> {
    let page = page_id(Some(client), page)?;
    let found = client.get(&["rest", "api", "content", id], &[("expand", COMMENT)], "id")?;
    if found["type"] != "comment" || found["container"]["id"] != page.as_str() {
        return Err(Failure::new(Failure::NOT_FOUND, format!("page {page} has no comment {id}")));
    }
    Ok(found)
}

/// The users that bodies mention by their key. The server is asked for each of them once, and no more after a failure: that
/// must not hide the body, and the next answer would be the same.
pub struct Names<'a> {
    client: Option<&'a Client<'a>>,
    /// As the server gives them, by key. Null is one that it does not have.
    users: RefCell<BTreeMap<String, Value>>,
    pub failure: RefCell<Option<Failure>>,
    mentioned: RefCell<BTreeSet<String>>,
}

impl<'a> Names<'a> {
    /// `contents` are pages and comments, which name some users themselves. Without a client the others stay unknown.
    pub fn new(client: Option<&'a Client<'a>>, contents: &[Value]) -> Self {
        let users = contents.iter().flat_map(|content| [&content["version"]["by"], &content["history"]["createdBy"]]);
        let users = users.filter_map(|user| Some((user["userKey"].as_str()?.to_owned(), user.clone()))).collect();
        Self { client, users: RefCell::new(users), failure: RefCell::default(), mentioned: RefCell::default() }
    }

    pub fn name(&self, key: &str) -> Option<String> {
        let known = self.users.borrow().get(key).cloned();
        let found = match (known, self.client) {
            (Some(user), _) => user,
            (None, Some(client)) if self.failure.borrow().is_none() => {
                let user = match client.get(&["rest", "api", "user"], &[("key", key)], "username") {
                    Err(failure) if failure.status == Some(404) => Value::Null,
                    Err(failure) => {
                        self.failure.replace(Some(failure));
                        return None;
                    }
                    Ok(user) => user,
                };
                self.users.borrow_mut().insert(key.to_owned(), user.clone());
                user
            }
            _ => return None,
        };
        let name = found["username"].as_str()?;
        self.mentioned.borrow_mut().insert(user(&found));
        Some(name.to_owned())
    }

    /// Who the mentions are of, for the head, and why some have only a key.
    fn text(&self) -> String {
        let mentioned = self.mentioned.borrow().iter().cloned().collect::<Vec<_>>().join(", ");
        let known = if mentioned.is_empty() { String::new() } else { format!("Mentioned: {mentioned}\n") };
        let unknown = self.failure.borrow().as_ref().map_or(String::new(), |failure| {
            format!("Mentioned by key, as the server gave no names: {}\n", one_line(&failure.message))
        });
        known + &unknown
    }
}

pub fn show_text(client: &Client<'_>, page: &Value, macros: &Macros, names: &Names<'_>) -> Long {
    long("page", &head(client, page), client, page, macros, names)
}

pub fn comment_text(client: &Client<'_>, comment: &Value, macros: &Macros, names: &Names<'_>) -> Long {
    long("comment", &comment_head(client, comment), client, comment, macros, names)
}

fn long(
    what: &'static str,
    head: &str,
    client: &Client<'_>,
    content: &Value,
    macros: &Macros,
    names: &Names<'_>,
) -> Long {
    let (format, body, markdown) = body(client, content, macros, names);
    Long { what, head: format!("{head}{}\nBody ({format}):\n", names.text()), body: body + "\n", markdown }
}

/// What the text is, the text, and if it is Markdown.
fn body(client: &Client<'_>, content: &Value, macros: &Macros, names: &Names<'_>) -> (String, String, bool) {
    match markdown(client, content, &|_| None, macros, &|key| names.name(key)) {
        Ok(markdown) => (save::format(&markdown), markdown.text, true),
        Err(e) => (format!("Confluence storage format; not converted: {e}"), stored(content).to_owned(), false),
    }
}

pub fn comments_text(
    client: &Client<'_>,
    page: &Value,
    comments: &[Value],
    macros: &Macros,
    names: &Names<'_>,
) -> Long {
    let rule = if comments.is_empty() { "" } else { ", every line of a body starts with >" };
    let mut out = String::new();
    for comment in comments {
        let (format, body, _) = body(client, comment, macros, names);
        let (id, hash) = (text(&comment["id"]), crate::body_hash(stored(comment)));
        out += &format!("\n[{id}] {}, body hash {hash} ({format})\n{}\n", origin(comment), quote(&body));
    }
    let body = format!("Comments: {}{rule}\n{}{out}", comments.len(), names.text());
    Long { what: "list of comments", head: page_line(client, page), body, markdown: true }
}

/// Who made the comment, when, and on what.
pub fn origin(comment: &Value) -> String {
    let (history, extensions) = (&comment["history"], &comment["extensions"]);
    let mut out = format!("{}, {}", user(&history["createdBy"]), text(&history["createdDate"]));
    if let Some(parent) = comment["ancestors"].as_array().and_then(|all| all.last()) {
        out += &format!(", reply to {}", text(&parent["id"]));
    }
    if extensions["location"] == "inline" {
        out += &format!(", inline on \"{}\"", text(&extensions["inlineProperties"]["originalSelection"]));
    }
    if extensions["resolution"]["status"] == "resolved" {
        out += ", resolved";
    }
    out
}

fn comment_head(client: &Client<'_>, comment: &Value) -> String {
    let (id, page) = (text(&comment["id"]), text(&comment["container"]["id"]));
    let url = comment_link(client, &page, &id);
    let head = format!("Comment {id} on page {page}\n{url} (server {})\n\n", client.server);
    format!("{head}Author: {}\n{}", origin(comment), version(comment))
}

fn comment_link(client: &Client<'_>, page: &str, id: &str) -> Url {
    let mut url = page_link(client, page);
    url.query_pairs_mut().append_pair("focusedCommentId", id);
    url
}

/// Writes the body to `file` and says what `show_text` says of the rest.
pub fn save(
    client: &Client<'_>,
    page: &Value,
    file: &Path,
    macros: &Macros,
    names: &Names<'_>,
) -> Result<String, Failure> {
    Ok(head(client, page) + &save_body(client, page, &text(&page["id"]), file, macros, names)?)
}

pub fn save_comment(
    client: &Client<'_>,
    comment: &Value,
    file: &Path,
    macros: &Macros,
    names: &Names<'_>,
) -> Result<String, Failure> {
    let page = text(&comment["container"]["id"]);
    Ok(comment_head(client, comment) + &save_body(client, comment, &page, file, macros, names)?)
}

/// The images of `content` are attached to the page `id`.
fn save_body(
    client: &Client<'_>,
    content: &Value,
    id: &str,
    file: &Path,
    macros: &Macros,
    names: &Names<'_>,
) -> Result<String, Failure> {
    let download = |name: &str| {
        // The server answers a request for an attachment that is not there as if the token were wrong.
        if !is_attached(client, id, name)? {
            return Err(Failure::new(Failure::NOT_FOUND, format!("page {id} has no attachment {name}")));
        }
        client.download(&attachment_file(client, id, name))
    };
    let convert = Box::new(|image: Files<'_>| markdown(client, content, image, macros, &|key| names.name(key)));
    let body = Text { what: "Body".to_owned(), file: file.to_owned(), convert };
    let saved = save::save(file.parent().unwrap_or(Path::new("")), &[body], download)?;
    Ok(names.text() + &saved)
}

/// What is in an attachment. `None` is one that is not there or that is too large.
pub fn attachment_content(client: &Client<'_>, page: &str, name: &str) -> Result<Option<Vec<u8>>, Failure> {
    if is_attached(client, page, name)? { client.download(&attachment_file(client, page, name)) } else { Ok(None) }
}

/// Where the file of an attachment is.
pub fn attachment_file(client: &Client<'_>, page: &str, name: &str) -> Url {
    let mut url = client.url(&["download", "attachments", page, name]);
    // Confluence 9.2 else compresses a JPEG again, with another result from time to time.
    url.set_query(Some("download=true"));
    url
}

pub fn stored(content: &Value) -> &str {
    content["body"]["storage"]["value"].as_str().unwrap_or("")
}

fn markdown(
    client: &Client<'_>,
    content: &Value,
    image: Files<'_>,
    macros: &Macros,
    users: Users<'_>,
) -> Result<Converted, String> {
    storage_to_markdown(stored(content), client.base, space_of(content), image, macros, users, &theme::MARKUP)
}

/// The title of the page and its URL.
fn page_line(client: &Client<'_>, page: &Value) -> String {
    let url = page_link(client, &text(&page["id"]));
    format!("{}\n{url} (server {})\n\n", text(&page["title"]), client.server)
}

pub fn id_and_title(page: &Value) -> String {
    format!("{} {}", text(&page["id"]), text(&page["title"]))
}

/// The page that `page` is below.
pub fn parent(page: &Value) -> Option<String> {
    let parent = page["ancestors"].as_array()?.last()?;
    Some(id_and_title(parent))
}

/// The labels of the page, without those that only this user sees.
pub fn labels(page: &Value) -> Vec<String> {
    let all = page["metadata"]["labels"]["results"].as_array().into_iter().flatten();
    all.filter(|label| label["prefix"] != "my").map(|label| text(&label["name"])).collect()
}

fn head(client: &Client<'_>, page: &Value) -> String {
    let space = &page["space"];
    let mut out = format!("{}Id: {}\n", page_line(client, page), text(&page["id"]));
    out += &format!("Space: {} ({})\n", text(&space["key"]), text(&space["name"]));
    if let Some(parent) = parent(page) {
        out += &format!("Parent: {parent}\n");
    }
    let labels = labels(page);
    if !labels.is_empty() {
        out += &format!("Labels: {}\n", labels.join(", "));
    }
    out += &version(page);
    // The server gives the first of them only.
    let attached = &page["children"]["attachment"];
    let names: Vec<_> =
        attached["results"].as_array().into_iter().flatten().map(|attachment| text(&attachment["title"])).collect();
    if !names.is_empty() {
        let is_all = attached["_links"]["next"].is_null();
        let more = if is_all { "" } else { ", and more; read page attachments lists all" };
        out += &format!("Attachments: {}{more}\n", names.join(", "));
    }
    out
}

/// An old version has no hash here: a change takes only that of the present body.
fn version(content: &Value) -> String {
    let version = &content["version"];
    let hash = if content["status"] == "historical" {
        format!(
            "Not the present version. page restore {} --version {} brings its body back, with the body hash that read page \
             show prints without --version",
            text(&content["id"]),
            version["number"]
        )
    } else {
        format!("Body hash: {}", crate::body_hash(stored(content)))
    };
    format!("Version: {}, {}\n{hash}\n", version["number"], modified(version))
}

/// When the version was made, and by whom.
pub fn modified(version: &Value) -> String {
    format!("{}, {}", text(&version["when"]), user(&version["by"]))
}

pub fn user(user: &Value) -> String {
    format!("{} ({})", text(&user["displayName"]), text(&user["username"]))
}

/// What a browser shows the page at.
pub fn page_link(client: &Client<'_>, id: &str) -> Url {
    let mut url = client.url(&["pages", "viewpage.action"]);
    url.query_pairs_mut().append_pair("pageId", id);
    url
}

/// The id for a request about `page`. Without a client, a text that says how `write` finds it.
pub fn page_id(client: Option<&Client<'_>>, page: &Page) -> Result<String, Failure> {
    match (page, client) {
        (Page::Id(id), _) => Ok(id.clone()),
        (Page::Titled { .. }, Some(client)) => Ok(text(&find(client, page, "space")?["id"])),
        (Page::Titled { space, title }, None) => {
            Ok(format!("(write looks up the id of page {title:?} in space {space})"))
        }
    }
}

/// As `page_id`, for the parent of a new page in `space`.
pub fn parent_id(client: Option<&Client<'_>>, page: &Page, space: &str) -> Result<String, Failure> {
    let Some(client) = client else { return page_id(None, page) };
    let found = find(client, page, "space")?;
    refuse_other_space(&found, space)?;
    Ok(text(&found["id"]))
}

/// Refuses `parent` for a page in `space` if it is in another one. The server answers that with a 500 that gives no
/// reason.
pub fn refuse_other_space(parent: &Value, space: &str) -> Result<(), Failure> {
    let (id, own) = (text(&parent["id"]), text(&parent["space"]["key"]));
    if own.to_lowercase() == space.to_lowercase() {
        return Ok(());
    }
    let message = format!("the parent {id} is in space {own}, and a page in space {space} cannot be below it");
    Err(Failure::refused(message))
}

pub fn create(base: &Url, space: &str, title: &str, parent: Option<&str>, body: &str) -> Request {
    let mut page = json!({"type": "page", "title": title, "space": {"key": space}, "body": storage(body)});
    if let Some(id) = parent {
        page["ancestors"] = json!([{"id": id}]);
    }
    Request::post(below(base, &["rest", "api", "content"]), page)
}

/// A comment on the page, or an answer to the one in `answered`, which is on this page too.
pub fn comment(base: &Url, page: &str, answered: Option<&Value>, body: &str) -> Request {
    let mut comment = json!({"type": "comment", "container": {"id": page, "type": "page"}, "body": storage(body)});
    if let Some(answered) = answered {
        comment["ancestors"] = json!([{"id": answered["id"]}]);
    }
    Request::post(below(base, &["rest", "api", "content"]), comment)
}

/// As `find`, but for a page or a blog post only: a comment has an id too.
pub fn find_page(client: &Client<'_>, page: &Page, expand: &str) -> Result<Value, Failure> {
    let found = find(client, page, expand)?;
    let (id, kind) = (text(&found["id"]), text(&found["type"]));
    if !["page", "blogpost"].contains(&kind.as_str()) {
        return Err(Failure::new(Failure::NOT_FOUND, format!("{id} is no page; its type is {kind}")));
    }
    Ok(found)
}

/// What a change calls the page.
pub fn name(page: &Value) -> String {
    format!("{} {}", text(&page["type"]), id_and_title(page))
}

/// The id of the page and what a message calls it, for a change that leaves its body alone.
pub fn named(client: &Client<'_>, page: &Page) -> Result<(String, String), Failure> {
    let found = find_page(client, page, "space")?;
    Ok((text(&found["id"]), name(&found)))
}

/// The page as it is, for a change of it. What is lost and who is new depend on the new text.
pub fn old_page(client: &Client<'_>, page: &Page) -> Result<(Value, Old), Failure> {
    let found = find_page(client, page, "body.storage,version,space")?;
    let old = Old {
        name: name(&found),
        url: page_link(client, &text(&found["id"])),
        body: stored(&found).to_owned(),
        format: change::STORAGE,
        loss: None,
        removed: None,
        broken_links: BTreeSet::new(),
        users: BTreeSet::new(),
    };
    Ok((found, old))
}

/// As `old_page`, for a comment.
pub fn old_comment(client: &Client<'_>, page: &Page, id: &str) -> Result<(Value, Old), Failure> {
    let found = show_comment(client, page, id)?;
    let page = text(&found["container"]["id"]);
    let old = Old {
        name: format!("comment {id} on page {page}"),
        url: comment_link(client, &page, id),
        body: stored(&found).to_owned(),
        format: change::STORAGE,
        loss: None,
        removed: None,
        broken_links: BTreeSet::new(),
        users: BTreeSet::new(),
    };
    Ok((found, old))
}

/// The next version of `old`, which is a page or a comment. The server keeps the body and the parent if none is given.
pub fn next_version(base: &Url, old: &Value) -> Request {
    let next = old["version"]["number"].as_u64().unwrap_or_default() + 1;
    let new = json!({"type": old["type"], "title": old["title"], "version": {"number": next}});
    Request::put(url_of(base, old), new)
}

/// Replaces the body of `old`, which is a page or a comment. The history of a page shows the note.
pub fn update(base: &Url, old: &Value, body: &str, note: Option<&str>) -> Request {
    let mut put = next_version(base, old);
    put.body["body"] = storage(body);
    if let Some(note) = note {
        put.body["version"]["message"] = json!(note);
    }
    put
}

/// What is attached to the page that `content` is or is a comment on, and its body and those of its comments.
pub fn contents(client: &Client<'_>, content: &Value) -> Result<Contents, Failure> {
    let page = page_of(content);
    let mut all = all_comments(client, page, "body.storage")?;
    all.push(if content["type"] == "comment" {
        find(client, &Page::Id(page.to_owned()), "body.storage")?
    } else {
        content.clone()
    });
    let texts = all.iter().map(|content| stored(content).to_owned()).collect();
    let attached = all_attachments(client, page)?;
    let attachment = |attachment: &Value| {
        let name = attachment["title"].as_str()?.to_owned();
        Some(Attachment { url: page_url(client.base, attachment["id"].as_str()?), name })
    };
    Ok(Contents { attachments: attached.iter().filter_map(attachment).collect(), texts })
}

/// The id of the page that `content` is, or of the one that it is a comment on.
pub fn page_of(content: &Value) -> &str {
    let page = if content["type"] == "comment" { &content["container"] } else { content };
    page["id"].as_str().unwrap_or("-")
}

/// The key of the space that the page or comment is in.
pub fn space_of(content: &Value) -> &str {
    content["space"]["key"].as_str().unwrap_or("")
}

/// Where a change of the page or comment goes.
pub fn url_of(base: &Url, content: &Value) -> Url {
    page_url(base, &text(&content["id"]))
}

/// Refuses if the server lacks something that `body` is to have. It would take the body all the same.
pub fn refuse_unknown(client: &Client<'_>, server: &Selected<'_>, body: &Body) -> Result<(), Failure> {
    refuse_unknown_blocks(client, server, &body.macros)?;
    refuse_unknown_macros(client, server.confluence_macros, &body.new_macros)?;
    refuse_unknown_users(client, &body.users)
}

/// Whether the server has this macro. In place of one that it does not have, a page shows a placeholder.
fn has_macro(client: &Client<'_>, name: &str) -> Result<bool, Failure> {
    let escaped = name.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let empty = format!("<ac:structured-macro ac:name=\"{escaped}\" />");
    let question = json!({"value": empty, "representation": "storage"});
    let path = ["rest", "api", "contentbody", "convert", "view"];
    let shown = client.question(&path, &question, "value").map_err(|failure| failure.and("nothing was sent"))?;
    // Any other answer comes from the macro, also an error, such as that it needs a body.
    Ok(shown["value"].as_str().is_none_or(|html| !html.contains("wysiwyg-unknown-macro")))
}

/// For the macros of code blocks. The next edit of the page in a browser loses the code of one that is not there.
fn refuse_unknown_blocks(client: &Client<'_>, server: &Selected<'_>, used: &BTreeSet<String>) -> Result<(), Failure> {
    for (language, name) in server.confluence_macros.iter().filter(|(_, name)| used.contains(*name)) {
        if !has_macro(client, name)? {
            let config = server.config.display();
            return Err(Failure::refused(format!(
                "server {} has no macro {name}, which confluence_macros in {config} names for {language} blocks; \
                 nothing was sent",
                server.name
            )));
        }
    }
    Ok(())
}

/// Parameters that the Jira macro of Confluence writes itself, but that its description does not name.
const OF_JIRA: [&str; 4] = ["columns", "columnIds", "maximumIssues", "count"];

/// For the macros of the notation, by what the macro browser of the editor says of each. Atlassian does not document that
/// for Confluence Data Center. It has nothing for the second name of a macro, so that one only has to be there.
fn refuse_unknown_macros(client: &Client<'_>, blocks: &Macros, used: &[NewMacro]) -> Result<(), Failure> {
    let mut forms: BTreeMap<&str, Value> = BTreeMap::new();
    let mut problems: Vec<String> = Vec::new();
    for new in used {
        let name = &*new.shown.name;
        if !forms.contains_key(name) {
            let path = ["plugins", "macrobrowser", "browse-macros-details.action"];
            let mut found = match client.any(&path, &[("id", name)]) {
                Err(failure) if failure.status == Some(404) => Value::Null,
                found => found.map_err(|failure| failure.and("nothing was sent"))?,
            };
            forms.insert(name, found["details"]["formDetails"].take());
        }
        let form = &forms[name];
        let found = if !form.is_null() {
            macro_problems(new, form, blocks)
        } else if new.before.is_none() && !has_macro(client, name)? {
            vec![format!("server {} has no macro {name}", client.server)]
        } else {
            Vec::new()
        };
        for problem in found {
            if !problems.contains(&problem) {
                problems.push(problem);
            }
        }
    }
    if problems.is_empty() {
        return Ok(());
    }
    Err(Failure::refused(format!("{}; \\[macro \u{2026}] stays text; nothing was sent", problems.join("; "))))
}

/// What `form`, the description of a macro, says against the use of it. It calls parameters required that no page needs.
fn macro_problems(new: &NewMacro, form: &Value, blocks: &Macros) -> Vec<String> {
    let NewMacro { shown, before } = new;
    let name = &*shown.name;
    if before.is_none() && matches!(form["body"]["bodyType"].as_str(), Some("RICH_TEXT" | "PLAIN_TEXT")) {
        let block = blocks.iter().find(|(_, known)| *known == name);
        let way = match (callout_of(name), block) {
            (Some(callout), _) => format!(" (> [!{callout}] makes it)"),
            (_, Some((language, _))) => format!(" (a {language} code block makes it)"),
            _ if name == "code" => " (a code block makes it)".to_owned(),
            _ => String::new(),
        };
        return vec![format!("the macro {name} needs a body{way}")];
    }
    let known = form["parameters"].as_array().map(Vec::as_slice).unwrap_or_default();
    let more: &[&str] = if name == "jira" { &OF_JIRA } else { &[] };
    let problem = |(key, value): &(String, String)| {
        let is_other_name =
            |known: &Value| known["aliases"].as_array().is_some_and(|all| all.iter().any(|it| it == key));
        let Some(parameter) = known.iter().find(|known| known["name"] == **key || is_other_name(known)) else {
            if more.contains(&&**key) || before.iter().flatten().any(|known| known == key) {
                return None;
            }
            let names = known.iter().map(|known| text(&known["name"])).chain(more.iter().map(|&name| name.to_owned()));
            let names: Vec<_> = names.filter(|name| !name.is_empty()).collect();
            let has = if !names.is_empty() {
                names.join(", ")
            } else if known.is_empty() {
                "none".to_owned()
            } else {
                "one without a name".to_owned()
            };
            return Some(format!("the macro {name} has no parameter {key} (it has {has})"));
        };
        let kind = match parameter["type"]["name"].as_str().unwrap_or_default() {
            "confluence-content" => Some("a page"),
            "spacekey" => Some("a space"),
            "username" => Some("a user"),
            "attachment" | "full_attachment" => Some("an attachment"),
            "url" => Some("an address"),
            _ => None,
        };
        // The server stores an element for these, and fails with a text in its place.
        if let Some(kind) = kind {
            let what = format!("the parameter {key} of the macro {name} is {kind}");
            return Some(format!("{what}, which [macro \u{2026}] cannot name"));
        }
        let values = parameter["enumValues"].as_array()?;
        let mut parts = if parameter["multiple"] == true { value.split(',').collect() } else { vec![&**value] };
        parts.retain(|part| !values.iter().any(|value| value == part.trim()));
        let known = || values.iter().map(text).collect::<Vec<_>>().join(", ");
        (!parts.is_empty()).then(|| format!("the macro {name} does not take {key}={value} (it takes {})", known()))
    };
    shown.parameters.iter().filter_map(problem).collect()
}

/// Refuses if the server lacks one of the users that a body is to mention: it would take the body and tell nobody. `read`
/// gives a key where the server does not give the name, so for a key only the answer that nobody has it is a reason.
fn refuse_unknown_users<'a>(client: &Client<'_>, users: impl IntoIterator<Item = &'a String>) -> Result<(), Failure> {
    for name in users {
        if let Some(key) = name.strip_prefix(USER_KEY).filter(|_| is_user(name)) {
            let found = client.get(&["rest", "api", "user"], &[("key", key)], "username");
            if found.is_err_and(|failure| failure.status == Some(404)) {
                let (server, no_mention) = (client.server, no_mention(name));
                return Err(Failure::refused(format!(
                    "server {server} has no user with the key {key:?}; {no_mention}; nothing was sent"
                )));
            }
            continue;
        }
        let found = client.get(&["rest", "api", "user"], &[("username", name)], "username").map_err(|failure| {
            if failure.status != Some(404) {
                return failure.and("nothing was sent");
            }
            // These could end the text in the query, and the search does not look at signs.
            let words = name.replace(['"', '\\'], " ");
            let query = [("cql", &*format!("user.fullname ~ \"{words}\"")), ("limit", MOST_USERS)];
            // The refusal holds without those that match, so it does not depend on the search. Atlassian does not
            // document that one for Confluence Data Center.
            let found = client.get(&["rest", "api", "search"], &query, "results").unwrap_or_default();
            let found = found["results"].as_array().into_iter().flatten().map(|found| user(&found["user"]));
            let found = found.collect::<Vec<_>>().join(", ");
            let found = if found.is_empty() { found } else { format!("; users that match: {found}") };
            let (server, no_mention) = (client.server, no_mention(name));
            Failure::refused(format!("server {server} has no user {name:?}{found}; {no_mention}; nothing was sent"))
        })?;
        if !is_user(name) {
            let (problem, key) = (cannot_mention(name), text(&found["userKey"]));
            return Err(Failure::refused(format!("{problem}; [~{USER_KEY}{key}] does; nothing was sent")));
        }
    }
    Ok(())
}

/// Refuses a title that the space has already for another page than `own`.
pub fn refuse_taken(client: &Client<'_>, space: &str, title: &str, own: &Value) -> Result<(), Failure> {
    let found = client.get(&["rest", "api", "content"], &[("spaceKey", space), ("title", title)], "results")?;
    match found["results"].as_array().and_then(|all| all.iter().find(|page| page["id"] != *own)) {
        None => Ok(()),
        Some(page) => {
            let id = text(&page["id"]);
            Err(Failure::refused(format!("space {space} has a page {title:?} already, with the id {id}")))
        }
    }
}

/// The page of `post` as a draft, which only its author sees.
pub fn draft(post: &Request) -> Request {
    let mut page = post.body.clone();
    page["status"] = json!("draft");
    Request::post(post.url.clone(), page)
}

/// Publishes the page of `post` in place of its draft at `url`. Without a parent here, the page keeps the one of the draft.
pub fn publish(post: &Request, url: Url) -> Request {
    let page = &post.body;
    let published = json!({
        "type": page["type"], "title": page["title"], "space": page["space"], "body": page["body"],
        "status": "current", "version": {"number": 1}
    });
    Request::put(url, published)
}

pub fn page_url(base: &Url, id: &str) -> Url {
    below(base, &["rest", "api", "content", id])
}

/// What is attached to a page. The images of a comment belong there too, as a comment can have none.
pub fn attachments_url(base: &Url, page: &str) -> Url {
    below(&page_url(base, page), &["child", "attachment"])
}

/// `url` is of a page or its attachments. Without this the server looks for a published page.
pub fn of_draft(mut url: Url) -> Url {
    url.set_query(Some("status=draft"));
    url
}

/// The images that the page does not have. What has the same name has the same content.
pub fn missing<'a>(client: &Client<'_>, page: &str, images: &'a [Image]) -> Result<Vec<&'a Image>, Failure> {
    let mut missing = Vec::new();
    for image in images {
        if !is_attached(client, page, &image.name)? {
            missing.push(image);
        }
    }
    Ok(missing)
}

fn is_attached(client: &Client<'_>, page: &str, name: &str) -> Result<bool, Failure> {
    let found =
        client.get(&["rest", "api", "content", page, "child", "attachment"], &[("filename", name)], "results")?;
    Ok(found["results"].get(0).is_some())
}

fn storage(body: &str) -> Value {
    json!({"storage": {"value": body, "representation": "storage"}})
}

/// The new page or comment and its URL.
pub fn made_text(kind: &str, made: &Value) -> String {
    let links = &made["_links"];
    let url = text(&links["base"]) + &text(&links["webui"]);
    format!("{kind} {} {}\n{url}", text(&made["id"]), text(&made["title"]))
}

pub fn text(value: &Value) -> String {
    one_line(value.as_str().unwrap_or("-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_link_of_a_body_can_be_read() {
        let base = Url::parse("https://wiki.example.com/c").expect("URL");
        let link = "<ac:link><ri:page ri:content-title=\"a+b/c? #1%\" /></ac:link>";
        let text = storage_to_markdown(link, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &theme::MARKUP)
            .expect("Markdown")
            .text;
        let url = text.split_once("](").and_then(|(_, rest)| rest.strip_suffix(')')).expect("link");
        assert_eq!(page(url, &base).ok(), Some(Page::Titled { space: "DEV".into(), title: "a+b/c? #1%".into() }));
    }

    #[test]
    fn a_short_link_gives_the_id() {
        for (code, expected) in [("BIAF", 360452), ("KoAF", 360490), ("BQA5", 3735557), ("AQ", 1), ("-w", 255)] {
            assert_eq!(tiny(code), Some(Page::Id(expected.to_string())), "{code}");
        }
        for code in ["", "B%", "AAAAAAAAAAE", "BIAFBIAFBI_"] {
            assert_eq!(tiny(code), None, "{code}");
        }
    }
}
