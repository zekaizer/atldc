//! Inputs and checks of the fuzz targets.

pub mod check;
pub mod jira;
mod known;
pub mod markdown;
pub mod shown;
pub mod storage;
pub mod tree;
pub mod wiki;

use std::sync::LazyLock;

use arbitrary::{Result, Unstructured};
use dc_markup::Theme;

/// That of the tests, which gives a look to all that can have one.
pub static THEME: LazyLock<Theme> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../tests/common/theme.json")).expect("a theme"));

/// The bytes of an input as choices. Without bytes every choice is the first one, so that is the simplest.
struct Choices<'a, 'u> {
    bytes: &'u mut Unstructured<'a>,
    letters: u32,
    /// Two footnotes of one number are none.
    has_notes: bool,
}

impl<'a, 'u> Choices<'a, 'u> {
    fn new(bytes: &'u mut Unstructured<'a>) -> Self {
        Choices { bytes, letters: 0, has_notes: false }
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> Result<T> {
        self.bytes.choose(all).copied()
    }

    fn upto(&mut self, most: u8) -> Result<u8> {
        self.bytes.int_in_range(0..=most)
    }

    /// Once in `count` times.
    fn rarely(&mut self, count: u8) -> Result<bool> {
        Ok(self.upto(count - 1)? == count - 1)
    }

    fn some(&mut self, most: u8) -> Result<u8> {
        Ok(if self.bytes.is_empty() { 0 } else { self.upto(most)? })
    }

    /// A letter that no other place has. Half of them are Chinese, next to which marks work in another way.
    fn letter(&mut self) -> Result<char> {
        self.letters += 1;
        let start = self.of(&[0x4e00, 0x400])?;
        Ok(char::from_u32(start + self.letters).unwrap_or('가'))
    }
}
