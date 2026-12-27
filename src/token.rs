use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::servers::{Product, Selected};

pub struct Token {
    /// The line of `.env` it is from.
    pub variable: String,
    pub value: String,
}

/// The token of one server and product, from the `.env` beside the config. Errors name the line and never its text.
pub fn load(config: &Path, server: &Selected<'_>, product: Product) -> Result<Token, String> {
    let path = config.with_file_name(".env");
    let variable = variable(server.name, product);
    let value = match File::open(&path) {
        Ok(file) => find(&read_private(file, &path)?, &variable).map_err(|e| format!("{} {e}", path.display()))?,
        Err(e) if e.kind() == ErrorKind::NotFound => None,
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    match value {
        Some(value) => Ok(Token { variable, value }),
        None => Err(format!("no token for {product} on server {}; set {variable} in {}", server.name, path.display())),
    }
}

/// Unique per server, as server names have neither upper case nor `_`.
fn variable(server: &str, product: Product) -> String {
    format!("ATLDC_{server}_{product}_TOKEN").to_uppercase().replace('-', "_")
}

fn read_private(mut file: File, path: &Path) -> Result<String, String> {
    let fail = |e| format!("cannot read {}: {e}", path.display());
    if file.metadata().map_err(fail)?.permissions().mode() & 0o077 != 0 {
        return Err(format!("{0} is open to other users; run: chmod 600 {0}", path.display()));
    }
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(fail)?;
    Ok(text)
}

/// `KEY=VALUE` lines with optional `export` and quotes. No escapes, substitution or trailing comments: a token has
/// none of these, and a value that seems to is refused.
fn find(text: &str, variable: &str) -> Result<Option<String>, String> {
    let mut found = None;
    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = index + 1;
        let (key, value) = line.split_once('=').ok_or_else(|| format!("line {at} is not NAME=VALUE"))?;
        if key.strip_prefix("export ").unwrap_or(key).trim() != variable {
            continue;
        }
        let value = value.trim();
        let quoted = ['"', '\''].iter().find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q));
        let value = quoted.unwrap_or(value);
        if value.contains(|c: char| !c.is_ascii_graphic() || c == '"' || c == '\'') {
            return Err(format!("line {at} is not a token: it has a space, a quote or a non-ASCII character"));
        }
        if found.replace(value).is_some() {
            return Err(format!("line {at} sets {variable} again"));
        }
    }
    Ok(found.filter(|value| !value.is_empty()).map(str::to_owned))
}
