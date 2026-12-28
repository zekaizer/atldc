//! Writes the model as Markdown, which `parse` reads as the same model.

use std::collections::{BTreeSet, HashMap, HashSet};

use crate::diagram::Diagrams;
use crate::markdown::{
    Line, Part, Piece, Role, Shape, document, fence, heading_names, item, join, like_anchors, line, note, other_sign,
    quote, table,
};
use crate::model::{Block, Cell, Inline, Source, Target, Task, lines, plain};
use crate::read::relative_url;
use crate::theme::Images;
use crate::{Converted, Files, Lost};

/// `limits` is for the images without a width that a write would make.
pub fn write(blocks: &[Block], file: Files<'_>, limits: Option<Images>, lost: Lost) -> Converted {
    let mut all = Vec::new();
    lines(blocks, &mut all);
    let headings = all.iter().filter(|(is_heading, _)| *is_heading).map(|(_, line)| plain(line).trim().to_owned());
    let headings: Vec<String> = headings.collect();
    let mut earlier: HashMap<&String, usize> = HashMap::new();
    let mut names = HashMap::new();
    for (text, name) in headings.iter().zip(heading_names(&headings)) {
        let count = earlier.entry(text).or_default();
        names.insert((text.clone(), *count), name);
        *count += 1;
    }
    let has_notes = matches!(blocks.last(), Some(Block::Footnotes(_)));
    let mut writer = Writer {
        file,
        files: BTreeSet::new(),
        users: BTreeSet::new(),
        diagrams: Diagrams::new(file, limits),
        names,
        has_notes,
        targets: HashSet::new(),
        like_anchors: Vec::new(),
        lost,
    };
    let text = document(&writer.blocks(blocks, Role::Paragraph));
    let Writer { files, users, diagrams, targets, like_anchors, mut lost, .. } = writer;
    like_anchors.iter().filter(|name| targets.contains(*name)).for_each(|_| lost.add("text like an anchor"));
    Converted { text, lost, files, as_code: diagrams.names, users }
}

struct Writer<'a> {
    file: Files<'a>,
    /// The names of the attached images whose files the text shows.
    files: BTreeSet<String>,
    /// As in `Body`.
    users: BTreeSet<String>,
    diagrams: Diagrams<'a>,
    /// What a link to a heading needs, by what the heading says and how many earlier ones say the same.
    names: HashMap<(String, usize), String>,
    has_notes: bool,
    /// The names in the links into the text.
    targets: HashSet<String>,
    /// The names that texts have as anchors have them.
    like_anchors: Vec<String>,
    lost: Lost,
}

impl Writer<'_> {
    /// `role` is that of a paragraph that comes first.
    fn blocks(&mut self, blocks: &[Block], role: Role) -> Vec<Part> {
        let mut parts = Vec::new();
        for block in blocks {
            self.block(&mut parts, block, role);
        }
        parts
    }

    fn block(&mut self, parts: &mut Vec<Part>, block: &Block, role: Role) {
        let (shape, text) = match block {
            Block::Paragraph(line) | Block::Plain(line) if let Some(text) = self.code_of(line) => (Shape::Code, text),
            Block::Paragraph(line) | Block::Plain(line) => {
                (Shape::Paragraph, self.line(line, if parts.is_empty() { role } else { Role::Paragraph }))
            }
            Block::Heading(level, line) => {
                let line = self.line(line, Role::Heading);
                let marks = "#".repeat(usize::from(*level));
                (Shape::Heading, if line.is_empty() { line } else { format!("{marks} {line}") })
            }
            Block::Code { language, text } => {
                (Shape::Code, fence(language.as_deref().unwrap_or_default(), &format!("{text}\n")))
            }
            Block::Quote(blocks) => (Shape::Quote, quote(&join(&self.blocks(blocks, Role::Quote), false))),
            Block::Callout { kind, title, body } => {
                let title = self.line(title, Role::Title);
                let title = if title.is_empty() { title } else { format!(" {title}") };
                let body = join(&self.blocks(body, Role::Paragraph), false);
                (Shape::Quote, quote(&format!("[!{}]{title}\n{body}", kind.name())))
            }
            Block::List { ordered, items } => {
                let items = items.iter().map(|item| (String::new(), self.blocks(item, Role::Item)));
                return add_list(parts, *ordered, items.collect());
            }
            Block::Tasks(tasks) => {
                let task = |task: &Task| {
                    let sign = if task.done { " [x]" } else { " [ ]" };
                    (sign.to_owned(), self.blocks(&task.body, Role::Task))
                };
                return add_list(parts, false, tasks.iter().map(task).collect());
            }
            Block::Table { columns, header, rows } => {
                let mut row = |row: &[Cell]| row.iter().map(|cell| self.line(cell, Role::Cell)).collect();
                let header = row(header.as_deref().unwrap_or_default());
                let rows = [header].into_iter().chain(rows.iter().map(|cells| row(cells))).collect();
                (Shape::Table, table(rows, columns))
            }
            Block::Rule => (Shape::Rule, "---".to_owned()),
            Block::Footnotes(notes) => {
                let notes = notes.iter().zip(1..);
                return parts.extend(notes.map(|(text, number)| note(number, &self.blocks(text, Role::Paragraph))));
            }
        };
        if !text.is_empty() {
            parts.push(Part::new(shape, text));
        }
    }

    /// The code block for a paragraph that is only an image drawn from one.
    fn code_of(&mut self, line: &[Inline]) -> Option<String> {
        let [Inline::Image { from: Source::Attachment(name), alt, title, width }] = line else { return None };
        self.diagrams.code(name, [alt, title], *width, &mut self.lost)
    }

    fn line(&mut self, inlines: &[Inline], role: Role) -> String {
        let mut line = Line::new(!matches!(role, Role::Heading | Role::Title | Role::Cell));
        self.add(&mut line, inlines);
        self::line(&line.finish(), role, if self.has_notes { "^" } else { "" })
    }

    fn add(&mut self, line: &mut Line, inlines: &[Inline]) {
        for inline in inlines {
            match inline {
                Inline::Text(text) => {
                    self.like_anchors.extend(like_anchors(text).map(str::to_owned));
                    line.with_space(text);
                }
                Inline::Code(text) => line.code(text),
                Inline::Break => line.line_break(),
                Inline::Styled(style, inner) => {
                    line.start(*style);
                    self.add(line, inner);
                    line.end();
                }
                Inline::Link { to, title, content } => {
                    let to = match to {
                        Target::Url(url) => url.clone(),
                        Target::Anchor(name) => format!("#{name}"),
                        Target::Attachment(name) => format!("attachment:{name}"),
                        Target::Heading { text, earlier } => {
                            let name = self.names.get(&(text.clone(), *earlier));
                            name.map(|name| format!("#{name}")).unwrap_or_default()
                        }
                    };
                    self.targets.extend(to.strip_prefix('#').map(str::to_owned));
                    line.start_titled_link(&to, title);
                    self.add(line, content);
                    line.end();
                }
                Inline::Image { from, alt, title, width } => line.piece(Piece::Image {
                    alt: alt.trim().to_owned(),
                    title: title.clone(),
                    width: *width,
                    target: match from {
                        Source::Url(url) => url.clone(),
                        Source::Attachment(name) => match (self.file)(name) {
                            Some(file) => {
                                self.files.insert(name.clone());
                                relative_url(&file.path)
                            }
                            None => format!("attachment:{name}"),
                        },
                    },
                }),
                Inline::Anchor(name) => line.exactly(&format!("{{#{name}}}")),
                Inline::Mention(name) => {
                    self.users.insert(name.clone());
                    line.piece(Piece::Mention(name.clone()));
                }
                Inline::Macro(shown) => line.exactly(&shown.to_string()),
                Inline::Footnote { number, .. } => line.piece(Piece::Note(*number)),
            }
        }
    }
}

/// Each item is what follows the sign of the list in its marker, and its blocks.
fn add_list(parts: &mut Vec<Part>, is_ordered: bool, items: Vec<(String, Vec<Part>)>) {
    let mut sign = if is_ordered { '.' } else { '-' };
    if let Some(Part { shape: Shape::List { sign: before, next, .. }, .. }) = parts.last()
        && next.is_some() == is_ordered
    {
        sign = other_sign(*before);
    }
    let starts_with_text = matches!(items.first(), Some((_, item)) if matches!(item.first(), Some(Part { shape: Shape::Paragraph | Shape::Heading, .. })));
    let shape = Shape::List {
        sign,
        next: is_ordered.then_some(items.len() as u64 + 1),
        is_tight: true,
        interrupts: starts_with_text,
    };
    let items = items.into_iter().zip(1..).map(|((task, blocks), number)| {
        let marker = if is_ordered { format!("{number}{sign}") } else { format!("{sign}{task}") };
        item(&marker, blocks, true)
    });
    parts.push(Part::new(shape, items.collect::<Vec<_>>().join("\n")));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Align, Kind, Style};
    use crate::parse::parse;

    fn write(blocks: &[Block]) -> String {
        super::write(blocks, &|_| None, None, Lost::default()).text
    }

    /// A fixed sequence, so that each run has the same texts.
    struct Random(u32);

    impl Random {
        fn below(&mut self, end: usize) -> usize {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 16) as usize % end
        }

        fn text(&mut self) -> String {
            const PIECES: &[&str] = &[
                "*", "**", "_", "__", "~", "~~", "`", "``", "```", "[", "]", "](", ")", "(", "!", "![", "[a]", "[a]: ",
                "[^1]", "[ ] ", "[x] ", "[!note]", "<", ">", "<b>", "</b>", "<T>", "<!--", "-->", "<br>", "&", "&amp;",
                "&#42;", ";", "\\", "\\\\", "|", "|300", "#", "# ", " #", "-", "- ", "+ ", "* ", "---", "===", "=",
                "1. ", "1) ", "2. ", "> ", "http://", "www.a.b", "a@b.c", ":", "::", ":-", "/", ".", ",", "\"", "'",
                "$", "$$", "%%", "==", "{#a}", " ", " ", " ", "  ", "\t", "a", "b", "a", "1", "300", "가", "나", "가",
                "①", "。", "\u{200b}", "\u{a0}", "\u{301}", "🙂",
            ];
            let piece = |random: &mut Self| match random.below(PIECES.len() + 2) {
                0 => "https://a.b",
                1 => "<https://a.b>",
                i => PIECES[i - 2],
            };
            (0..self.below(5)).map(|_| piece(self)).collect()
        }

        /// White space alone is no code. At the start of a paragraph a link whose code has `]:` would be a definition.
        fn code(&mut self) -> String {
            let text = self.text().replace(']', ")");
            if text.trim().is_empty() { "a".to_owned() } else { text }
        }

        fn line(&mut self, levels: usize, in_link: bool) -> Vec<Inline> {
            const URLS: &[&str] = &[
                "https://a.b",
                "https://a.b/c_d_e",
                "http://a.b/(c",
                "https://a.b/c)*",
                "https://a.b/?c=d&amp;e",
                "https://a.b/&copy;",
                "mailto:a@b.c",
                "file:///a",
                "https://가.b/",
                "ftp://a.b/~c~",
            ];
            let kinds = if levels == 0 { 5 } else { 9 };
            let inline = |random: &mut Self| match random.below(kinds) {
                0..=2 => Inline::Text(random.text()),
                // At the start of a text code with `]:` in a link would define the target of `[label]`.
                3 => Inline::Code(random.code()),
                4 => Inline::Break,
                5 if !in_link => {
                    let url = URLS[random.below(URLS.len())].to_owned();
                    let content = match random.below(3) {
                        0 => vec![Inline::Text(url.clone())],
                        _ => random.line(levels - 1, true),
                    };
                    let to =
                        if random.below(3) == 0 { Target::Attachment("a (b) c.txt".into()) } else { Target::Url(url) };
                    let title = if random.below(4) == 0 { random.text() } else { String::new() };
                    // A link without a text shows its target.
                    let is_shown = !view_line(&content).trim().is_empty();
                    Inline::Link { to, title, content: if is_shown { content } else { vec![Inline::Text("a".into())] } }
                }
                6 => Inline::Image {
                    from: Source::Attachment("a.png".into()),
                    // `> [![] a](…)](…)` begins a callout.
                    alt: if in_link { "a".into() } else { random.text() },
                    title: String::new(),
                    width: (random.below(2) == 0).then_some(300),
                },
                _ => {
                    const STYLES: &[Style] = &[
                        Style::Strong,
                        Style::Emphasis,
                        Style::Deleted,
                        Style::Strong,
                        Style::Emphasis,
                        Style::Underlined,
                        Style::Subscript,
                        Style::Superscript,
                        Style::Small,
                        Style::Marked,
                    ];
                    Inline::Styled(STYLES[random.below(STYLES.len())], random.line(levels - 1, in_link))
                }
            };
            (0..1 + self.below(4)).map(|_| inline(self)).collect()
        }

        /// One that shows something.
        fn paragraph(&mut self) -> Vec<Inline> {
            let line = self.line(2, false);
            if view_line(&line).is_empty() { vec![Inline::Text("a".into())] } else { line }
        }

        fn blocks(&mut self, levels: usize) -> Vec<Block> {
            let kinds = if levels == 0 { 4 } else { 10 };
            let block = |random: &mut Self| match random.below(kinds) {
                0 | 1 => Block::Paragraph(random.paragraph()),
                2 => match random.below(3) {
                    0 => Block::Rule,
                    _ => Block::Code {
                        language: Some("a".into()),
                        text: format!("{}\n{}", random.text(), random.text()),
                    },
                },
                3 => Block::Heading(random.below(6) as u8 + 1, random.paragraph()),
                4 => Block::Quote(random.blocks(levels - 1)),
                5 => {
                    const KINDS: &[Kind] = &[
                        Kind::Note,
                        Kind::Tip,
                        Kind::Important,
                        Kind::Warning,
                        Kind::Caution,
                        Kind::Panel,
                        Kind::Expand,
                    ];
                    let title = Inline::Text(random.text());
                    let kind = KINDS[random.below(KINDS.len())];
                    Block::Callout { kind, title: vec![title], body: random.blocks(levels - 1) }
                }
                6 | 7 => {
                    let ordered = random.below(2) == 0;
                    let items = (0..1 + random.below(3)).map(|_| random.blocks(levels - 1)).collect();
                    Block::List { ordered, items }
                }
                8 => {
                    let task = |random: &mut Self| Task { done: random.below(2) == 0, body: random.blocks(levels - 1) };
                    Block::Tasks((0..1 + random.below(3)).map(|_| task(random)).collect())
                }
                _ => {
                    const ALIGNS: &[Option<Align>] =
                        &[None, Some(Align::Left), Some(Align::Center), Some(Align::Right)];
                    let columns = (0..1 + random.below(3)).map(|_| ALIGNS[random.below(4)]).collect::<Vec<_>>();
                    let mut row = || columns.iter().map(|_| random.line(1, false)).collect::<Vec<_>>();
                    let (header, rows) = (Some(row()), vec![row(), row()]);
                    Block::Table { columns, header, rows }
                }
            };
            (0..self.below(4)).map(|_| block(self)).collect()
        }
    }

    /// Each character with its formats.
    type Shown = Vec<(BTreeSet<String>, String)>;

    fn show(line: &[Inline], around: &BTreeSet<String>, shown: &mut Shown) {
        let with = |style: String| around.iter().cloned().chain([style]).collect::<BTreeSet<_>>();
        for inline in line {
            match inline {
                Inline::Text(text) => shown.extend(text.chars().map(|c| (around.clone(), c.to_string()))),
                Inline::Code(text) => {
                    shown.extend(text.chars().map(|c| (with("code".into()), c.to_string().replace('\t', " "))));
                }
                Inline::Break => shown.push((BTreeSet::new(), "\n".into())),
                Inline::Styled(style, line) => show(line, &with(format!("{style:?}")), shown),
                Inline::Link { to, title, content } => {
                    show(content, &with(format!("{to:?} {:?}", title.replace('\t', " "))), shown);
                }
                Inline::Image { from, alt, title, width } => {
                    let alt = alt.trim().replace('\t', " ");
                    shown.push((around.clone(), format!("{from:?} {alt:?} {title:?} {width:?}")));
                }
                other => shown.push((around.clone(), format!("{other:?}"))),
            }
        }
    }

    fn view_line(line: &[Inline]) -> String {
        let mut all = Vec::new();
        show(line, &BTreeSet::new(), &mut all);
        let mut shown = Shown::new();
        for (styles, text) in all {
            let is_code = styles.contains("code");
            if text == "\n" {
                while shown.pop_if(|(styles, text)| " \t\u{a0}".contains(&**text) && !styles.contains("code")).is_some()
                {
                }
            }
            let is_blank = " \t\u{a0}".contains(&*text) && !is_code;
            if !is_blank || shown.last().is_some_and(|(_, text)| text != "\n") {
                let styles = if text.trim().is_empty() && !is_code { BTreeSet::new() } else { styles };
                shown.push((styles, text));
            }
        }
        while shown.pop_if(|(styles, text)| " \t\u{a0}\n".contains(&**text) && !styles.contains("code")).is_some() {}
        let start = shown.iter().take_while(|(_, text)| text == "\n").count();
        shown.drain(..start);
        let mut text = String::new();
        let mut last = BTreeSet::new();
        for (styles, more) in shown {
            if styles != last {
                text += &format!("{styles:?}");
                last = styles;
            }
            text += &more;
        }
        text
    }

    fn view(blocks: &[Block], path: &str, shown: &mut String) {
        for block in blocks {
            match block {
                Block::Paragraph(text) | Block::Plain(text) => {
                    let text = view_line(text);
                    if !text.is_empty() {
                        *shown += &format!("{path} text {text:?}\n");
                    }
                }
                Block::Heading(level, text) => {
                    let text = view_line(text);
                    if !text.is_empty() {
                        *shown += &format!("{path} h{level} {text:?}\n");
                    }
                }
                Block::Quote(blocks) => {
                    *shown += &format!("{path} quote\n");
                    view(blocks, &format!("{path}>"), shown);
                }
                Block::Callout { kind, title, body } => {
                    *shown += &format!("{path} {kind:?} {:?}\n", view_line(title));
                    view(body, &format!("{path}!"), shown);
                }
                Block::List { ordered, items } => {
                    *shown += &format!("{path} list {ordered}\n");
                    for item in items {
                        *shown += &format!("{path} item\n");
                        view(item, &format!("{path}-"), shown);
                    }
                }
                Block::Tasks(tasks) => {
                    *shown += &format!("{path} tasks\n");
                    for task in tasks {
                        *shown += &format!("{path} {}\n", task.done);
                        view(&task.body, &format!("{path}-"), shown);
                    }
                }
                Block::Table { columns, header, rows } => {
                    *shown += &format!("{path} table {columns:?}\n");
                    let header = header.as_ref().filter(|row| row.iter().any(|cell| !view_line(cell).is_empty()));
                    for (i, row) in header.into_iter().chain(rows).enumerate() {
                        for cell in row {
                            *shown += &format!("{path} {} {:?}\n", header.is_some() && i == 0, view_line(cell));
                        }
                    }
                }
                other => *shown += &format!("{path} {other:?}\n"),
            }
        }
    }

    fn paragraph(text: &str) -> Block {
        Block::Paragraph(vec![Inline::Text(text.into())])
    }

    /// Fails with the shortest Markdown that `parse` reads as something else.
    fn assert_come_back(texts: impl Iterator<Item = Vec<Block>>) {
        let wrong = texts.filter_map(|blocks| {
            let markdown = write(&blocks);
            let (again, ..) =
                parse(&markdown, &|_| None, &|_| None, None).unwrap_or_else(|problem| panic!("{problem}: {markdown}"));
            let (mut want, mut got) = (String::new(), String::new());
            view(&blocks, "", &mut want);
            view(&again, "", &mut got);
            (got != want).then(|| (markdown.len(), format!("{markdown}\n\nwant\n{want}\ngot\n{got}")))
        });
        if let Some((_, wrong)) = wrong.min() {
            panic!("{wrong}");
        }
    }

    #[test]
    fn text_has_backslashes_only_where_it_needs_them() {
        for text in [
            "a_b_c",
            "a * b * c",
            "*a",
            "10~20개",
            "~a~",
            "`",
            "a `b",
            "[a]",
            "[a]: b c",
            "[!note] a",
            "a](b",
            "<T>",
            "a <T>",
            "Vec<T>",
            "a < b > c",
            "#a",
            "a # b",
            "-a",
            "--save",
            "+1",
            "C++",
            ":tick:",
            "a & b",
            "AT&T;",
            "&a",
            "C:\\dir\\a",
            "a:b",
            "1.5",
            "a.b",
            "@a",
            "//a",
            "$a$",
            "a | b",
            "=",
            "[^1]",
            "!a!",
            "![a]",
            "{a}",
            "가-나",
            "http://",
            "www.a",
        ] {
            assert_eq!(write(&[paragraph(text)]), text);
        }
        for (text, markdown) in [
            ("# a", "\\# a"),
            ("- a", "\\- a"),
            ("+ a", "\\+ a"),
            ("* a", "\\* a"),
            ("> a", "\\> a"),
            ("1. a", "1\\. a"),
            ("1) a", "1\\) a"),
            ("2026. a", "2026\\. a"),
            ("---", "\\---"),
            ("```", "\\`\\`\\`"),
            ("~~~", "\\~\\~\\~"),
            ("*a*", "\\*a*"),
            ("a_ _b_", "a_ \\_b_"),
            ("~~a~~", "\\~\\~a~~"),
            ("`a`", "\\`a`"),
            ("[a](b)", "[a\\](b)"),
            ("f(x)[0](y)", "f(x)[0\\](y)"),
            ("[a]: https://a.b", "\\[a]: https\\://a.b"),
            ("a`b ``c``", "a\\`b \\`\\`c``"),
            ("<b>", "\\<b>"),
            ("[a]: b", "\\[a]: b"),
            ("a <!-- b -->", "a \\<!-- b -->"),
            ("<!-- a -->", "\\<!-- a -->"),
            ("<https://a.b>", "<https\\://a.b>"),
            ("https://a.b", "https\\://a.b"),
            ("www.a.b", "www\\.a.b"),
            ("a@b.c", "a\\@b.c"),
            ("<a@b>", "<a\\@b>"),
            ("&amp; &copy; &#42;", "\\&amp; \\&copy; \\&#42;"),
            ("\\*", "\\\\*"),
            ("\\\\a", "\\\\\\a"),
        ] {
            assert_eq!(write(&[paragraph(text)]), markdown);
        }
    }

    #[test]
    fn what_is_around_a_text_counts() {
        let text = |text: &str| Inline::Text(text.into());
        let strong = |line: &str| Inline::Styled(Style::Strong, vec![text(line)]);
        let code = |text: &str| Inline::Code(text.into());
        let link =
            |url: &str| Inline::Link { to: Target::Url(url.into()), title: String::new(), content: vec![text(url)] };
        let link_of =
            |line| Inline::Link { to: Target::Url("https://a.b".into()), title: String::new(), content: vec![line] };
        let image = |alt: &str, width| Inline::Image {
            from: Source::Attachment("a.png".into()),
            alt: alt.into(),
            title: String::new(),
            width,
        };
        for (line, markdown) in [
            (vec![link("https://a.b"), text(" 를")], "https://a.b 를"),
            (vec![link("https://a.b"), text("를")], "<https://a.b>를"),
            (vec![link("https://a.b/*"), text(" a")], "<https://a.b/*> a"),
            (vec![link("file:///a")], "<file:///a>"),
            (vec![strong("가"), strong("나")], "**가나**"),
            (vec![text("b"), strong("(가)"), text("c")], "b<strong>(가)</strong>c"),
            (vec![text("b"), strong("가"), text("c")], "b**가**c"),
            (vec![text("a "), strong(" b "), text(" c")], "a  **b**  c"),
            (vec![text("a"), Inline::Break, Inline::Break, text("b")], "a<br><br>b"),
            (vec![text("a"), Inline::Break, text("- b")], "a\n\\- b"),
            (vec![text("a"), Inline::Break, text("===")], "a\n\\==="),
            (vec![text("a"), Inline::Break, text("2. b")], "a\n2. b"),
            (vec![text("a\\"), Inline::Break, text("b")], "a\\\\\nb"),
            (vec![text("a!"), link("https://a.b/c d")], "a\\![https://a.b/c d](<https://a.b/c d>)"),
            (vec![text("<a"), code("b@c.d>")], "\\<a`b@c.d>`"),
            (vec![Inline::Styled(Style::Emphasis, vec![text("a <b")]), code("b@c.d>")], "*a \\<b*`b@c.d>`"),
            (vec![link_of(text("p<q"))], "[p<q](https://a.b)"),
            (vec![link_of(text("p<q r"))], "[p\\<q r](https://a.b)"),
            (
                vec![image("300", None), Inline::Break, strong("b")],
                "<img src=\"attachment:a.png\" alt=\"300\"><br>**b**",
            ),
            (vec![image("a|300", None)], "<img src=\"attachment:a.png\" alt=\"a|300\">"),
            (vec![image("300", None)], "<img src=\"attachment:a.png\" alt=\"300\">"),
            (vec![image("a] [b\\", Some(300))], "![a\\] \\[b\\\\|300](attachment:a.png)"),
        ] {
            assert_eq!(write(&[Block::Paragraph(line)]), markdown);
        }
        let list = |ordered| Block::List { ordered, items: vec![vec![paragraph("a")]] };
        let task = || Block::Tasks(vec![Task { done: false, body: vec![list(false)] }]);
        let heading = || Block::Heading(1, vec![text("a #")]);
        let callout =
            || Block::Callout { kind: Kind::Note, title: vec![text("[a]: *b*")], body: vec![paragraph("[a]")] };
        let nested =
            |line| vec![Block::List { ordered: false, items: vec![vec![Block::Paragraph(line), list(false)]] }];
        let quote = |line| vec![Block::Quote(vec![Block::Paragraph(line)])];
        for (blocks, markdown) in [
            (nested(vec![text("<name>")]), "- \\<name>\n  - a"),
            (nested(vec![text("<T a=\">\">")]), "- \\<T a=\">\">\n  - a"),
            (nested(vec![text("<a> b")]), "- \\<a> b\n  - a"),
            (nested(vec![text("a <name>")]), "- a <name>\n  - a"),
            (nested(vec![image("300", None)]), "- <img src=\"attachment:a.png\" alt=\"300\">\n\n  - a"),
            (quote(vec![text("[!note] a")]), "> \\[!note] a"),
            (quote(vec![link_of(image("a", None))]), "> [![a](attachment:a.png)](https://a.b)"),
            (quote(vec![link_of(image("a] b", None))]), "> [<img src=\"attachment:a.png\" alt=\"a] b\">](https://a.b)"),
            (vec![list(false), list(false), list(false)], "- a\n\n* a\n\n- a"),
            (vec![list(true), list(true)], "1. a\n\n1) a"),
            (vec![task()], "- [ ]\n  - a"),
            (
                vec![Block::List { ordered: false, items: vec![vec![Block::Rule], vec![paragraph("[ ] a")]] }],
                "-\n  ***\n- \\[ ] a",
            ),
            (vec![heading()], "# a \\#"),
            (vec![callout()], "> [!note] \\[a]: \\*b*\n> [a]"),
        ] {
            assert_eq!(write(&blocks), markdown);
        }
    }

    #[test]
    fn every_line_comes_back() {
        let mut random = Random(1);
        assert_come_back((0..20_000).map(|_| vec![Block::Paragraph(random.paragraph())]));
    }

    #[test]
    fn every_block_comes_back() {
        let mut random = Random(2);
        assert_come_back((0..5_000).map(|_| random.blocks(3)));
    }
}
