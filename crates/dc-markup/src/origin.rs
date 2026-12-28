//! Where the parts of a Markdown text are in the body that it was read from.

use std::ops::Range;

use crate::Lost;

/// A text of the storage format, or an element in a line.
#[derive(Debug)]
pub struct Span {
    pub is_text: bool,
    /// Of the letters that the line shows, the white space not counted.
    pub letters: Range<usize>,
    pub place: Range<usize>,
}

/// Of a block, or of an item, a row or a cell.
///
/// What a body has besides, such as the cells of a layout and empty paragraphs, belongs to no origin.
#[derive(Debug, Default)]
pub struct Origin {
    /// All of it. The blocks in the body of a macro have origins of their own, so what is before and after them are two
    /// places of the macro. Lists that go on with each other are one block. A cell that is covered by another one has none.
    pub places: Vec<Range<usize>>,
    /// What its text or code is made of, if that can change without the elements around it.
    pub line: Option<Range<usize>>,
    /// The texts of its line, or of the title of a callout.
    pub spans: Vec<Span>,
    /// Where what follows it goes.
    pub after: usize,
    /// Where what comes before the first of `inner` goes.
    pub start: Option<usize>,
    /// Where a task says if it is done.
    pub state: Option<Range<usize>>,
    /// Whether it stands or falls with the next one, as both are of one element or have a cell in common.
    pub is_bound: bool,
    /// What is lost of its text.
    pub lost: Lost,
    /// What is lost of the elements around that.
    pub shell: Lost,
    /// The blocks of a quote or an item, the items of a list, the rows of a table or the cells of a row.
    pub inner: Vec<Origin>,
}

impl Origin {
    /// Of one place, without anything lost.
    pub fn of(place: &Range<usize>) -> Self {
        Origin { places: vec![place.clone()], after: place.end, ..Origin::default() }
    }

    pub fn all_lost(&self) -> Lost {
        let mut all = self.lost.clone();
        all.extend(self.shell.clone());
        self.inner.iter().for_each(|origin| all.extend(origin.all_lost()));
        all
    }
}
