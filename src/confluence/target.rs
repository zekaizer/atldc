//! The page that a call names, by its id or by one of its URLs.

use percent_encoding::percent_decode_str;
use url::Url;

use crate::http::Failure;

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

#[cfg(test)]
mod tests {
    use dc_markup::{Macros, storage_to_markdown};

    use super::*;
    use crate::theme;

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
