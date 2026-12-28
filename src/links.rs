//! The links of an issue to other issues and to web pages.

use serde_json::{Value, json};
use url::Url;

use crate::change::Steps;
use crate::http::{Client, Failure, Request, below};
use crate::jira::{self, or_dash, plain, text};

/// Links the issue `key` to `other`, as in `PROJ-1 blocks PROJ-2`.
pub fn link(client: &Client<'_>, key: &str, relation: &str, other: &str) -> Result<Steps, Failure> {
    let (issue, other) = (with_links(client, key)?, with_links(client, other)?);
    // An issue that was moved has another key than the one that was asked for.
    let (key, other_key) = (&issue["key"], &other["key"]);
    if key == other_key {
        return Err(Failure::refused(format!("{} cannot have a link to itself", jira::name(&issue))));
    }
    let found = client.get(&["rest", "api", "2", "issueLinkType"], &[], "issueLinkTypes")?;
    let kinds = found["issueLinkTypes"].as_array().into_iter().flatten();
    let all: Vec<_> = kinds
        .flat_map(|kind| {
            let [outward, inward] = ["outward", "inward"].map(|side| Relation::of(kind, side));
            // A type can have one phrase for both directions.
            let inward = Some(inward).filter(|inward| inward.phrase != outward.phrase);
            [Some(((kind, true), outward)), inward.map(|inward| ((kind, false), inward))].into_iter().flatten()
        })
        .collect();
    let found = meant(&all, relation);
    let [((kind, is_outward), one)] = found[..] else {
        if !found.is_empty() {
            return Err(open(relation, &found));
        }
        let is_shared = |one: &Relation| all.iter().filter(|(_, other)| other.phrase == one.phrase).count() > 1;
        let shown = |one: &Relation| if is_shared(one) { one.full() } else { one.phrase.clone() };
        let all: Vec<_> = all.iter().map(|(_, one)| shown(one)).collect();
        return Err(Failure::refused(format!("no link reads as {relation:?}; there are: {}", all.join(", "))));
    };
    let shown = one.as_in(relation);
    let name = jira::name(&issue);
    let url = client.url(&["browse", &text(key)]);
    // Jira answers a second request for the same link as the first one, and makes nothing.
    let is_known = |link: &&Value| link["type"]["name"] == kind["name"] && side(link).0.phrase == one.phrase;
    if let Some(known) = to(&issue, other_key).find(is_known) {
        let name = format!("{name}, which has this link already: {shown} {}", or_dash(side(known).1));
        return Ok(Steps { name, url, steps: Vec::new() });
    }
    // The outward phrase is what the inward issue does.
    let (inward, outward) = if *is_outward { (key, other_key) } else { (other_key, key) };
    let body = json!({
        "type": {"name": kind["name"]}, "inwardIssue": {"key": inward}, "outwardIssue": {"key": outward}
    });
    let request = Request::act(client.url(&["rest", "api", "2", "issueLink"]), body, Value::is_null);
    Ok(Steps { name, url, steps: vec![(format!("Link: - -> {shown} {}\n", or_dash(&other)), request)] })
}

/// Removes the link of the issue `key` to `other` that reads as `relation`.
pub fn unlink(client: &Client<'_>, key: &str, relation: &str, other: &str) -> Result<Steps, Failure> {
    let issue = with_links(client, key)?;
    let name = jira::name(&issue);
    let mut other_key = json!(other);
    // The links have the present key of the other issue. The given one can be from before a move, or in other capitals.
    if to(&issue, &other_key).next().is_none() {
        other_key = with_links(client, other)?["key"].take();
    }
    let all: Vec<_> = to(&issue, &other_key).map(|link| (link, side(link).0)).collect();
    let found = meant(&all, relation);
    // There can be one in each direction, with the same phrase for both.
    if found.iter().any(|(_, one)| one.kind != found[0].1.kind) {
        return Err(open(relation, &found));
    }
    let steps: Vec<_> = found
        .iter()
        .map(|(link, one)| {
            let url = client.url(&["rest", "api", "2", "issueLink", &text(&link["id"])]);
            (format!("Link: {} {} -> -\n", one.as_in(relation), or_dash(side(link).1)), Request::delete(url))
        })
        .collect();
    if steps.is_empty() {
        let all = plain(&issue["fields"]["issuelinks"]);
        let all = all.map_or("it has no links".to_owned(), |all| format!("it has: {all}"));
        return Err(Failure::refused(format!("{name} has no link {relation:?} {}; {all}", text(&other_key))));
    }
    Ok(Steps { name, url: client.url(&["browse", &text(&issue["key"])]), steps })
}

/// Links the issue `key` to the web page `page`. The link shows `title`, or the URL without one.
pub fn link_url(client: &Client<'_>, key: &str, page: &Url, title: Option<&str>) -> Result<Steps, Failure> {
    let issue = with_links(client, key)?;
    let (key, name) = (text(&issue["key"]), jira::name(&issue));
    let url = client.url(&["browse", &key]);
    // Jira would make another link to the same page.
    let all = jira::web_links(client, &key)?;
    let known: Vec<_> = to_page(&all, page).collect();
    if let Some(known) = known.iter().find(|link| title.is_none_or(|title| link["object"]["title"] == title)) {
        let name = format!("{name}, which has this link already: {}", web_link(known));
        return Ok(Steps { name, url, steps: Vec::new() });
    }
    if !known.is_empty() {
        let advice = if known.iter().any(|link| is_of_app(link)) {
            "without --title this is no change"
        } else {
            "to give it another title, remove it with issue unlink-url first"
        };
        let known = known.iter().map(|link| web_link(link)).collect::<Vec<_>>().join(" and ");
        return Err(Failure::refused(format!("{name} has a link to it already: {known}; {advice}")));
    }
    let link = json!({"object": {"url": page.as_str(), "title": title.unwrap_or(page.as_str())}});
    let line = format!("Web link: - -> {}\n", or_dash(&link));
    let request = Request::act(jira::web_links_url(client.base, &key), link, |made| !made["id"].is_null());
    Ok(Steps { name, url, steps: vec![(line, request)] })
}

/// Removes the links of the issue `key` to the web page `page`.
pub fn unlink_url(client: &Client<'_>, key: &str, page: &Url) -> Result<Steps, Failure> {
    let issue = with_links(client, key)?;
    let (key, name) = (text(&issue["key"]), jira::name(&issue));
    let all = jira::web_links(client, &key)?;
    let steps: Vec<_> = to_page(&all, page)
        .map(|link| {
            let url = below(&jira::web_links_url(client.base, &key), &[&or_dash(&link["id"])]);
            (format!("Web link: {} -> -\n", web_link(link)), Request::delete(url))
        })
        .collect();
    if steps.is_empty() {
        let all = plain(&all).map_or("it has no links to web pages".to_owned(), |all| format!("it has: {all}"));
        return Err(Failure::refused(format!("{name} has no link to {page}; {all}")));
    }
    Ok(Steps { name, url: client.url(&["browse", &key]), steps })
}

fn to_page<'a>(links: &'a Value, page: &'a Url) -> impl Iterator<Item = &'a Value> {
    let is_to =
        |link: &&Value| link["object"]["url"].as_str().and_then(|url| Url::parse(url).ok()).as_ref() == Some(page);
    links.as_array().into_iter().flatten().filter(is_to)
}

fn web_link(link: &Value) -> String {
    or_dash(link) + if is_of_app(link) { ", made by another app" } else { "" }
}

/// Whether `link` to a web page has what only an app gives it, such as Confluence for a page that mentions the issue. A
/// link that `link_url` makes in its place has none of that.
fn is_of_app(link: &Value) -> bool {
    ["globalId", "relationship"].iter().any(|name| link[name].as_str().is_some_and(|value| !value.is_empty()))
}

/// The issue `key` with its links, and what a link shows of it.
fn with_links(client: &Client<'_>, key: &str) -> Result<Value, Failure> {
    let found = client.get(&["rest", "api", "2", "issue", key], &[("fields", "summary,status,issuelinks")], "key");
    // The answer of Jira does not say which one it does not have.
    found.map_err(|failure| failure.and(&format!("asked for issue {key}")))
}

/// The links of `issue` to the issue `key`.
fn to<'a>(issue: &'a Value, key: &'a Value) -> impl Iterator<Item = &'a Value> {
    issue["fields"]["issuelinks"].as_array().into_iter().flatten().filter(move |link| side(link).1["key"] == *key)
}

/// What the issue that has `link` does to the other one, and that one.
fn side(link: &Value) -> (Relation, &Value) {
    let (phrase, other) =
        if link["outwardIssue"].is_object() { ("outward", "outwardIssue") } else { ("inward", "inwardIssue") };
    (Relation::of(&link["type"], phrase), &link[other])
}

/// What links of one type read as from one of their sides.
struct Relation {
    phrase: String,
    /// The name of the type.
    kind: String,
}

impl Relation {
    fn of(kind: &Value, side: &str) -> Self {
        Self { phrase: text(&kind[side]), kind: text(&kind["name"]) }
    }

    /// Clear also if several types have the phrase.
    fn full(&self) -> String {
        format!("{} ({})", self.phrase, self.kind)
    }

    /// With the name of the type if `wanted` has it.
    fn as_in(&self, wanted: &str) -> String {
        if is_same(&self.phrase, wanted) { self.phrase.clone() } else { self.full() }
    }
}

/// Those of `all` that `wanted` means. It is a phrase, or one with the name of its type as `full` gives it. One in the same
/// capitals goes before the others.
fn meant<'a, T>(all: &'a [(T, Relation)], wanted: &str) -> Vec<&'a (T, Relation)> {
    let ways: [&dyn Fn(&Relation) -> bool; 4] =
        [&|one| one.phrase == wanted, &|one| one.full() == wanted, &|one| is_same(&one.phrase, wanted), &|one| {
            is_same(&one.full(), wanted)
        }];
    let found = ways.iter().map(|is| all.iter().filter(|(_, one)| is(one)).collect::<Vec<_>>());
    found.into_iter().find(|found| !found.is_empty()).unwrap_or_default()
}

/// Refuses `wanted`, which means all of `found`.
fn open<T>(wanted: &str, found: &[&(T, Relation)]) -> Failure {
    let all: Vec<_> = found.iter().map(|(_, one)| format!("\"{}\"", one.full())).collect();
    Failure::refused(format!("several relations read as {wanted:?}; give one of these: {}", all.join(", ")))
}

fn is_same(phrase: &str, relation: &str) -> bool {
    phrase.to_lowercase() == relation.to_lowercase()
}
