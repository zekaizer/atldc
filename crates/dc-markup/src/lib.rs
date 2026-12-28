//! Converts between Markdown and the text formats of Jira and Confluence Data Center.
//!
//! Text in, text out: no network, no files, no clock. The same input gives the same output.

mod attached;
mod blocks;
mod diagram;
mod keep;
mod markdown;
mod model;
mod origin;
mod parse;
mod raster;
mod read;
mod sequence;
mod space;
mod storage;
mod svg;
mod theme;
mod wiki;
mod wiki_read;
mod words;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use attached::attached_names;
pub use keep::{Changed, Stored, change_storage};
pub use model::{Macro, USER_KEY, is_user};
pub use raster::has_image_ending;
pub use read::storage_to_markdown;
pub use space::with_space_key;
pub use storage::markdown_to_storage;
pub use svg::{hash, is_image, own_images};
pub use svg_source::{CodeBlock, source, with_source};
pub use theme::Theme;
pub use wiki::markdown_to_wiki;
pub use wiki_read::wiki_to_markdown;

use model::{Inline, Kind, labels};

/// Draws a code block as an SVG file. `None` is one of a language that this does not draw, and an error says why it cannot
/// draw this one.
pub type Draw<'a> = &'a dyn Fn(&CodeBlock) -> Option<Result<String, String>>;

/// Gives the file that has an attached image by the name of the attachment, if there is such a file.
pub type Files<'a> = &'a dyn Fn(&str) -> Option<File<'a>>;

/// Gives the name of the user that Confluence knows by a key, if there is one.
pub type Users<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The Confluence macros that show code blocks, by the language of the block. No two languages have the same macro, and none
/// has `code`, which shows the blocks of all other languages.
pub type Macros = BTreeMap<String, String>;

pub struct File<'a> {
    /// From the folder of the Markdown.
    pub path: String,
    pub content: &'a [u8],
}

pub struct Converted {
    pub text: String,
    pub lost: Lost,
    /// The names of the attached images whose files the text shows.
    pub files: BTreeSet<String>,
    /// The names of the attached images that the text has as the code blocks that they are drawn from. One that the text
    /// also has as an image is in `files` too.
    pub as_code: BTreeSet<String>,
    /// As in `Body`.
    pub users: BTreeSet<String>,
}

/// A body in the format of a server.
#[derive(Default)]
pub struct Body {
    pub text: String,
    pub lost: Lost,
    /// No two have the same name.
    pub images: Vec<Image>,
    /// The macros of `Macros` that the text has.
    pub macros: BTreeSet<String>,
    /// Those that the text has from the notation `[macro NAME: KEY=VALUE]`, without the ones that an old body has too. One
    /// that has a body there is text here.
    pub new_macros: Vec<NewMacro>,
    /// What the mentions of the text have between `[~` and `]`: the name of a user, or `userkey:` and the key of one that
    /// Confluence knows no name of. In a `Body` one can have a name that `is_user` says no to. Then it is only text there.
    pub users: BTreeSet<String>,
}

/// A macro without a body, or a change of the parameters of any macro.
#[derive(Clone)]
pub struct NewMacro {
    pub shown: Macro,
    /// Of a macro that the old body has, the names of the parameters that it has there. `shown` then has only the new and
    /// the changed ones.
    pub before: Option<Vec<String>>,
}

/// The type of the callout, like `note`, that a macro of Confluence is in Markdown.
pub fn callout_of(macro_name: &str) -> Option<&'static str> {
    Kind::of_macro(macro_name).map(Kind::name)
}

/// An image that the text of a body refers to by its name. The server shows it once a file of this name is attached.
///
/// What has the same name has the same content, also in another body.
pub struct Image {
    pub name: String,
    /// `image/svg+xml`, for example.
    pub media_type: Cow<'static, str>,
    pub content: Vec<u8>,
}

/// What the text does not show as the input does, with how often.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Lost(BTreeMap<String, usize>);

impl Lost {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The name of a macro may have a line break.
    fn add(&mut self, what: &str) {
        *self.0.entry(what.replace(char::is_control, " ")).or_default() += 1;
    }

    fn add_macro(&mut self, name: &str) {
        self.add(&format!("macro {name}"));
    }

    fn has_macro(&self, name: &str) -> bool {
        self.0.contains_key(&format!("macro {name}"))
    }

    /// Whether it had one more, which it now has no longer.
    fn take_macro(&mut self, name: &str) -> bool {
        let is_there = self.has_macro(name);
        self.remove(&Lost([(format!("macro {name}"), 1)].into()));
        is_there
    }

    /// The mentions and the macros of a title that is only text.
    fn add_labels(&mut self, title: &[Inline]) {
        for label in labels(title) {
            match label {
                Inline::Macro(shown) => self.add_macro(&shown.name),
                _ => self.add("mention in a title"),
            }
        }
    }

    /// What is in both, of what `is_meant` is for.
    fn common(&self, other: &Lost, is_meant: impl Fn(&str) -> bool) -> Lost {
        let both = self.0.iter().filter(|(what, _)| is_meant(what)).filter_map(|(what, count)| {
            let other = other.0.get(what)?;
            Some((what.clone(), *count.min(other)))
        });
        Lost(both.collect())
    }

    /// As far as it is in here.
    fn remove(&mut self, less: &Lost) {
        for (what, count) in &less.0 {
            if let Some(known) = self.0.get_mut(what) {
                *known = known.saturating_sub(*count);
            }
        }
        self.0.retain(|_, count| *count > 0);
    }

    pub fn extend(&mut self, more: Lost) {
        for (what, count) in more.0 {
            *self.0.entry(what).or_default() += count;
        }
    }
}

/// `colour (2), macro toc`
impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, (what, count)) in self.0.iter().enumerate() {
            f.write_str(if i == 0 { "" } else { ", " })?;
            f.write_str(what)?;
            if *count > 1 {
                write!(f, " ({count})")?;
            }
        }
        Ok(())
    }
}
