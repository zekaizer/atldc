//! Draws Mermaid. No other file knows the library.

use dc_markup::CodeBlock;
use merman::{RenderError, Renderer};

/// As `dc_markup::Draw`.
pub fn draw(block: &CodeBlock) -> Option<Result<String, String>> {
    (block.language() == "mermaid").then(|| {
        let drawn = Renderer::new().render_svg(&block.text);
        drawn.map(|svg| svg.svg().to_owned()).map_err(|error| match line(&error, &block.text) {
            Some(line) => format!("line {line} of the block: {error}"),
            None => error.to_string(),
        })
    })
}

/// The line of `text` that the error is about, from 1.
fn line(error: &RenderError, text: &str) -> Option<usize> {
    let RenderError::Parse(error) = error else { return None };
    let (before, after) = text.split_at_checked(error.terminal_diagnostic_details().span?.start)?;
    // What is missing at the end is missing from the last line that has something.
    let before = if after.trim().is_empty() { text.trim_end() } else { before };
    Some(1 + before.matches('\n').count())
}
