use std::str::FromStr;

/// Characters in one part. Some tools that run commands for an agent cut their output not far above this.
const SIZE: usize = 20_000;
/// More characters of one value in a list are only counted.
pub const LONGEST_VALUE: usize = 200;
/// More sections than this are listed by their upper levels only.
const MOST_SECTIONS: usize = 40;

#[derive(Clone)]
pub enum Part {
    Number(usize),
    All,
}

impl FromStr for Part {
    type Err = &'static str;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.parse() {
            Ok(number) if number > 0 => Ok(Part::Number(number)),
            _ if text == "all" => Ok(Part::All),
            _ => Err("give a number from 1, or all"),
        }
    }
}

/// An issue or a page as text.
pub struct Long {
    pub what: &'static str,
    /// Printed with every part.
    pub head: String,
    pub body: String,
    /// The body has Markdown headings to list.
    pub markdown: bool,
}

pub struct Output {
    pub text: String,
    /// For stderr.
    pub note: Option<String>,
}

pub fn choose(long: &Long, part: Option<&Part>) -> Result<Output, String> {
    let parts = split(long.body.trim_end_matches('\n'), SIZE);
    let (what, count) = (long.what, parts.len());
    let number = match part {
        None => Some(1),
        Some(Part::Number(number)) if *number > count => {
            return Err(format!("the {what} has {count} part{}", if count == 1 { "" } else { "s" }));
        }
        Some(Part::Number(number)) => Some(*number),
        Some(Part::All) => None,
    };
    let Some(number) = number.filter(|_| count > 1) else {
        return Ok(Output { text: format!("{}{}", long.head, long.body), note: None });
    };
    // A pipe into grep hides the last line of the text, and then a search seems to have covered everything.
    let note = part.is_none().then(|| {
        format!("note: this is part 1 of {count} of the {what}, so a search of it misses the rest; --part all prints everything")
    });
    let next = if number == count { ", the last".to_owned() } else { format!("; the next is --part {}", number + 1) };
    let sections = if long.markdown { sections(&parts) } else { String::new() };
    let body = parts[number - 1].trim_matches('\n');
    let place = format!("part {number} of {count}");
    Ok(Output { text: format!("{}[{place}]\n{body}\n\n[{place}{next}{sections}]\n", long.head), note })
}

/// `value` from its character `start` on, as far as it fits in a line of a list. Says how much is missing on each side.
pub fn cut(value: &str, start: usize) -> String {
    let shown: String = value.chars().skip(start).take(LONGEST_VALUE).collect();
    let rest = value.chars().count().saturating_sub(start + LONGEST_VALUE);
    let missing = |count| if count == 0 { String::new() } else { format!("[characters cut: {count}]") };
    format!("{}{shown}{}", missing(start), missing(rest))
}

/// The headings with the number of the part they are in.
fn sections(parts: &[&str]) -> String {
    let mut found: Vec<(usize, String)> = Vec::new();
    let mut fence: Option<&str> = None;
    for (index, part) in parts.iter().enumerate() {
        for line in part.lines() {
            let line = line.strip_prefix("> ").unwrap_or(line);
            let ticks = &line.trim_start()[..line.trim_start().bytes().take_while(|b| *b == b'`').count()];
            match fence {
                Some(open) if ticks.len() >= open.len() && line.trim() == ticks => fence = None,
                Some(_) => {}
                None if ticks.len() >= 3 => fence = Some(ticks),
                None => {
                    let level = line.bytes().take_while(|b| *b == b'#').count();
                    if let (1..=6, Some(title)) = (level, line[level..].strip_prefix(' ')) {
                        found.push((level, format!("{} {title}", index + 1)));
                    }
                }
            }
        }
    }
    let upto = |deepest: usize| found.iter().filter(move |(level, _)| *level <= deepest).map(|(_, text)| text.as_str());
    let deepest = (1..=6).rev().find(|deepest| (1..=MOST_SECTIONS).contains(&upto(*deepest).count()));
    deepest.map_or(String::new(), |deepest| {
        format!(". Sections by part: {}", upto(deepest).collect::<Vec<_>>().join(", "))
    })
}

/// Cuts `text` into slices of at most `size` characters that together are the text.
fn split(text: &str, size: usize) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while let Some((limit, _)) = rest.char_indices().nth(size) {
        let window = &rest[..limit];
        let after = |end: &str| window.rfind(end).map(|at| at + end.len()).filter(|at| *at > limit / 2);
        let cut = after("\n\n").or_else(|| after("\n>\n")).or_else(|| after("\n")).unwrap_or(limit);
        let (part, next) = rest.split_at(before_headings(&window[..cut]).unwrap_or(limit));
        parts.push(part);
        rest = next;
    }
    parts.push(rest);
    parts
}

/// Where `part` ends without the headings at its end. `None` if it has nothing else.
fn before_headings(part: &str) -> Option<usize> {
    let mut end = part.len();
    loop {
        let text = part[..end].trim_end_matches(['\n', '>', ' ']);
        let line = text.rfind('\n').map_or(0, |at| at + 1);
        if !text[line..].trim_start_matches("> ").starts_with('#') {
            return Some(end);
        }
        end = line;
        if end == 0 {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(text: &str, size: usize, expected: &[&str]) {
        let parts = split(text, size);
        assert_eq!(parts, expected);
        assert_eq!(parts.concat(), text);
        assert!(parts.iter().all(|part| part.chars().count() <= size));
    }

    #[test]
    fn a_text_that_fits_is_one_part() {
        check("", 5, &[""]);
        check("abcde", 5, &["abcde"]);
        check("가나다라마", 5, &["가나다라마"]);
    }

    #[test]
    fn a_cut_is_at_a_paragraph_if_one_ends_in_the_second_half() {
        check("aaa\n\nbbb\nc\n\nddd", 13, &["aaa\n\nbbb\nc\n\n", "ddd"]);
        check("a\n\nbbbbb\nbbbbb\nbb", 12, &["a\n\nbbbbb\n", "bbbbb\nbb"]);
        check("a\n\nbbbbbbbbbbbbbbb", 8, &["a\n\nbbbbb", "bbbbbbbb", "bb"]);
        check("가나다\n\n라마바사아", 8, &["가나다\n\n", "라마바사아"]);
    }

    /// The bodies of an issue have `> ` before each line.
    #[test]
    fn a_body_in_a_quote_is_cut_like_another() {
        check("> aaa\n>\n> bbb\n> c\n>\n> ddd", 24, &["> aaa\n>\n> bbb\n> c\n>\n", "> ddd"]);
        check("> aaaaaa\n>\n> # B\n>\n> ccc", 22, &["> aaaaaa\n>\n", "> # B\n>\n> ccc"]);
        check("> aaaaaa\n\n[1] b\n> c\n>\n> dd", 24, &["> aaaaaa\n\n[1] b\n> c\n>\n", "> dd"]);
        let parts = ["> # A\n>\n> ```\n> # no\n> ```\n\n[1] b\n", "> ## C\n> > # D"];
        assert_eq!(sections(&parts), ". Sections by part: 1 A, 2 C");
    }

    /// The list of sections would else lead to a part that has only the title.
    #[test]
    fn a_heading_goes_with_what_follows_it() {
        check("aaaaaa\n\n# B\n\n## C\n\nccc", 20, &["aaaaaa\n\n", "# B\n\n## C\n\nccc"]);
        check("# A\n\nbbbbbbbb", 8, &["# A\n\nbbb", "bbbbb"]);
    }

    #[test]
    fn the_line_break_at_the_end_makes_no_part() {
        let long = |length| Long { what: "page", head: "H\n".into(), body: "x".repeat(length) + "\n", markdown: true };
        for part in [None, Some(&Part::All)] {
            let output = choose(&long(SIZE), part).expect("a part");
            assert_eq!((output.text.len(), output.note), (SIZE + 3, None));
        }
        let output = choose(&long(SIZE + 1), Some(&Part::Number(2))).expect("a part");
        assert_eq!(output.text, "H\n[part 2 of 2]\nx\n\n[part 2 of 2, the last]\n");
        assert!(choose(&long(SIZE + 1), Some(&Part::Number(3))).is_err());
    }

    #[test]
    fn sections_are_the_headings_outside_code() {
        let parts = ["# A\n\n```sh\n# no\n````\n\n## B {#b}\n", "x\n#no\n#", "### C"];
        assert_eq!(sections(&parts), ". Sections by part: 1 A, 1 B {#b}, 3 C");
        assert_eq!(sections(&["```\n# a", "# b\n```\n# C"]), ". Sections by part: 2 C");
        assert_eq!(sections(&["no headings"]), "");
        let many = format!("# A\n{}# B", "## x\n".repeat(MOST_SECTIONS));
        assert_eq!(sections(&[&many]), ". Sections by part: 1 A, 1 B");
        assert_eq!(sections(&[&"# x\n".repeat(MOST_SECTIONS + 1)]), "");
    }

    #[test]
    fn any_text_is_cut_without_loss() {
        let text = "# 가\n\n나 다\n라\n\n\n## b\n\n```\nx\n\ny\n```\n\n".repeat(40);
        for size in 1..60 {
            let parts = split(&text, size);
            assert_eq!(parts.concat(), text, "{size}");
            assert!(parts.iter().all(|part| (1..=size).contains(&part.chars().count())), "{size}");
        }
    }

    #[test]
    fn random_texts_are_cut_without_loss() {
        const PIECES: &[&str] = &[
            "a",
            "가",
            "😀",
            "e\u{301}",
            " ",
            "\n",
            "\n\n",
            "\n\n\n",
            "\r\n",
            "#",
            "# ",
            "\n# b",
            "```",
            "words of a line",
        ];
        let mut state = 1_u64;
        let mut next = |count: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % count
        };
        for _ in 0..20_000 {
            let text: String = (0..next(40)).map(|_| PIECES[next(PIECES.len())]).collect();
            let size = 1 + next(30);
            let parts = split(&text, size);
            assert_eq!(parts.concat(), text, "{size}");
            let is_fine = |part: &&str| (1..=size).contains(&part.chars().count());
            assert!(text.is_empty() || parts.iter().all(is_fine), "{size} {text:?} {parts:?}");
        }
    }
}
