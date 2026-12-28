#![no_main]

use dc_markup_fuzz::check;
use dc_markup_fuzz::markdown::Markdown;
use dc_markup_fuzz::storage::{Page, Storage};

#[derive(Debug, arbitrary::Arbitrary)]
struct Input {
    body: Body,
    edits: Vec<(u8, Edit)>,
}

#[derive(Debug, arbitrary::Arbitrary)]
enum Body {
    Page(Page),
    Any(Storage),
}

/// Of the line that the number before it chooses.
#[derive(Debug, arbitrary::Arbitrary)]
enum Edit {
    Remove,
    Repeat,
    /// To the end.
    Move,
    Word,
    Shorten,
    /// Takes the backslash of a bracket out, or puts one there.
    Escape,
    Insert(Markdown),
}

fn edited(markdown: &str, edits: &[(u8, Edit)]) -> String {
    let mut lines: Vec<String> = markdown.split('\n').map(str::to_owned).collect();
    for (at, edit) in edits.iter().take(4) {
        let at = usize::from(*at) % lines.len();
        match edit {
            Edit::Remove if lines.len() > 1 => drop(lines.remove(at)),
            Edit::Remove => {}
            Edit::Repeat => lines.insert(at, lines[at].clone()),
            Edit::Move => {
                let line = lines.remove(at);
                lines.push(line);
            }
            Edit::Word => lines[at] += " word",
            Edit::Shorten => {
                let end = lines[at].rfind(' ').unwrap_or(lines[at].len());
                lines[at].truncate(end);
            }
            Edit::Escape if lines[at].contains("\\[") => lines[at] = lines[at].replacen("\\[", "[", 1),
            Edit::Escape => lines[at] = lines[at].replacen('[', "\\[", 1),
            Edit::Insert(Markdown(text)) => lines.insert(at, format!("\n{text}\n")),
        }
    }
    lines.join("\n")
}

libfuzzer_sys::fuzz_target!(|input: Input| {
    let (Body::Page(Page(storage)) | Body::Any(Storage(storage))) = &input.body;
    check::unchanged_stays(storage);
    check::change_shows(storage, |markdown| edited(markdown, &input.edits));
});
