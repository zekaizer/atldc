//! Finds where the links into the text go: to its footnotes, its headings and its anchors.

use std::collections::{HashMap, HashSet};
use std::mem::take;

use super::trim;
use crate::Lost;
use crate::model::{Block, Inline, Style, Target, plain};
use crate::svg::percent_decoded;

/// The bytes in the name of a heading or an anchor. Each link has the name, so many links to a long one would be too much.
const LONGEST: usize = 200;

/// Calls `f` with each line of the text in its order, and with whether it is a heading.
fn each_line(blocks: &mut [Block], f: &mut dyn FnMut(&mut Vec<Inline>, bool)) {
    for block in blocks {
        match block {
            Block::Paragraph(line) | Block::Plain(line) => f(line, false),
            Block::Heading(_, line) => f(line, true),
            Block::Quote(blocks) => each_line(blocks, f),
            Block::Callout { title, body, .. } => {
                f(title, false);
                each_line(body, f);
            }
            Block::List { items, .. } | Block::Footnotes(items) => items.iter_mut().for_each(|item| each_line(item, f)),
            Block::Tasks(tasks) => tasks.iter_mut().for_each(|task| each_line(&mut task.body, f)),
            Block::Table { header, rows, .. } => {
                header.iter_mut().chain(rows).flatten().for_each(|cell| f(cell, false));
            }
            Block::Code { .. } | Block::Rule => {}
        }
    }
}

/// Reads the footnotes as this crate writes them: links in raised text to the anchors of a list at the end, all in
/// their order.
pub fn footnotes(blocks: &mut Vec<Block>) {
    let [.., Block::Rule, Block::List { ordered: true, items }] = &blocks[..] else { return };
    let is_note = |(i, item): (usize, &Vec<Block>)| {
        let name = format!("fn{}", i + 1);
        matches!(item.first(), Some(Block::Paragraph(line)) if matches!(line.first(), Some(Inline::Anchor(anchor)) if *anchor == name))
    };
    if !items.iter().enumerate().all(is_note) {
        return;
    }
    let count = items.len();
    let mut found = Vec::new();
    each_line(blocks, &mut |line, _| references(line, false, &mut found));
    let mut next = 1;
    for number in found {
        match number {
            Some(number) if number <= next => next = next.max(number + 1),
            _ => return,
        }
    }
    if next != count + 1 {
        return;
    }
    let mut seen = HashSet::new();
    each_line(blocks, &mut |line, _| refer(line, &mut seen));
    let Some(Block::List { items, .. }) = blocks.pop() else { return };
    blocks.pop();
    let note = |mut item: Vec<Block>| {
        if let Some(Block::Paragraph(line)) = item.first_mut() {
            line.remove(0);
            trim(line);
        }
        item
    };
    blocks.push(Block::Footnotes(items.into_iter().map(note).collect()));
}

/// The number of the footnote that a link goes to.
fn note(inline: &Inline) -> Option<usize> {
    let Inline::Link { to: Target::Anchor(name), .. } = inline else { return None };
    name.strip_prefix("fn")?.parse().ok()
}

/// The numbers of the notes that the line refers to. `None` is a link that is no such reference.
fn references(line: &[Inline], is_raised: bool, found: &mut Vec<Option<usize>>) {
    for inline in line {
        match inline {
            Inline::Styled(style, line) => references(line, is_raised || matches!(style, Style::Superscript), found),
            Inline::Link { content, title, .. } => {
                if let Some(number) = note(inline) {
                    let is_own = is_raised && title.is_empty() && plain(content) == number.to_string();
                    found.push(is_own.then_some(number));
                }
            }
            _ => {}
        }
    }
}

fn refer(line: &mut [Inline], seen: &mut HashSet<usize>) {
    for inline in line {
        let number = match inline {
            Inline::Styled(Style::Superscript, line) if line.len() == 1 => note(&line[0]),
            _ => note(inline),
        };
        if let Some(number) = number {
            *inline = Inline::Footnote { number, first: seen.insert(number) };
        } else if let Inline::Styled(_, line) = inline {
            refer(line, seen);
        }
    }
}

/// Finds the headings and the anchors that the links into the text go to, and takes out what has no link.
pub fn targets(blocks: &mut Vec<Block>, lost: &mut Lost) {
    let mut wanted = HashSet::new();
    each_line(blocks, &mut |line, _| names(line, &mut wanted));
    let mut anchors = HashMap::new();
    let mut headings: HashMap<String, (String, usize)> = HashMap::new();
    let mut earlier: HashMap<String, usize> = HashMap::new();
    each_line(blocks, &mut |line, is_heading| {
        let text = plain(line).trim().to_owned();
        let count = earlier.entry(text.clone()).or_default();
        retain_anchors(line, &mut |name| {
            let key = key(name);
            // This is how this crate writes a link to one of several headings with the same text.
            if is_heading && name.strip_prefix("Zheading").is_some_and(|number| number.parse::<usize>().is_ok()) {
                headings.entry(key).or_insert((text.clone(), *count));
                return false;
            }
            let shown = shown(name).filter(|_| wanted.contains(&key));
            if let Some(shown) = &shown {
                name.clone_from(anchors.entry(key).or_insert(shown.clone()));
            } else {
                lost.add("anchor");
            }
            shown.is_some()
        });
        if is_heading {
            headings.entry(key(&text)).or_insert((text, *count));
            *count += 1;
        }
    });
    each_line(blocks, &mut |line, _| *line = resolve(take(line), &anchors, &headings, lost));
    remove_empty(blocks);
}

/// Takes out the anchors for which `is_wanted` is false.
fn retain_anchors(line: &mut Vec<Inline>, is_wanted: &mut dyn FnMut(&mut String) -> bool) {
    line.retain_mut(|inline| match inline {
        Inline::Anchor(name) => is_wanted(name),
        Inline::Styled(_, line) | Inline::Link { content: line, .. } => {
            retain_anchors(line, is_wanted);
            true
        }
        _ => true,
    });
}

/// The names of the links into the text, as `key` has them.
fn names(line: &[Inline], found: &mut HashSet<String>) {
    for inline in line {
        match inline {
            Inline::Link { to: Target::Anchor(name), .. } => _ = found.insert(key(name)),
            Inline::Styled(_, line) => names(line, found),
            _ => {}
        }
    }
}

/// A name without what the server takes out of the name of an anchor or a heading. It does not do so in a link.
fn key(name: &str) -> String {
    let name = String::from_utf8_lossy(&percent_decoded(name)).into_owned();
    name.replace(|c: char| c.is_whitespace() || "-_[]*^~+|".contains(c), "")
}

/// The name of an anchor in the Markdown. `markdown_to_wiki` writes `a-b` as `aZ2dZb`.
fn shown(name: &str) -> Option<String> {
    let mut shown = String::new();
    let mut rest = name;
    while let Some((before, after)) = rest.split_once('Z') {
        let code = after.split_once('Z').filter(|(code, _)| !code.contains(|c: char| c.is_ascii_uppercase()));
        let character =
            code.and_then(|(code, rest)| Some((char::from_u32(u32::from_str_radix(code, 16).ok()?)?, rest)));
        shown += before;
        shown.push(character.map_or('Z', |(character, _)| character));
        rest = character.map_or(after, |(_, rest)| rest);
    }
    shown += rest;
    let is_safe = |name: &str| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "-_.".contains(c));
    [shown, name.replace(char::is_whitespace, "")].into_iter().find(|name| is_safe(name) && name.len() <= LONGEST)
}

fn resolve(
    line: Vec<Inline>,
    anchors: &HashMap<String, String>,
    headings: &HashMap<String, (String, usize)>,
    lost: &mut Lost,
) -> Vec<Inline> {
    let mut resolved = Vec::new();
    for inline in line {
        match inline {
            Inline::Link { to: Target::Anchor(name), title, content } => {
                let key = key(&name);
                let to = match (anchors.get(&key), headings.get(&key)) {
                    (Some(name), _) => Ok(Target::Anchor(name.clone())),
                    (_, Some((text, _))) if text.len() > LONGEST => Err("link to a long heading"),
                    (_, Some((text, earlier))) => Ok(Target::Heading { text: text.clone(), earlier: *earlier }),
                    _ => Err("link to a missing heading"),
                };
                match to {
                    Ok(to) => resolved.push(Inline::Link { to, title, content }),
                    Err(what) => {
                        lost.add(what);
                        if !title.is_empty() {
                            lost.add("link title");
                        }
                        resolved.extend(content);
                    }
                }
            }
            Inline::Styled(style, line) => {
                resolved.push(Inline::Styled(style, resolve(line, anchors, headings, lost)));
            }
            inline => resolved.push(inline),
        }
    }
    resolved
}

/// Removes the lines and the tables that had only anchors.
fn remove_empty(blocks: &mut Vec<Block>) {
    blocks.retain_mut(|block| match block {
        Block::Paragraph(line) | Block::Heading(_, line) => {
            trim(line);
            !line.is_empty()
        }
        Block::Quote(blocks) | Block::Callout { body: blocks, .. } => {
            remove_empty(blocks);
            true
        }
        Block::List { items, .. } | Block::Footnotes(items) => {
            items.iter_mut().for_each(remove_empty);
            true
        }
        Block::Tasks(tasks) => {
            tasks.iter_mut().for_each(|task| remove_empty(&mut task.body));
            true
        }
        Block::Table { header, rows, .. } => !rows.is_empty() || header.iter().flatten().any(|cell| !cell.is_empty()),
        _ => true,
    });
}
