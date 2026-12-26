use dc_markup::storage_to_markdown;
use percent_encoding::percent_decode_str;
use serde_json::Value;
use url::Url;

use crate::http::{Client, Failure};
use crate::parts::Long;

#[derive(Debug, PartialEq)]
pub enum Page {
    Id(String),
    Titled { space: String, title: String },
}

/// The page that `target` names: an id, or the URL of a page below `base`.
pub fn page(target: &str, base: &Url) -> Result<Page, String> {
    let found = match Url::parse(target) {
        Ok(url) => from_url(&url, base),
        Err(_) => id(target),
    };
    found.ok_or_else(|| format!("{target:?} does not give a page id; use the id, or a URL with pageId="))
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
    let query = [("cql", cql), ("limit", &limit.to_string()), ("expand", "content.space")];
    client.get(&["rest", "api", "search"], &query)
}

pub fn search_text(client: &Client<'_>, found: &Value) -> String {
    let results = found["results"].as_array().map_or(&[][..], Vec::as_slice);
    let mut out = crate::count(results.len(), &found["totalSize"], "result", client.server);
    if !results.is_empty() {
        out += "ID | TYPE | SPACE | MODIFIED | TITLE\n";
    }
    for result in results {
        let content = &result["content"];
        let first = |values: [&Value; 2]| values.iter().find_map(|v| v.as_str()).unwrap_or("-").to_owned();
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
    let expand = ("expand", "body.storage,version,space,ancestors");
    match page {
        Page::Id(id) => client.get(&["rest", "api", "content", id], &[expand]),
        Page::Titled { space, title } => {
            let mut found =
                client.get(&["rest", "api", "content"], &[("spaceKey", space), ("title", title), expand])?;
            let first = found["results"].get_mut(0).map(Value::take);
            let message = format!("no page {title:?} in space {space} on server {}", client.server);
            first.ok_or_else(|| Failure::new(Failure::NOT_FOUND, message))
        }
    }
}

pub fn show_text(client: &Client<'_>, page: &Value) -> Long {
    let text = |value: &Value| value.as_str().unwrap_or("-").to_owned();
    let id = text(&page["id"]);
    let mut url = client.url(&["pages", "viewpage.action"]);
    url.query_pairs_mut().append_pair("pageId", &id);
    let (space, version) = (&page["space"], &page["version"]);

    let mut out = format!("{}\n{url} (server {})\n\nId: {id}\n", text(&page["title"]), client.server);
    out += &format!("Space: {} ({})\n", text(&space["key"]), text(&space["name"]));
    if let Some(parent) = page["ancestors"].as_array().and_then(|all| all.last()) {
        out += &format!("Parent: {} {}\n", text(&parent["id"]), text(&parent["title"]));
    }
    let by = &version["by"];
    out += &format!(
        "Version: {}, {}, {} ({})\n",
        version["number"],
        text(&version["when"]),
        text(&by["displayName"]),
        text(&by["username"])
    );
    let stored = page["body"]["storage"]["value"].as_str().unwrap_or("");
    let (format, body, markdown) = match storage_to_markdown(stored, client.base, space["key"].as_str().unwrap_or("")) {
        Ok(markdown) => {
            let lost = &markdown.lost;
            let note =
                if lost.is_empty() { String::new() } else { format!("; simplified: {lost}; --json has the original") };
            (format!("Markdown{note}"), markdown.text, true)
        }
        Err(e) => (format!("Confluence storage format; not converted: {e}"), stored.to_owned(), false),
    };
    Long { what: "page", head: out + &format!("\nBody ({format}):\n"), body: body + "\n", markdown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_link_of_a_body_can_be_read() {
        let base = Url::parse("https://wiki.example.com/c").expect("URL");
        let link = "<ac:link><ri:page ri:content-title=\"a+b/c? #1%\" /></ac:link>";
        let text = storage_to_markdown(link, &base, "DEV").expect("Markdown").text;
        let url = text.split_once("](").and_then(|(_, rest)| rest.strip_suffix(')')).expect("link");
        assert_eq!(page(url, &base), Ok(Page::Titled { space: "DEV".into(), title: "a+b/c? #1%".into() }));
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
