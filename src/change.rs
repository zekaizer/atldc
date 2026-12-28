//! What a change finds on the server and what it is made of.

use std::collections::BTreeSet;

use dc_markup::own_images;
use url::Url;

use crate::http::{Failure, Request};

/// A body on the server that a command replaces, or deletes with all that has it.
pub struct Old {
    /// `page 123 Notes`, for example.
    pub name: String,
    /// What a browser shows it at.
    pub url: Url,
    pub body: String,
    /// What `body` is written in.
    pub format: &'static str,
    /// What Markdown cannot hold of the parts of `body` that a change replaces.
    pub loss: Option<String>,
    /// What Markdown cannot hold and is gone together with its text.
    pub removed: Option<String>,
    /// As in `dc_markup::Changed`.
    pub broken_links: BTreeSet<String>,
    /// Who `body` mentions, as in `dc_markup::Body`. Empty for a page and its comments, where `change_storage` compares them.
    pub users: BTreeSet<String>,
}

impl Old {
    /// Refuses if the body is not the one that was read. The refusal keeps the hash of the present one to itself: with it,
    /// the next call could skip the reading.
    pub fn check(&self, hash: &str) -> Result<(), Failure> {
        if crate::body_hash(&self.body) == hash {
            return Ok(());
        }
        let name = &self.name;
        Err(Failure::refused(format!("the body of {name} does not have the hash {hash}; {UNCHANGED}; read it again")))
    }
}

/// Changes that have no text, one for each request.
pub struct Steps {
    /// `issue PROJ-1 Login fails`, for example.
    pub name: String,
    /// What a browser shows it at.
    pub url: Url,
    /// What the request changes, with a line for each `NAME: old -> new`. None if all is as it is to be, and `name` then
    /// says why.
    pub steps: Vec<(String, Request)>,
}

pub struct Attachment {
    /// Where a DELETE goes.
    pub url: Url,
    pub name: String,
}

/// What an issue or a page has.
#[derive(Default)]
pub struct Contents {
    pub attachments: Vec<Attachment>,
    /// In the format of the server or in JSON. Neither changes the name of an image of atldc.
    pub texts: Vec<String>,
}

impl Contents {
    /// The images that atldc attached and that no text has.
    pub fn unused(self) -> Vec<Attachment> {
        let is_own = |name: &str| own_images(name).contains(name);
        let is_shown = |name: &str| self.texts.iter().any(|text| text.contains(name));
        self.attachments.into_iter().filter(|a| is_own(&a.name) && !is_shown(&a.name)).collect()
    }
}

/// The names of the images that nothing shows any more once `new` is in the place of `old`. `contents` gives what is
/// there now, and is asked only if there can be such an image.
pub fn unshown(old: &str, new: &str, contents: impl Fn() -> Result<Contents, Failure>) -> Result<Vec<String>, Failure> {
    let gone: Vec<_> = own_images(old).into_iter().filter(|name| !new.contains(name)).collect();
    if gone.is_empty() {
        return Ok(Vec::new());
    }
    let mut contents = contents()?;
    // A text that somebody has just changed is not `old` any more, and what it shows stays.
    if let Some(at) = contents.texts.iter().position(|text| text == old) {
        contents.texts.swap_remove(at);
    }
    let unused = contents.unused();
    Ok(gone.into_iter().filter(|name| unused.iter().any(|image| image.name == *name)).collect())
}

pub const UNCHANGED: &str = "nothing was changed";

pub const WIKI: &str = "Jira wiki markup";
pub const STORAGE: &str = "Confluence storage format";

pub fn unshown_text(names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let names = names.join(", ");
    format!("no longer shown, but still attached: {names}; delete-unused-images deletes such images\n")
}
