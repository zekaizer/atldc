//! How what this crate writes looks where a server leaves that open.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::model::Kind;

/// The looks of the texts for each server. What has no value here looks as the server shows it by itself.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub(crate) images: Option<Images>,
    pub(crate) confluence: Confluence,
    pub(crate) jira: Jira,
}

/// The most that an image without a width in the Markdown has on a page, in pixels. No image gets larger than it is.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Images {
    pub max_width: f64,
    pub max_height: f64,
    /// `max_height` makes no image narrower than this, so what is long and narrow can still be read.
    pub min_width: f64,
}

impl Images {
    /// The width for an image of this width and height.
    pub fn width(&self, (width, height): (f64, f64)) -> f64 {
        width.min((self.max_height * width / height).max(self.min_width).min(self.max_width))
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Confluence {
    /// Of inline code.
    pub code: Css,
    /// Of `<mark>`, which Confluence has no element for. It is found again by all of these rules.
    pub mark: Css,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Jira {
    /// The colour of the text of inline code, which can have no background there.
    pub code: Option<Colour>,
    /// The backgrounds of the panels that callouts become. Of two callouts with one colour, the first comes back.
    pub callouts: BTreeMap<Kind, Colour>,
}

/// `#` and six hexadecimal digits in lower case.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Colour(pub String);

impl TryFrom<String> for Colour {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let digits = text.strip_prefix('#').filter(|digits| digits.len() == 6);
        match digits {
            Some(digits) if digits.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(Self(text.to_ascii_lowercase())),
            _ => Err(format!("{text:?} is not a colour; use # and 6 hexadecimal digits")),
        }
    }
}

/// Rules for the attribute `style` of an element, each with the name of the property and its value.
#[derive(Debug, Default, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct Css(Vec<(String, String)>);

impl TryFrom<String> for Css {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        let rules = text.trim().trim_end_matches(';');
        let rules = rules.split(';').filter(|_| !rules.is_empty()).map(|rule| {
            let (name, value) = rule.split_once(':').unwrap_or_default();
            let (name, value) = (name.trim(), value.trim());
            let is_name = !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
            if is_name && !value.is_empty() && !value.contains(char::is_control) {
                Ok((name.to_owned(), value.to_owned()))
            } else {
                Err(format!("{rule:?} is not a rule of CSS like `color: red`"))
            }
        });
        rules.collect::<Result<_, _>>().map(Self)
    }
}

impl Css {
    /// The rules as they are in the attribute, before what XML needs. Empty if there are none.
    pub fn text(&self) -> String {
        self.0.iter().map(|(name, value)| format!("{name}: {value};")).collect::<Vec<_>>().join(" ")
    }

    /// Whether a page has this value from here. Confluence changes the white space of a rule, and writes `#f1f2f4` as
    /// `rgb(241,242,244)`.
    pub fn has(&self, name: &str, value: &str) -> bool {
        self.0.iter().any(|(known, own)| known == name && stored(own) == stored(value))
    }

    /// Whether an element has all of the rules. `property` gives the value of one. No element has them if there are none.
    pub fn is_on<'e>(&self, property: impl Fn(&str) -> Option<&'e str>) -> bool {
        !self.0.is_empty() && self.0.iter().all(|(name, _)| property(name).is_some_and(|value| self.has(name, value)))
    }
}

/// A value of CSS in one of the forms that mean the same.
pub fn stored(value: &str) -> String {
    let value = value.split_whitespace().collect::<String>().to_ascii_lowercase();
    let digits = value.strip_prefix('#').filter(|digits| digits.len() == 6);
    match digits.and_then(|digits| u32::from_str_radix(digits, 16).ok()) {
        Some(colour) => format!("rgb({},{},{})", colour >> 16, colour >> 8 & 255, colour & 255),
        None => value,
    }
}

#[cfg(test)]
pub(crate) static THEME: std::sync::LazyLock<Theme> =
    std::sync::LazyLock::new(|| serde_json::from_str(include_str!("../tests/common/theme.json")).expect("a theme"));

/// `THEME` without a look for what is in a line, such as an image.
#[cfg(test)]
pub(crate) static UNSTYLED: std::sync::LazyLock<Theme> = std::sync::LazyLock::new(|| {
    let Theme { jira: Jira { callouts, .. }, .. } =
        serde_json::from_str(include_str!("../tests/common/theme.json")).expect("a theme");
    Theme { jira: Jira { callouts, ..Jira::default() }, ..Theme::default() }
});

#[cfg(test)]
mod tests {
    use super::*;

    fn read(theme: &str) -> Result<Theme, String> {
        serde_json::from_str(theme).map_err(|e| e.to_string())
    }

    #[test]
    fn a_colour_cannot_end_the_tag_that_it_is_in() {
        let theme = |colour: &str| read(&format!("{{\"jira\": {{\"callouts\": {{\"note\": \"{colour}\"}}}}}}"));
        assert_eq!(theme("#DEEBff").expect("theme").jira.callouts[&Kind::Note].0, "#deebff");
        for colour in
            ["", "#", "red", "#fff", "deebff0", "#deebff0", "#deebfg", "#deebf}", "#deebf|", " #deebff", "#글글"]
        {
            let problem = theme(colour).err().unwrap_or_default();
            assert!(problem.contains("6 hexadecimal digits"), "{colour:?} gives {problem:?}");
        }
    }

    #[test]
    fn an_image_fits_a_page_and_stays_readable() {
        let images = THEME.images.as_ref().expect("limits");
        for (size, width) in [
            ((1000.0, 800.0), 1000.0),
            ((2560.0, 1440.0), 1000.0),
            ((3000.0, 100.0), 1000.0),
            ((1000.0, 1000.0), 800.0),
            ((600.0, 960.0), 500.0),
            // A height of 800 would need a width of 370, and of 100.
            ((1170.0, 2532.0), 400.0),
            ((1000.0, 8000.0), 400.0),
            // Small ones, and one that is only long.
            ((40.0, 20.0), 40.0),
            ((400.5, 801.0), 400.0),
            ((196.0, 2200.0), 196.0),
        ] {
            assert_eq!(images.width(size), width, "{size:?}");
        }
    }

    #[test]
    fn css_is_found_as_confluence_writes_it() {
        let css = |css: &str| Css::try_from(css.to_owned());
        let code = css(" background-color:var(--a-b, #F1F2F4);padding: 2.0px 4.0px ").expect("CSS");
        assert_eq!(code.text(), "background-color: var(--a-b, #F1F2F4); padding: 2.0px 4.0px;");
        assert!(code.has("background-color", "var(--a-b,#F1F2F4)") && code.has("padding", " 2.0px  4.0px"));
        assert!(!code.has("background-color", "#F1F2F4") && !code.has("color", "var(--a-b,#F1F2F4)"));
        let opaque = css("background-color: #F1F2f4;").expect("CSS");
        assert!(opaque.has("background-color", "rgb(241,242,244)") && opaque.has("background-color", "#f1f2f4"));
        assert!(!opaque.has("background-color", "rgb(241,242,245)"));
        assert_eq!(css("").expect("CSS").text(), "");
        for wrong in ["red", "color:", ": red", "co lor: red", "color: r\ned", "color: 1; red"] {
            let problem = css(wrong).err().unwrap_or_default();
            assert!(problem.contains("like `color: red`"), "{wrong:?} gives {problem:?}");
        }
    }

    #[test]
    fn a_name_that_means_nothing_is_an_error() {
        for (theme, name) in [
            ("{\"jirra\": {}}", "jirra"),
            ("{\"jira\": {\"callout\": {}}}", "callout"),
            ("{\"jira\": {\"callouts\": {\"info\": \"#deebff\"}}}", "info"),
            ("{\"images\": {\"max_width\": 1, \"max_height\": 1, \"min_width\": 1, \"min\": 1}}", "min"),
            ("{\"images\": {\"max_width\": 1}}", "max_height"),
        ] {
            let problem = read(theme).err().unwrap_or_default();
            assert!(problem.contains(name), "{theme} gives {problem:?}");
        }
        assert!(read("{}").is_ok());
    }
}
