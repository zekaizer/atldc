//! How what atldc writes looks. No other code has a colour in it.

use std::sync::LazyLock;

use dc_markup::Theme;

/// For the texts of pages, issues and comments.
pub static MARKUP: LazyLock<Theme> =
    LazyLock::new(|| toml::from_str(include_str!("../themes/default/markup.toml")).expect("the theme is valid"));

/// For diagrams that name no theme of their own, in the form that merman calls Theme v2. It extends none of the themes of
/// merman, so a new version of one changes no drawing.
pub const MERMAID: &str = include_str!("../themes/default/mermaid.json");
