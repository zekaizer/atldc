//! Repeats pieces of what the targets found, and shows those for which the time grows with the square of the length.
//!
//! `cargo run --release --example slow -- [SECONDS]`

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use arbitrary::{Arbitrary, Unstructured};
use dc_markup::{Macros, markdown_to_storage, markdown_to_wiki, storage_to_markdown, wiki_to_markdown};
use dc_markup_fuzz::markdown::Markdown;
use dc_markup_fuzz::storage::{Page, Storage};
use dc_markup_fuzz::wiki::Wiki;
use url::Url;

#[path = "../../tests/common/mod.rs"]
mod common;

const LENGTH: usize = 10_000;

fn write(text: &str) {
    let _ = markdown_to_storage(
        text,
        &|_| Some(b"<svg/>".to_vec()),
        &|_| Some(Ok("<svg/>".to_owned())),
        &Macros::new(),
        &common::THEME,
    );
}

fn read(text: &str) {
    let base = Url::parse("https://wiki.example.com").expect("URL");
    let _ = storage_to_markdown(text, &base, "DEV", &|_| None, &Macros::new(), &|_| None, &common::THEME);
}

fn write_wiki(text: &str) {
    let _ = markdown_to_wiki(text, &|_| Some(b"<svg/>".to_vec()), &|_| Some(Ok("<svg/>".to_owned())), &common::THEME);
}

fn read_wiki(text: &str) {
    wiki_to_markdown(text, &["a.png", "b.svg", "c d.pdf"], &|_| None, &common::THEME);
}

/// The best of three, as other programs make the processor slower too.
fn time(convert: fn(&str), text: &str) -> Duration {
    (0..3).map(|_| common::time(|| convert(text))).min().unwrap_or_default()
}

/// How the time grows from a length to the double of it. `None` is what is fast, or grows as the length.
fn growth(convert: fn(&str), repeated: impl Fn(usize) -> String) -> Option<(f64, Duration)> {
    if common::time(|| convert(&repeated(LENGTH))) < Duration::from_millis(5) {
        return None;
    }
    let ratio = |length: usize| {
        let (short, long) = (time(convert, &repeated(length)), time(convert, &repeated(2 * length)));
        (long.as_secs_f64() / short.as_secs_f64(), long)
    };
    // Another program can make one of them look slow, but not all.
    let mut last = None;
    for length in [LENGTH, 2 * LENGTH, 4 * LENGTH] {
        last = Some(ratio(length)).filter(|(ratio, _)| *ratio > 2.9);
        last?;
    }
    last
}

fn main() {
    let seconds = std::env::args().nth(1).and_then(|value| value.parse().ok());
    let end = Instant::now() + Duration::from_secs(seconds.unwrap_or(60));
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus");
    let inputs = |target: &str| -> Vec<Vec<u8>> {
        let files = fs::read_dir(corpus.join(target)).into_iter().flatten().flatten().map(|entry| entry.path());
        files.filter_map(|path| fs::read(path).ok()).filter(|bytes| bytes.len() < 4096).collect()
    };
    let raw =
        |target: &str| inputs(target).into_iter().filter_map(|bytes| String::from_utf8(bytes).ok()).collect::<Vec<_>>();
    let mut markdown = raw("write_raw");
    markdown.extend(
        inputs("write").iter().filter_map(|bytes| Some(Markdown::arbitrary(&mut Unstructured::new(bytes)).ok()?.0)),
    );
    let mut storage = raw("read_raw");
    for bytes in inputs("read") {
        let bytes = bytes.get(4..).unwrap_or_default();
        storage.extend(Page::arbitrary(&mut Unstructured::new(bytes)).map(|page| page.0));
        storage.extend(Storage::arbitrary(&mut Unstructured::new(bytes)).map(|page| page.0));
    }
    let mut wiki = raw("wiki_read_raw");
    wiki.extend(
        inputs("wiki_read").iter().filter_map(|bytes| Some(Wiki::arbitrary(&mut Unstructured::new(bytes)).ok()?.0)),
    );
    let kinds: [(&str, &[String], fn(&str)); 4] = [
        ("markdown", &markdown, write),
        ("storage", &storage, read),
        ("markdown for wiki", &markdown, write_wiki),
        ("wiki", &wiki, read_wiki),
    ];

    let mut state = 1_u64;
    let mut next = |count: usize| {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as usize % count.max(1)
    };
    let mut seen = HashSet::new();
    while Instant::now() < end {
        let (name, texts, convert) = kinds[next(kinds.len())];
        let Some(text) = texts.get(next(texts.len())) else { continue };
        let chars: Vec<char> = text.chars().collect();
        let (start, length) = (next(chars.len()), 1 + next(24));
        let piece: String = chars[start..chars.len().min(start + length)].iter().collect();
        if piece.is_empty() || !seen.insert((name, piece.clone())) {
            continue;
        }
        let show = |found: Option<(f64, Duration)>, text: &str| {
            if let Some((ratio, time)) = found {
                println!("{ratio:.1} {time:?} {name} {text:?}");
            }
        };
        let repeat = |piece: &str, length: usize| piece.repeat(length / piece.len() + 1);
        if name != "storage" {
            show(growth(convert, |length| repeat(&piece, length)), &piece);
            continue;
        }
        // Text of a page in one paragraph, and the elements of a small one.
        let escaped = quick_xml::escape::escape(&piece).into_owned();
        show(growth(convert, |length| format!("<p>{}</p>", repeat(&escaped, length))), &piece);
        if text.len() < 400 {
            show(growth(convert, |length| repeat(text, length)), text);
        }
    }
    println!("{} pieces", seen.len());
}
