//! Draws Mermaid. No other file knows the library.

use std::sync::LazyLock;

use dc_markup::CodeBlock;
use merman::theme::{ThemeCompiler, ThemePrecedence, ThemeSelection};
use merman::{RenderError, Renderer};

/// The look of a diagram that names no theme of its own, in the form that merman calls Theme v2. It extends none of
/// the themes of merman, so a new version of one changes no drawing.
const THEME: &str = include_str!("mermaid-theme.json");

static RENDERER: LazyLock<Renderer> = LazyLock::new(|| {
    let theme = ThemeCompiler::new().compile_json(THEME.as_bytes(), None).expect("THEME is valid");
    let theme = ThemeSelection::compiled(theme).with_precedence(ThemePrecedence::Source);
    Renderer::builder().with_native_theme(theme).build().expect("the renderer needs nothing else")
});

/// As `dc_markup::Draw`.
pub fn draw(block: &CodeBlock) -> Option<Result<String, String>> {
    (block.language() == "mermaid").then(|| {
        let drawn = RENDERER.render_svg(&block.text);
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
