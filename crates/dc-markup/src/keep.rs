//! Changes only those parts of a body whose Markdown has changed.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::mem::take;
use std::ops::Range;
use std::rc::Rc;

use url::Url;

use crate::model::{Align, Block, Cell, Inline, Kind, Source, Style, Task, USER_KEY, plain};
use crate::origin::Origin;
use crate::parse::{Attached, Parsed, parse_with};
use crate::read::{Outline, outline};
use crate::source::source;
use crate::storage::{Writer, status};
use crate::svg::{Drawing, hash, own_images};
use crate::words::{Token, changes, tokens};
use crate::{Body, CodeBlock, Draw, File, Files, Image, Lost, Macros, Theme, Users};

/// The body of a page or a comment that is on a server.
pub struct Stored<'a> {
    pub storage: &'a str,
    /// The URL of the server.
    pub base: &'a Url,
    /// That of the page.
    pub space: &'a str,
    /// Gives the content of an attachment by its name. Asked only where the Markdown can have a file or a code block for it.
    pub attachment: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    /// Asked only if the Markdown mentions somebody by name, and then once for each user that the body mentions at most.
    pub users: Users<'a>,
}

/// A body with the changes of a Markdown text.
pub struct Changed {
    /// Its `users` are only those that the old body does not mention.
    pub body: Body,
    /// What is gone from the parts that changed, as Markdown cannot hold it.
    pub lost: Lost,
}

/// The body that `old` becomes if `markdown` takes the place of its Markdown.
///
/// A block, an item of a list, a row or a cell whose Markdown is the same stays as it is, byte for byte, and so do the cells
/// of a layout and all else that Markdown does not show. The rest is as `markdown_to_storage` writes it. `markdown` can be
/// what `storage_to_markdown` gives with or without the files of the images. A text without a block gives an empty body.
pub fn change_storage(
    old: &Stored<'_>,
    markdown: &str,
    file: &dyn Fn(&str) -> Option<Vec<u8>>,
    draw: Draw<'_>,
    macros: &Macros,
    theme: &Theme,
) -> Result<Changed, String> {
    let draw = |block: &CodeBlock| if macros.contains_key(block.language()) { None } else { draw(block) };
    // Of users of the body, by key.
    let names: RefCell<HashMap<&str, String>> = RefCell::default();
    let name = |key: &str| names.borrow().get(key).cloned();
    let read = |storage: &str, file: Files<'_>| outline(storage, old.base, old.space, file, macros, &name, theme);
    let images = RefCell::new(HashSet::new());
    let without_files = read(old.storage, &|name| {
        images.borrow_mut().insert(name.to_owned());
        None
    });
    let before = match without_files {
        Ok(before) => before,
        Err(problem) => {
            let parsed = parse_with(markdown, file, &draw, theme.images, None)?;
            let mut lost = Lost::default();
            lost.add(&format!("all of it, as it is not converted: {problem}"));
            return Ok(Changed { body: body(whole(&parsed, HashSet::new(), macros, theme), parsed.images), lost });
        }
    };

    let contents: RefCell<HashMap<String, Option<Rc<Vec<u8>>>>> = RefCell::default();
    let content = |name: &str| {
        let known = contents.borrow().get(name).cloned();
        known.unwrap_or_else(|| {
            let content = (old.attachment)(name).map(Rc::new);
            contents.borrow_mut().insert(name.to_owned(), content.clone());
            content
        })
    };
    // A saved text has a code block for a drawing that has one in it.
    let has_code = markdown.contains("```") || markdown.contains("~~~");
    let mut drawings = Vec::new();
    for name in images.into_inner() {
        if has_code
            && name.to_ascii_lowercase().ends_with(".svg")
            && let Some(content) = content(&name)
            && let Some(block) = source(&content)
            && let Some(drawing) = Drawing::from_file(&content, "")
        {
            drawings.push((block, Rc::new(Drawing { name, ..drawing })));
        }
    }
    let is_same = |name: &str, file: &[u8]| {
        // The name of an image that atldc has attached says what is in it.
        let is_own = own_images(name).contains(name)
            && Drawing::from_file(file, "").is_some_and(|d| name.contains(&format!("-{:016x}.", hash(&d.content))));
        is_own || content(name).is_some_and(|content| *content == file)
    };
    let attached = Attached { names: before.attachments.clone(), is_same: &is_same, diagrams: &drawings };
    let mut parsed = parse_with(markdown, file, &draw, theme.images, Some(&attached))?;

    // The server stores the key of a user, and a text can have the name or the key.
    let users = before.converted.users.clone();
    let mut keys = users.iter().filter_map(|user| user.strip_prefix(USER_KEY));
    let mut by_name: HashMap<String, String> = HashMap::new();
    for (user, is_text) in mentions(&mut parsed.blocks) {
        while !user.starts_with(USER_KEY) && !by_name.contains_key(user) {
            let Some(key) = keys.next() else { break };
            if let Some(name) = (old.users)(key) {
                by_name.entry(name.clone()).or_insert_with(|| format!("{USER_KEY}{key}"));
                names.borrow_mut().insert(key, name);
            }
        }
        if !is_text {
            by_key(user, &by_name);
        }
    }
    // The links to a heading have the names in it.
    let before = if by_name.is_empty() { before } else { read(old.storage, &|_| None)? };
    let parse_old = |text: &str| {
        let mut parsed = parse_with(text, &|_| None, &|_| None, theme.images, Some(&attached))?;
        let mentions = mentions(&mut parsed.blocks).into_iter().filter(|(_, is_text)| !is_text);
        mentions.for_each(|(user, _)| by_key(user, &by_name));
        Ok::<_, String>(parsed)
    };
    let mut forms = vec![parse_old(&before.converted.text)?];
    let with_code = |name: &str| {
        let (_, drawing) = drawings.iter().find(|(_, drawing)| drawing.name == name)?;
        Some(File { path: name.to_owned(), content: &drawing.content })
    };
    if !drawings.is_empty() {
        forms.push(parse_old(&read(old.storage, &with_code)?.converted.text)?);
    }
    let keys = Keys(&parsed.diagrams);
    let new = keys.blocks(&parsed.blocks);
    if forms.iter().any(|form| keys.blocks(&form.blocks) == new) {
        let body = Body { text: old.storage.to_owned(), ..Body::default() };
        return Ok(Changed { body, lost: Lost::default() });
    }
    // Of text that reads in another way than it was meant, the origins say nothing.
    forms.retain(|form| form.blocks.len() == before.origins.len());
    let whole = whole(&parsed, before.anchors.clone(), macros, theme);
    // An element around a new part can change what it says, so the result has to say what the whole text does.
    let says = |storage: &str| {
        let mut text = read(storage, &|_| None).ok()?.converted.text;
        // The levels of a list in a cell are spaces, which only an element keeps.
        while text.contains("<br> ") {
            text = text.replace("<br> ", "<br>");
        }
        Some(keys.blocks(&parse_old(&text).ok()?.blocks))
    };
    let changed = if new.is_empty() { None } else { change(old, &before, &forms, &parsed, macros, theme) };
    let mut changed = match changed.filter(|(writer, _)| says(&writer.text) == says(&whole.text)) {
        Some((writer, lost)) => Changed { body: body(writer, parsed.images), lost },
        None => Changed { body: body(whole, parsed.images), lost: before.converted.lost },
    };
    changed.body.users.retain(|user| !users.contains(user));
    Ok(changed)
}

/// Puts the key of the user in the place of the name, if it is known.
fn by_key(user: &mut String, keys: &HashMap<String, String>) {
    if let Some(key) = keys.get(user) {
        user.clone_from(key);
    }
}

/// The users in the mentions of a text, and whether a mention is written as a text with what is there.
fn mentions(blocks: &mut [Block]) -> Vec<(&mut String, bool)> {
    type Found<'b> = Vec<(&'b mut String, bool)>;
    fn in_line<'b>(line: &'b mut [Inline], is_text: bool, found: &mut Found<'b>) {
        for inline in line {
            match inline {
                Inline::Mention(user) => found.push((user, is_text)),
                Inline::Styled(_, content) | Inline::Link { content, .. } => in_line(content, is_text, found),
                _ => {}
            }
        }
    }
    fn in_blocks<'b>(blocks: &'b mut [Block], found: &mut Found<'b>) {
        for block in blocks {
            match block {
                Block::Paragraph(line) | Block::Plain(line) | Block::Heading(_, line) => in_line(line, false, found),
                Block::Quote(body) => in_blocks(body, found),
                Block::Callout { kind, title, body } => {
                    in_line(title, *kind == Kind::Expand, found);
                    in_blocks(body, found);
                }
                Block::List { items, .. } | Block::Footnotes(items) => {
                    items.iter_mut().for_each(|item| in_blocks(item, found));
                }
                Block::Tasks(tasks) => tasks.iter_mut().for_each(|task| in_blocks(&mut task.body, found)),
                Block::Table { header, rows, .. } => {
                    header.iter_mut().chain(rows).flatten().for_each(|cell| in_line(cell, false, found));
                }
                Block::Code { .. } | Block::Rule => {}
            }
        }
    }
    let mut found = Vec::new();
    in_blocks(blocks, &mut found);
    found
}

/// The writer of all blocks of a text.
fn whole<'a>(parsed: &Parsed, anchors: HashSet<String>, macros: &'a Macros, theme: &'a Theme) -> Writer<'a> {
    let mut writer = Writer::new(macros, theme, 0);
    writer.anchors = anchors;
    writer.blocks(&parsed.blocks);
    parsed.lost.iter().for_each(|lost| writer.lost.extend(lost.clone()));
    writer
}

fn body(writer: Writer<'_>, mut images: Vec<Image>) -> Body {
    images.retain(|image| writer.attachments.contains(&image.name));
    Body { text: writer.text, lost: writer.lost, images, macros: writer.shown, users: writer.users }
}

/// The writer with the body, and what is lost. `None` is a body that only changes as a whole.
fn change<'a>(
    old: &Stored<'a>,
    before: &Outline,
    forms: &[Parsed],
    parsed: &Parsed,
    macros: &'a Macros,
    theme: &'a Theme,
) -> Option<(Writer<'a>, Lost)> {
    if forms.is_empty() {
        return None;
    }
    let ids = old.storage.split("<ac:task-id>").skip(1).filter_map(|rest| rest.split('<').next()?.trim().parse().ok());
    let mut writer = Writer::new(macros, theme, ids.max().unwrap_or_default());
    writer.anchors = before.anchors.clone();
    let mut editor = Editor {
        storage: old.storage,
        keys: Keys(&parsed.diagrams),
        writer,
        splices: Vec::new(),
        lost: Lost::default(),
        gone: Vec::new(),
        new: HashSet::new(),
    };
    let blocks: Vec<&[Block]> = forms.iter().map(|form| form.blocks.as_slice()).collect();
    let start = before.origins.iter().find_map(|origin| origin.places.first()).map(|place| place.start);
    let steps = editor.blocks(&before.origins, &blocks, &parsed.blocks, start)?;
    let text = editor.spliced()?;
    if !editor.splices.is_empty() {
        editor.lost.extend(before.like_anchors.clone());
    }
    for step in steps {
        let mut lost = match step {
            Step::Change(_, j) | Step::Add(j) => parsed.lost[j].clone(),
            _ => continue,
        };
        if let Step::Change(i, _) = step {
            lost.remove(&forms[0].lost[i]);
        }
        editor.writer.lost.extend(lost);
    }
    // A line that is now somewhere else is not gone, but written anew.
    let (moved, gone): (Vec<_>, Vec<_>) =
        take(&mut editor.gone).into_iter().partition(|(text, _)| editor.new.contains(text));
    moved.into_iter().for_each(|(_, lost)| editor.lost.extend(lost));
    let mut lost = Lost::default();
    gone.into_iter().for_each(|(_, gone)| lost.extend(gone));
    // What stands for a macro is text where it is new. If such a macro is gone, the text was to be the macro.
    let moved = lost.common(&editor.writer.lost, |what| what.starts_with("macro "));
    editor.writer.lost.remove(&moved);
    editor.lost.extend(moved);
    editor.writer.text = text;
    Some((editor.writer, editor.lost))
}

/// Texts that are equal if and only if two parts of the model say the same. Blank lines between the items of a list say
/// nothing, and `{#name}` says the same whether a link goes there or not.
struct Keys<'a>(&'a HashMap<String, CodeBlock>);

impl Keys<'_> {
    fn blocks(&self, blocks: &[Block]) -> String {
        let mut key = String::new();
        blocks.iter().for_each(|block| self.add(&mut key, block));
        key
    }

    fn add(&self, key: &mut String, block: &Block) {
        match block {
            Block::Paragraph(line) | Block::Plain(line) => match &line[..] {
                [Inline::Image { from: Source::Attachment(name), .. }] if self.0.contains_key(name) => {
                    let block = &self.0[name];
                    add_code(key, block.language(), &block.text);
                }
                _ => {
                    key.push('p');
                    *key += &line_key(line);
                }
            },
            Block::Heading(level, line) => {
                _ = write!(key, "h{level}");
                *key += &line_key(line);
            }
            Block::Code { language, text } => add_code(key, language.as_deref().unwrap_or_default(), text),
            Block::Quote(blocks) => *key += &format!("q({})", self.blocks(blocks)),
            Block::Callout { kind, title, body } => {
                *key += kind.name();
                *key += &line_key(title);
                *key += &format!("({})", self.blocks(body));
            }
            Block::List { ordered, items } => {
                key.push(if *ordered { 'o' } else { 'u' });
                items.iter().for_each(|item| *key += &format!("({})", self.blocks(item)));
                key.push(';');
            }
            Block::Tasks(tasks) => {
                key.push('t');
                tasks.iter().for_each(|task| *key += &self.task(task));
                key.push(';');
            }
            Block::Table { columns, header, rows } => {
                _ = write!(key, "g{columns:?}");
                header.iter().chain(rows).for_each(|row| *key += &format!("({})", row_key(row)));
                _ = write!(key, "{};", header.is_some());
            }
            Block::Rule => key.push('r'),
            Block::Footnotes(notes) => {
                key.push('n');
                notes.iter().for_each(|note| *key += &format!("({})", self.blocks(note)));
                key.push(';');
            }
        }
    }

    fn task(&self, task: &Task) -> String {
        format!("({}{})", task.done, self.blocks(&task.body))
    }
}

/// The reader leaves out the empty lines around code.
fn add_code(key: &mut String, language: &str, text: &str) {
    _ = write!(key, "c{:?}{:?}", shown_language(language), text.trim_matches('\n'));
}

/// A page has `text` for a block without a language.
fn shown_language(language: &str) -> &str {
    if language.is_empty() { "text" } else { language }
}

fn row_key(row: &[Cell]) -> String {
    row.iter().map(|cell| line_key(cell)).collect()
}

fn line_key(line: &[Inline]) -> String {
    format!("{:?}", tokens(line))
}

/// A block, an item or a row, as `plan` compares it.
struct Unit {
    /// Those of an old one in each form that the text can have.
    keys: Vec<String>,
    /// One that has changed takes the place of one of the same kind.
    kind: u8,
}

/// What becomes of the old units and where the new ones come from, in their order.
#[derive(Debug, Clone, Copy)]
enum Step {
    Keep(usize),
    /// An old one and what takes its place.
    Change(usize, usize),
    /// Whether what is lost of it counts: the Markdown can still have its text.
    Remove(usize, bool),
    Add(usize),
    /// An old one that is now somewhere else.
    Move(usize, usize),
}

/// The longest sequence of pairs that are the `same`, with both numbers rising.
fn common(old: &[usize], new: &[usize], same: &dyn Fn(usize, usize) -> bool) -> Vec<(usize, usize)> {
    /// Of 80 MB. What is larger has nothing in common but its start and its end.
    const MOST: usize = 1 << 24;
    let shared = old.iter().zip(new).take_while(|(i, j)| same(**i, **j)).count();
    let mut found: Vec<_> = old.iter().copied().zip(new.iter().copied()).take(shared).collect();
    let (old, new) = (&old[shared..], &new[shared..]);
    let ends = old.iter().rev().zip(new.iter().rev()).take_while(|(i, j)| same(**i, **j)).count();
    let (old, old_end) = old.split_at(old.len() - ends);
    let (new, new_end) = new.split_at(new.len() - ends);
    let width = new.len() + 1;
    if !old.is_empty() && !new.is_empty() && (old.len() + 1) * width <= MOST {
        let is_same: Vec<bool> = old.iter().flat_map(|i| new.iter().map(|j| same(*i, *j))).collect();
        let is_same = |i: usize, j: usize| is_same[i * new.len() + j];
        // The length for what starts at each pair.
        let mut lengths = vec![0u32; (old.len() + 1) * width];
        for i in (0..old.len()).rev() {
            for j in (0..new.len()).rev() {
                lengths[i * width + j] = if is_same(i, j) {
                    lengths[(i + 1) * width + j + 1] + 1
                } else {
                    lengths[(i + 1) * width + j].max(lengths[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < old.len() && j < new.len() {
            if is_same(i, j) {
                found.push((old[i], new[j]));
                (i, j) = (i + 1, j + 1);
            } else if lengths[(i + 1) * width + j] >= lengths[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    found.extend(old_end.iter().copied().zip(new_end.iter().copied()));
    found
}

/// `can_change` is whether an old unit that is bound to another one can become a new one in its place.
fn plan(origins: &[Origin], old: &[Unit], new: &[Unit], can_change: &dyn Fn(usize, usize) -> bool) -> Vec<Step> {
    /// Which old one a new one is, or takes the place of.
    #[derive(Clone, Copy, PartialEq)]
    enum Match {
        Same(usize),
        Alike(usize),
        Moved(usize),
        Nothing,
    }
    let is_same = |i: usize, j: usize| old[i].keys.contains(&new[j].keys[0]);
    let all = |count: usize| (0..count).collect::<Vec<_>>();
    let mut from = vec![Match::Nothing; new.len()];
    let mut is_used = vec![false; old.len()];
    let mut counts = vec![false; old.len()];
    let pairs = common(&all(old.len()), &all(new.len()), &is_same);
    for (i, j) in &pairs {
        from[*j] = Match::Same(*i);
        is_used[*i] = true;
    }
    let is_bound = |i: usize| origins[i].is_bound || i > 0 && origins[i - 1].is_bound;
    let mut by_key: HashMap<&str, Vec<usize>> = HashMap::new();
    for i in (0..old.len()).rev().filter(|i| !is_used[*i]) {
        old[i].keys.iter().for_each(|key| by_key.entry(key).or_default().push(i));
    }
    let mut is_moved = vec![false; new.len()];
    for j in 0..new.len() {
        if from[j] != Match::Nothing {
            continue;
        }
        let Some(known) = by_key.get_mut(new[j].keys[0].as_str()) else { continue };
        while let Some(i) = known.pop() {
            if is_used[i] {
                continue;
            }
            is_used[i] = true;
            is_moved[j] = true;
            if is_bound(i) || origins[i].places.len() != 1 {
                counts[i] = true;
            } else {
                from[j] = Match::Moved(i);
            }
            break;
        }
    }
    let (mut next_old, mut next_new) = (0, 0);
    for (i, j) in pairs.iter().copied().chain([(old.len(), new.len())]) {
        let olds: Vec<_> = (next_old..i).filter(|i| !is_used[*i]).collect();
        let news: Vec<_> = (next_new..j).filter(|j| !is_moved[*j]).collect();
        (next_old, next_new) = (i + 1, j + 1);
        let alike = common(&olds, &news, &|i, j| old[i].kind == new[j].kind);
        for (i, j) in &alike {
            from[*j] = Match::Alike(*i);
            is_used[*i] = true;
        }
        // Whether one of several has changed or is gone is open, so what is lost of each counts.
        let has_other = news.len() > alike.len();
        for i in olds.into_iter().filter(|i| !is_used[*i]) {
            counts[i] = has_other || news.iter().any(|j| new[*j].kind == old[i].kind);
        }
    }
    // What is bound together stays as a whole, or goes.
    let mut to = vec![None; old.len()];
    for (j, from) in from.iter().enumerate() {
        if let Match::Same(i) | Match::Alike(i) = from {
            to[*i] = Some((j, *from));
        }
    }
    let mut start = 0;
    while start < old.len() {
        let end = start + origins[start..].iter().take_while(|origin| origin.is_bound).count();
        let end = end.min(old.len() - 1);
        let is_fine = |i: usize| match to[i] {
            Some((_, Match::Same(_))) => true,
            Some((j, _)) => can_change(i, j),
            None => false,
        };
        let is_row = |i: usize| i == start || to[i].map(|(j, _)| j) == to[i - 1].map(|(j, _)| j + 1);
        if end > start && (start..=end).any(|i| to[i].is_some()) && !(start..=end).all(|i| is_fine(i) && is_row(i)) {
            for i in start..=end {
                counts[i] = true;
                if let Some((j, _)) = to[i].take() {
                    from[j] = Match::Nothing;
                }
            }
        }
        start = end + 1;
    }
    let mut steps = Vec::new();
    let mut next = 0;
    for (j, from) in from.iter().enumerate() {
        if let Match::Same(i) | Match::Alike(i) = from {
            steps.extend((next..*i).map(|i| Step::Remove(i, counts[i])));
            next = i + 1;
        }
        steps.push(match from {
            Match::Same(i) => Step::Keep(*i),
            Match::Alike(i) => Step::Change(*i, j),
            Match::Moved(i) => Step::Move(*i, j),
            Match::Nothing => Step::Add(j),
        });
    }
    steps.extend((next..old.len()).map(|i| Step::Remove(i, counts[i])));
    steps
}

struct Editor<'a, 'k> {
    storage: &'a str,
    keys: Keys<'k>,
    writer: Writer<'a>,
    /// What takes the place of what.
    splices: Vec<(Range<usize>, String)>,
    lost: Lost,
    /// What was in the lines that were taken out and is not in `lost`, with the text of each line.
    gone: Vec<(String, Lost)>,
    /// The texts of the lines that were written anew.
    new: HashSet<String>,
}

/// Those that give `false` or `None` cannot change a part without what is around it.
impl Editor<'_, '_> {
    fn spliced(&mut self) -> Option<String> {
        // What is only added goes behind the part before, so it comes first. Of several at one place the first stays first.
        self.splices.sort_by_key(|(place, _)| (place.start, !place.is_empty()));
        let (mut text, mut at) = (String::new(), 0);
        for (place, new) in &self.splices {
            text.extend([self.storage.get(at..place.start)?, new]);
            at = place.end;
        }
        Some(text + self.storage.get(at..)?)
    }

    fn written(&mut self, write: impl FnOnce(&mut Writer<'_>)) -> String {
        write(&mut self.writer);
        take(&mut self.writer.text)
    }

    fn remove(&mut self, origin: &Origin, old: Piece<'_>, counts: bool) {
        if counts {
            self.lost.extend(origin.all_lost());
        } else {
            old.add_texts(Some(origin), &mut self.gone);
        }
        self.splices.extend(origin.places.iter().map(|place| (place.clone(), String::new())));
    }

    fn replace(&mut self, origin: &Origin, new: String) {
        self.lost.extend(origin.all_lost());
        let places = origin.places.iter().cloned();
        self.splices.extend(places.zip([new].into_iter().chain(std::iter::repeat(String::new()))));
    }

    /// `write` writes `new`.
    fn write(&mut self, new: Piece<'_>, write: impl FnOnce(&mut Writer<'_>)) -> String {
        let mut texts = Vec::new();
        new.add_texts(None, &mut texts);
        self.new.extend(texts.into_iter().map(|(text, _)| text));
        self.written(write)
    }

    /// Does `change`, or else puts what `write` writes in the place of the origin.
    fn try_change(
        &mut self,
        origin: &Origin,
        change: impl FnOnce(&mut Self) -> bool,
        new: Piece<'_>,
        write: impl FnOnce(&mut Writer<'_>),
    ) {
        let (splices, gone) = (self.splices.len(), self.gone.len());
        let (lost, writer) = (self.lost.clone(), self.writer.clone());
        if !change(self) {
            self.splices.truncate(splices);
            self.gone.truncate(gone);
            (self.lost, self.writer) = (lost, writer);
            let new = self.write(new, write);
            self.replace(origin, new);
        }
    }

    /// `old` are the blocks of the origins in each form. `start` is where a block before the first of them goes.
    fn blocks(
        &mut self,
        origins: &[Origin],
        old: &[&[Block]],
        new: &[Block],
        start: Option<usize>,
    ) -> Option<Vec<Step>> {
        let unit = |forms: &[&Block]| Unit {
            keys: forms.iter().map(|block| self.keys.blocks(std::slice::from_ref(*block))).collect(),
            kind: kind(forms[0]),
        };
        let olds: Vec<_> =
            (0..origins.len()).map(|i| unit(&old.iter().map(|form| &form[i]).collect::<Vec<_>>())).collect();
        let news: Vec<_> = new.iter().map(|block| unit(&[block])).collect();
        let can_change = |i: usize, j: usize| match (&old[0][i], &new[j]) {
            (Block::Paragraph(old) | Block::Plain(old), Block::Paragraph(new) | Block::Plain(new)) => {
                self.words(&origins[i], old, new, &mut self.writer.clone()).is_some()
            }
            (old, new) => is_code_in_place(&origins[i], old, new),
        };
        let steps = plan(origins, &olds, &news, &can_change);
        // Whether such a line is the last one before blocks that were taken out.
        let (mut was_bare, mut has_gap) = (false, false);
        let mut at = start;
        for step in &steps {
            match *step {
                Step::Remove(..) => has_gap = true,
                Step::Keep(i) | Step::Change(i, _) if was_bare && has_gap && is_bare(&origins[i]) => {
                    let place = &origins[i].places[0];
                    self.splices.push((place.start..place.start, "<p>".to_owned()));
                }
                _ => {}
            }
            match *step {
                Step::Keep(i) => at = Some(origins[i].after),
                Step::Change(i, j) => {
                    let old: Vec<_> = old.iter().map(|form| &form[i]).collect();
                    let origin = &origins[i];
                    let part = Piece::Block(&new[j]);
                    self.try_change(origin, |e| e.block(origin, &old, &new[j]), part, |w| w.block(&new[j]));
                    at = Some(origin.after);
                }
                Step::Remove(i, counts) => {
                    self.remove(&origins[i], Piece::Block(&old[0][i]), counts);
                    at = Some(origins[i].after);
                }
                Step::Add(j) => {
                    let text = self.write(Piece::Block(&new[j]), |w| w.block(&new[j]));
                    // The last block can be in a cell of a layout, where notes are none.
                    let at = if matches!(new[j], Block::Footnotes(_)) { self.storage.len() } else { at? };
                    self.splices.push((at..at, text));
                }
                Step::Move(i, j) => {
                    let at = at?;
                    let place = &origins[i].places[0];
                    let text = &self.storage[place.clone()];
                    let is_missing = is_bare(&origins[i]) && !matches!(new[j], Block::Plain(_));
                    let text = if is_missing { format!("<p>{text}</p>") } else { text.to_owned() };
                    self.splices.push((at..at, text));
                }
            }
            match *step {
                Step::Remove(..) => {}
                Step::Keep(i) | Step::Change(i, _) => {
                    let is_bare = is_bare(&origins[i]);
                    if was_bare && has_gap && is_bare {
                        self.splices.push((origins[i].after..origins[i].after, "</p>".to_owned()));
                    }
                    (was_bare, has_gap) = (is_bare && !(was_bare && has_gap), false);
                }
                Step::Add(_) | Step::Move(..) => (was_bare, has_gap) = (false, false),
            }
        }
        Some(steps)
    }

    /// The changes inside of the texts of a line, if there are no others.
    fn words(
        &self,
        origin: &Origin,
        old: &[Inline],
        new: &[Inline],
        writer: &mut Writer<'_>,
    ) -> Option<Vec<(Range<usize>, String)>> {
        let pairs = |old: &[Token<'_>], new: &[Token<'_>]| {
            let keys = |tokens: &[Token<'_>]| tokens.iter().map(|token| format!("{token:?}")).collect::<Vec<_>>();
            let (old, new) = (keys(old), keys(new));
            let all = |count: usize| (0..count).collect::<Vec<_>>();
            common(&all(old.len()), &all(new.len()), &|i, j| old[i] == new[j])
        };
        changes(self.storage, &origin.spans, old, new, &pairs, writer)
    }

    /// `old` is the block in each form.
    fn block(&mut self, origin: &Origin, old: &[&Block], new: &Block) -> bool {
        let inner = |blocks: fn(&Block) -> Option<&[Block]>| -> Vec<&[Block]> {
            old.iter().filter_map(|old| blocks(old)).filter(|inside| inside.len() == origin.inner.len()).collect()
        };
        match (old[0], new) {
            (Block::Paragraph(old) | Block::Plain(old), Block::Paragraph(line) | Block::Plain(line)) => {
                // A paragraph gets its element with the next change.
                let is_missing = is_bare(origin) && matches!(new, Block::Paragraph(_));
                self.change_words(origin, old, line) || !is_missing && self.line(origin, old, line)
            }
            (Block::Heading(before, old), Block::Heading(level, line)) => {
                before == level && self.line(origin, old, line)
            }
            (_, Block::Code { text, .. }) if is_code_in_place(origin, old[0], new) => {
                let Some(place) = origin.line.clone() else { return false };
                let text = self.written(|w| w.code(text));
                self.lost.extend(origin.lost.clone());
                self.splices.push((place, text));
                true
            }
            (Block::Quote(_), Block::Quote(new)) => {
                let old = inner(|block| if let Block::Quote(body) = block { Some(body) } else { None });
                !old.is_empty() && self.blocks(&origin.inner, &old, new, origin.start).is_some()
            }
            (Block::Callout { kind, title, .. }, Block::Callout { kind: new_kind, title: new_title, body: new }) => {
                let old = inner(|block| if let Block::Callout { body, .. } = block { Some(body) } else { None });
                kind == new_kind
                    && (line_key(title) == line_key(new_title) || self.title(origin, title, new_title))
                    && !old.is_empty()
                    && self.blocks(&origin.inner, &old, new, origin.start).is_some()
            }
            (Block::List { ordered, .. }, Block::List { ordered: new_ordered, items: new }) => {
                ordered == new_ordered && {
                    let mut forms = Vec::new();
                    for block in old {
                        if let Block::List { items, .. } = block {
                            forms.push(items.iter().map(|item| (None, item.as_slice())).collect());
                        }
                    }
                    let new: Vec<_> = new.iter().map(|item| (None, item.as_slice())).collect();
                    self.items(origin, &forms, &new, &|w, j| w.item(new[j].1))
                }
            }
            (Block::Tasks(_), Block::Tasks(new_tasks)) => {
                fn item(task: &Task) -> (Option<bool>, &[Block]) {
                    (Some(task.done), &task.body)
                }
                let mut forms = Vec::new();
                for block in old {
                    if let Block::Tasks(tasks) = block {
                        forms.push(tasks.iter().map(item).collect());
                    }
                }
                let new: Vec<_> = new_tasks.iter().map(item).collect();
                self.items(origin, &forms, &new, &|w, j| w.task(&new_tasks[j]))
            }
            (Block::Table { .. }, Block::Table { .. }) => self.table(origin, old[0], new),
            _ => false,
        }
    }

    fn change_words(&mut self, origin: &Origin, old: &[Inline], new: &[Inline]) -> bool {
        let mut writer = self.writer.clone();
        let Some(changes) = self.words(origin, old, new, &mut writer) else { return false };
        self.writer = writer;
        self.splices.extend(changes);
        true
    }

    fn line(&mut self, origin: &Origin, old: &[Inline], new: &[Inline]) -> bool {
        if self.change_words(origin, old, new) {
            return true;
        }
        let Some(place) = origin.line.clone() else { return false };
        let text = self.write(Piece::Line(new), |w| w.line(new));
        self.lost.extend(origin.lost.clone());
        self.splices.push((place, text));
        true
    }

    /// A title with other than text is in the body, and one that is empty is none.
    fn title(&mut self, origin: &Origin, old: &[Inline], new: &[Inline]) -> bool {
        matches!(new, [Inline::Text(text)] if !text.trim().is_empty()) && self.line(origin, old, new)
    }

    /// The items of a list, those of a list of tasks with whether they are done.
    fn items(
        &mut self,
        origin: &Origin,
        old: &[Vec<(Option<bool>, &[Block])>],
        new: &[(Option<bool>, &[Block])],
        write: &dyn Fn(&mut Writer<'_>, usize),
    ) -> bool {
        let origins = &origin.inner;
        let old: Vec<_> = old.iter().filter(|items| items.len() == origins.len()).collect();
        if old.is_empty() {
            return false;
        }
        let key = |(done, blocks): &(Option<bool>, &[Block])| format!("{done:?}{}", self.keys.blocks(blocks));
        let olds: Vec<_> = (0..origins.len())
            .map(|i| Unit { keys: old.iter().map(|items| key(&items[i])).collect(), kind: 0 })
            .collect();
        let news: Vec<_> = new.iter().map(|item| Unit { keys: vec![key(item)], kind: 0 }).collect();
        let Some(mut at) = origin.start else { return false };
        for step in plan(origins, &olds, &news, &|_, _| true) {
            match step {
                Step::Keep(i) => at = origins[i].after,
                Step::Change(i, j) => {
                    let (origin, (done, blocks)) = (&origins[i], new[j]);
                    let forms = old.iter().map(|items| items[i].1).filter(|item| item.len() == origin.inner.len());
                    let forms: Vec<_> = forms.collect();
                    let was_done = old[0][i].0;
                    let change = |e: &mut Self| {
                        if done != was_done {
                            let Some(place) = origin.state.clone() else { return false };
                            e.splices.push((place, status(done == Some(true)).to_owned()));
                        }
                        !forms.is_empty() && e.blocks(&origin.inner, &forms, blocks, origin.start).is_some()
                    };
                    self.try_change(origin, change, Piece::Item(blocks), |w| write(w, j));
                    at = origin.after;
                }
                Step::Remove(i, counts) => {
                    self.remove(&origins[i], Piece::Item(old[0][i].1), counts);
                    at = origins[i].after;
                }
                Step::Add(j) => {
                    let text = self.write(Piece::Item(new[j].1), |w| write(w, j));
                    self.splices.push((at..at, text));
                }
                Step::Move(i, _) => {
                    let text = self.storage[origins[i].places[0].clone()].to_owned();
                    self.splices.push((at..at, text));
                }
            }
        }
        true
    }

    fn table(&mut self, origin: &Origin, old: &Block, new: &Block) -> bool {
        let (
            Block::Table { columns, header, rows },
            Block::Table { columns: new_columns, header: new_header, rows: new_rows },
        ) = (old, new)
        else {
            return false;
        };
        let origins = &origin.inner;
        // A header without text is none in the model.
        let empty: Vec<Cell> = columns.iter().map(|_| Cell::new()).collect();
        let has_header = origins.len() == rows.len() + 1;
        let old_header = header.as_ref().or(has_header.then_some(&empty));
        let old: Vec<_> = old_header.into_iter().chain(rows).collect();
        if columns != new_columns || old.len() != origins.len() {
            return false;
        }
        // Without its header a table can only have one that is empty.
        let new_header = new_header.as_ref().or((header.is_none() && has_header).then_some(&empty));
        let new: Vec<_> = new_header.into_iter().chain(new_rows).collect();
        let unit = |row: &Vec<Cell>, is_header: bool| Unit {
            keys: vec![format!("{is_header}{}", row_key(row))],
            kind: is_header.into(),
        };
        let olds: Vec<_> = old.iter().enumerate().map(|(i, row)| unit(row, i == 0 && has_header)).collect();
        let is_new_header = |j: usize| j == 0 && new_header.is_some();
        let news: Vec<_> = new.iter().enumerate().map(|(j, row)| unit(row, is_new_header(j))).collect();
        let can_change = |i: usize, j: usize| {
            let cells = origins[i].inner.iter().zip(old[i].iter().zip(new[j]));
            cells.into_iter().all(|(cell, (a, b))| !cell.places.is_empty() || line_key(a) == line_key(b))
        };
        let write = |w: &mut Writer<'_>, j: usize| w.row(if is_new_header(j) { "th" } else { "td" }, columns, new[j]);
        let Some(mut at) = origin.start else { return false };
        // The first row after the header can be in another part of the table.
        let after = |i: usize| match origins.get(i + 1) {
            Some(next) if i == 0 && has_header => next.places[0].start,
            _ => origins[i].after,
        };
        for step in plan(origins, &olds, &news, &can_change) {
            match step {
                Step::Keep(i) => at = after(i),
                Step::Change(i, j) => {
                    let origin = &origins[i];
                    let change = |e: &mut Self| {
                        can_change(i, j)
                            && origin.inner.iter().zip(columns).zip(old[i].iter().zip(new[j])).all(
                                |((cell, align), (a, b))| {
                                    line_key(a) == line_key(b) || e.cell(cell, a, b, *align, is_new_header(j))
                                },
                            )
                    };
                    self.try_change(origin, change, Piece::Row(new[j]), |w| write(w, j));
                    at = after(i);
                }
                Step::Remove(i, counts) => {
                    self.remove(&origins[i], Piece::Row(old[i]), counts);
                    at = after(i);
                }
                Step::Add(j) => {
                    let text = self.write(Piece::Row(new[j]), |w| write(w, j));
                    self.splices.push((at..at, text));
                }
                Step::Move(i, _) => {
                    let text = self.storage[origins[i].places[0].clone()].to_owned();
                    self.splices.push((at..at, text));
                }
            }
        }
        true
    }

    fn cell(&mut self, origin: &Origin, old: &[Inline], new: &[Inline], align: Option<Align>, is_header: bool) -> bool {
        if self.change_words(origin, old, new) {
            return true;
        }
        let place = &origin.places[0];
        let tag = &self.storage[place.clone()];
        // The server shows all of a `th` in bold.
        if tag.starts_with("<th") && !is_header && !matches!(new, [] | [Inline::Styled(Style::Strong, _)]) {
            let text = self.write(Piece::Line(new), |w| w.cell("td", align, new));
            self.replace(origin, text);
            return true;
        }
        if origin.line.is_some() {
            return self.line(origin, old, new);
        }
        // An element of one tag, `<td/>`.
        let name = tag[1..].split(|c: char| c == '/' || c.is_whitespace()).next().unwrap_or_default();
        let (end, name) = (place.end, format!("</{name}>"));
        let text = self.write(Piece::Line(new), |w| w.line(new));
        self.splices.push((end - "/>".len()..end, format!(">{text}{name}")));
        true
    }
}

/// A part of the old or the new text.
#[derive(Clone, Copy)]
enum Piece<'a> {
    Block(&'a Block),
    Item(&'a [Block]),
    Row(&'a [Cell]),
    Line(&'a [Inline]),
}

impl Piece<'_> {
    /// The letters of each line with what is lost of it. What is lost of an element around several goes with the first.
    fn add_texts(self, origin: Option<&Origin>, texts: &mut Vec<(String, Lost)>) {
        let first = texts.len();
        let of_text = |text: &str| {
            let text: String = text.split_whitespace().collect();
            (!text.is_empty()).then(|| (text, origin.map(Origin::all_lost).unwrap_or_default()))
        };
        let inner: Vec<_> = match self {
            Piece::Line(line) => return texts.extend(of_text(&plain(line))),
            Piece::Row(row) => row.iter().map(|cell| Piece::Line(cell)).collect(),
            Piece::Item(blocks) => blocks.iter().map(Piece::Block).collect(),
            Piece::Block(block) => match block {
                Block::Paragraph(line) | Block::Plain(line) | Block::Heading(_, line) => {
                    return texts.extend(of_text(&plain(line)));
                }
                Block::Code { text, .. } => return texts.extend(of_text(text)),
                Block::Quote(body) | Block::Callout { body, .. } => body.iter().map(Piece::Block).collect(),
                Block::List { items, .. } | Block::Footnotes(items) => {
                    items.iter().map(|item| Piece::Item(item)).collect()
                }
                Block::Tasks(tasks) => tasks.iter().map(|task| Piece::Item(&task.body)).collect(),
                Block::Table { header, rows, .. } => header.iter().chain(rows).map(|row| Piece::Row(row)).collect(),
                Block::Rule => Vec::new(),
            },
        };
        // An empty header is no row of the model, but has an origin.
        let origins = origin.map(|origin| &origin.inner[origin.inner.len().saturating_sub(inner.len())..]);
        for (i, piece) in inner.iter().enumerate() {
            piece.add_texts(origins.and_then(|origins| origins.get(i)), texts);
        }
        if let (Some(origin), Some((_, lost))) = (origin, texts.get_mut(first)) {
            lost.extend(origin.lost.clone());
            lost.extend(origin.shell.clone());
        }
    }
}

/// Whether it is a line without an element of its own, such as one right in a list item or a layout.
fn is_bare(origin: &Origin) -> bool {
    origin.line.is_some() && origin.line.as_ref() == origin.places.first()
}

fn is_code_in_place(origin: &Origin, old: &Block, new: &Block) -> bool {
    let (Block::Code { language: old, .. }, Block::Code { language: new, .. }) = (old, new) else { return false };
    let language = |language: &Option<String>| shown_language(language.as_deref().unwrap_or_default()).to_owned();
    language(old) == language(new) && origin.line.is_some()
}

/// Blocks of one kind can take the place of each other.
fn kind(block: &Block) -> u8 {
    match block {
        // The line that stands for a macro is none of text, and neither is an image.
        Block::Paragraph(line) | Block::Plain(line) => match &line[..] {
            [Inline::Image { .. }] => 18,
            _ => plain(line).starts_with("[macro ").into(),
        },
        Block::Heading(..) => 2,
        Block::Code { .. } => 3,
        Block::Quote(_) => 4,
        Block::List { ordered, .. } => 5 + u8::from(*ordered),
        Block::Tasks(_) => 7,
        Block::Table { .. } => 8,
        Block::Rule => 9,
        Block::Footnotes(_) => 10,
        Block::Callout { kind, .. } => 11 + *kind as u8,
    }
}
