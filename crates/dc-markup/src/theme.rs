//! How what this crate writes looks where a server leaves that open.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::model::Kind;

/// The looks of the texts for each server. What has no value here looks as the server shows it by itself.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Theme {
    pub(crate) jira: Jira,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Jira {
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

#[cfg(test)]
pub(crate) static THEME: std::sync::LazyLock<Theme> =
    std::sync::LazyLock::new(|| serde_json::from_str(include_str!("../tests/common/theme.json")).expect("a theme"));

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
    fn a_name_that_means_nothing_is_an_error() {
        for (theme, name) in [
            ("{\"jirra\": {}}", "jirra"),
            ("{\"jira\": {\"callout\": {}}}", "callout"),
            ("{\"jira\": {\"callouts\": {\"info\": \"#deebff\"}}}", "info"),
        ] {
            let problem = read(theme).err().unwrap_or_default();
            assert!(problem.contains(name), "{theme} gives {problem:?}");
        }
        assert!(read("{}").is_ok());
    }
}
