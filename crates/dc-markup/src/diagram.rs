//! Attached images as the code blocks that they are drawn from.

use std::collections::{BTreeSet, HashMap};

use crate::markdown::fence;
use crate::svg::Drawing;
use crate::theme::Images;
use crate::{Files, Lost, source};

/// How many bytes the code blocks of a text can have in all, as a short body can show a large diagram many times.
const MOST_CODE: usize = 1_000_000;

struct Diagram {
    code: String,
    title: String,
    /// The width that a write gives the image, and the one that it has by itself.
    widths: [Option<u32>; 2],
}

pub struct Diagrams<'f> {
    file: Files<'f>,
    limits: Option<Images>,
    /// By the name of the attachment. `None` is one without a source.
    read: HashMap<String, Option<Diagram>>,
    left: usize,
    /// The names of those that the text has as code blocks.
    pub names: BTreeSet<String>,
}

impl<'f> Diagrams<'f> {
    pub fn new(file: Files<'f>, limits: Option<Images>) -> Self {
        Diagrams { file, limits, read: HashMap::new(), left: MOST_CODE, names: BTreeSet::new() }
    }

    /// The code block for an image. `None` is one that stays an image.
    ///
    /// What the image has here and would not have after a write of the block is lost.
    pub fn code(&mut self, name: &str, [alt, title]: [&str; 2], width: Option<u32>, lost: &mut Lost) -> Option<String> {
        if !self.read.contains_key(name) {
            let diagram = (self.file)(name).and_then(|file| {
                let block = source(file.content)?;
                let drawing = Drawing::from_file(file.content, "")?;
                let widths = [self.limits, None].map(|limits| drawing.width(limits));
                Some(Diagram { code: fence(&block.info, &block.text), title: drawing.title, widths })
            });
            self.read.insert(name.to_owned(), diagram);
        }
        let diagram = self.read.get(name)?.as_ref()?;
        self.left = self.left.checked_sub(diagram.code.len())?;
        if !title.is_empty() || !(alt.is_empty() || alt == diagram.title) {
            lost.add("image text");
        }
        if width.is_some() && !diagram.widths.contains(&width) {
            lost.add("image size");
        }
        self.names.insert(name.to_owned());
        Some(diagram.code.clone())
    }
}
