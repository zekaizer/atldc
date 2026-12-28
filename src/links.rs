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
    let phrases: Vec<_> = kinds
        .flat_map(|kind| {
            let [outward, inward] = [text(&kind["outward"]), text(&kind["inward"])];
            // A type can have one phrase for both directions.
            let inward = Some((kind, false, inward)).filter(|(.., inward)| *inward != outward);
            [Some((kind, true, outward)), inward].into_iter().flatten()
        })
        .collect();
    let named = |is: &dyn Fn(&str) -> bool| phrases.iter().filter(|(.., phrase)| is(phrase)).collect::<Vec<_>>();
    let mut found = named(&|phrase| phrase == relation);
    if found.is_empty() {
        found = named(&|phrase| is_same(phrase, relation));
    }
    let [(kind, is_outward, phrase)] = found[..] else {
        return Err(Failure::refused(if found.is_empty() {
            let all: Vec<_> = phrases.iter().map(|(.., phrase)| phrase.as_str()).collect();
            format!("no link reads as {relation:?}; there are: {}", all.join(", "))
        } else {
            let kinds: Vec<_> = found.iter().map(|(kind, ..)| text(&kind["name"])).collect();
            format!("links of several types read as {relation:?}: {}", kinds.join(", "))
        }));
    };
    let name = jira::name(&issue);
    let url = client.url(&["browse", &text(key)]);
    // Jira answers a second request for the same link as the first one, and makes nothing.
    let is_known = |link: &&Value| link["type"]["name"] == kind["name"] && side(link).0 == *phrase;
    if let Some(known) = to(&issue, other_key).find(is_known) {
        let name = format!("{name}, which has this link already: {}", or_dash(known));
        return Ok(Steps { name, url, steps: Vec::new() });
    }
    // The outward phrase is what the inward issue does.
    let (inward, outward) = if *is_outward { (key, other_key) } else { (other_key, key) };
    let body = json!({
        "type": {"name": kind["name"]}, "inwardIssue": {"key": inward}, "outwardIssue": {"key": outward}
    });
    let request = Request::act(client.url(&["rest", "api", "2", "issueLink"]), body, Value::is_null);
    Ok(Steps { name, url, steps: vec![(format!("Link: - -> {phrase} {}\n", or_dash(&other)), request)] })
}

/// Removes the link of the issue `key` to `other` that reads as `relation`.
pub fn unlink(client: &Client<'_>, key: &str, relation: &str, other: &str) -> Result<Steps, Failure> {
    let issue = with_links(client, key)?;
    let name = jira::name(&issue);
    // There can be one in each direction, with the same phrase for both.
    let steps: Vec<_> = to(&issue, &json!(other))
        .filter(|link| is_same(&side(link).0, relation))
        .map(|link| {
            let url = client.url(&["rest", "api", "2", "issueLink", &text(&link["id"])]);
            (format!("Link: {} -> -\n", or_dash(link)), Request::delete(url))
        })
        .collect();
    if steps.is_empty() {
        let all = plain(&issue["fields"]["issuelinks"]);
        let all = all.map_or("it has no links".to_owned(), |all| format!("it has: {all}"));
        return Err(Failure::refused(format!("{name} has no link {relation:?} {other}; {all}")));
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
        let name = format!("{name}, which has this link already: {}", or_dash(known));
        return Ok(Steps { name, url, steps: Vec::new() });
    }
    if let Some(other) = known.first() {
        let advice = "remove that with issue unlink-url to give it another title";
        return Err(Failure::refused(format!("{name} has a link to it already: {}; {advice}", or_dash(other))));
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
            (format!("Web link: {} -> -\n", or_dash(link)), Request::delete(url))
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
fn side(link: &Value) -> (String, &Value) {
    let (phrase, other) =
        if link["outwardIssue"].is_object() { ("outward", "outwardIssue") } else { ("inward", "inwardIssue") };
    (text(&link["type"][phrase]), &link[other])
}

fn is_same(phrase: &str, relation: &str) -> bool {
    phrase.to_lowercase() == relation.to_lowercase()
}
