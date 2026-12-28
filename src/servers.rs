use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use dc_markup::{CodeBlock, Macros};
use serde::Deserialize;
use url::Url;

#[derive(Clone, Copy)]
pub enum Product {
    Jira,
    Confluence,
}

impl fmt::Display for Product {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Product::Jira => "Jira",
            Product::Confluence => "Confluence",
        })
    }
}

/// What a call does to the server. The config can refuse all but `Read`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Delete,
}

/// What decides the server of a call.
pub struct Call<'a> {
    pub product: Product,
    /// The issues or pages the call names, as typed: an id or a URL each.
    pub targets: Vec<&'a String>,
    pub server: Option<&'a String>,
    pub access: Access,
    pub json: bool,
}

pub struct Selected<'a> {
    pub name: &'a str,
    pub base: &'a Url,
    /// The only CA to trust for this server, instead of those of the system.
    pub ca_file: Option<PathBuf>,
    pub confluence_macros: &'a Macros,
    /// The file that says all this.
    pub config: &'a Path,
}

pub struct Config {
    pub path: PathBuf,
    servers: BTreeMap<String, Server>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    servers: BTreeMap<String, Server>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Server {
    jira: Option<Url>,
    confluence: Option<Url>,
    #[serde(default)]
    read_only: bool,
    #[serde(default)]
    allow_delete: bool,
    ca_file: Option<PathBuf>,
    #[serde(default)]
    confluence_macros: Macros,
}

impl Server {
    fn base(&self, product: Product) -> Option<&Url> {
        match product {
            Product::Jira => self.jira.as_ref(),
            Product::Confluence => self.confluence.as_ref(),
        }
    }
}

impl Config {
    pub fn load() -> Result<Self, String> {
        let path = config_path()?;
        let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let file: File = toml::from_str(&text).map_err(|e| describe(&path, &text, &e))?;
        for (name, server) in &file.servers {
            if !is_name(name) {
                let rule = "use lower-case letters, digits and -, and start with a letter or digit";
                return Err(format!("{}: {name:?} is not a server name; {rule}", path.display()));
            }
            for base in [&server.jira, &server.confluence].into_iter().flatten() {
                if !base.username().is_empty() || base.password().is_some() {
                    let problem = "a URL has a user name or password; atldc signs in with the token in .env only";
                    return Err(format!("{}: server {name}: {problem}", path.display()));
                }
                if !matches!(base.scheme(), "http" | "https") {
                    return Err(format!("{}: server {name}: {base} is not an http or https URL", path.display()));
                }
            }
            let mut languages = BTreeMap::new();
            for (language, code) in &server.confluence_macros {
                let block = CodeBlock { info: language.clone(), text: String::new() };
                let problem = if language.is_empty() || block.language() != language {
                    format!("{language:?} is not a language; use one word, as after the ``` of a code block")
                } else if code.is_empty() || code.contains(char::is_control) {
                    format!("the macro for {language} is empty or has a control character")
                } else if code == "code" {
                    format!("the macro is code for {language}, but that one shows the blocks of every language")
                } else if let Some(other) = languages.insert(code, language) {
                    format!("the macro is the same for {other} and {language}; it needs one for each")
                } else {
                    continue;
                };
                return Err(format!("{}: server {name}: confluence_macros: {problem}", path.display()));
            }
        }
        Ok(Self { path, servers: file.servers })
    }

    /// The one server the call can mean. Refuses instead of choosing: the same id can be another issue or page on
    /// another server.
    pub fn select(&self, call: &Call<'_>) -> Result<Selected<'_>, String> {
        let product = call.product;
        let dir = self.path.parent().unwrap_or(Path::new(""));
        let all: Vec<Selected<'_>> = self
            .servers
            .iter()
            .filter_map(|(name, s)| {
                Some(Selected {
                    name,
                    base: s.base(product)?,
                    ca_file: s.ca_file.as_ref().map(|file| dir.join(file)),
                    confluence_macros: &s.confluence_macros,
                    config: &self.path,
                })
            })
            .collect();
        if all.is_empty() {
            return Err(format!("no server in {} has {product}", self.path.display()));
        }
        let listed = names(&all);

        let mut left = all;
        if let Some(server) = call.server {
            left.retain(|s| s.name == server);
            if left.is_empty() {
                let problem = if self.servers.contains_key(server) { "has no" } else { "is not registered for" };
                return Err(format!("server {server} {problem} {product}; servers with {product}: {listed}"));
            }
        }
        // No key or id has a colon, and `https:/host` is a URL as well.
        for url in call.targets.iter().filter(|target| target.contains(':')) {
            let parsed = Url::parse(url).map_err(|e| format!("{url}: {e}"))?;
            let owners = self.owners(product, &parsed);
            if owners.is_empty() {
                return Err(format!("{url} is on no registered {product} server; servers with {product}: {listed}"));
            }
            let asked = names(&left);
            left.retain(|s| owners.contains(&s.name));
            if left.is_empty() {
                return Err(format!("{url} is on server {}, not on {asked}", owners.join(", ")));
            }
        }
        if left.len() > 1 {
            return Err(format!("several servers have {product}; name one with --server: {}", names(&left)));
        }

        let selected = left.remove(0);
        let (name, path) = (selected.name, self.path.display());
        let server = &self.servers[name];
        match call.access {
            Access::Write | Access::Delete if server.read_only => {
                Err(format!("server {name} is read_only in {path}; read and preview still work"))
            }
            Access::Delete if !server.allow_delete => {
                let rule = "write deletes only with allow_delete = true for the server";
                Err(format!("{rule}, which server {name} does not have in {path}; preview still works"))
            }
            Access::Read | Access::Write | Access::Delete => Ok(selected),
        }
    }

    /// The servers whose base URL holds `url`. More than one only if they have the same base URL.
    fn owners(&self, product: Product, url: &Url) -> Vec<&str> {
        let depth = |base: &Url| base.path().trim_end_matches('/').len();
        let holding: Vec<(&str, usize)> = self
            .servers
            .iter()
            .filter_map(|(name, s)| {
                s.base(product).filter(|base| holds(base, url)).map(|base| (name.as_str(), depth(base)))
            })
            .collect();
        let deepest = holding.iter().map(|(_, depth)| *depth).max();
        holding.into_iter().filter(|(_, depth)| Some(*depth) == deepest).map(|(name, _)| name).collect()
    }
}

/// Each name must give its own token variable, so nothing that upper-casing or `-` to `_` would merge is allowed.
fn is_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn names(servers: &[Selected<'_>]) -> String {
    servers.iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
}

/// Same scheme, host and port, and a path at or below the base path.
fn holds(base: &Url, url: &Url) -> bool {
    base.origin() == url.origin()
        && url
            .path()
            .strip_prefix(base.path().trim_end_matches('/'))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn config_path() -> Result<PathBuf, String> {
    // The XDG specification tells programs to ignore a relative path here.
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
    let dir = xdg.or_else(|| std::env::home_dir().map(|home| home.join(".config")));
    Ok(dir.ok_or("neither XDG_CONFIG_HOME nor HOME is set")?.join("atldc/config.toml"))
}

/// Leaves out the source line that the error's own Display quotes, and a string in its message: they can hold a token.
fn describe(path: &Path, text: &str, error: &toml::de::Error) -> String {
    let at = error.span().and_then(|span| text.get(..span.start));
    let line = at.map_or(String::new(), |before| format!(" line {}", before.matches('\n').count() + 1));
    let message = match error.message().split_once('"') {
        Some((before, rest)) => rest.rsplit_once('"').map(|(_, after)| format!("{before}\"...\"{after}")),
        None => None,
    };
    format!("{}{line}: {}", path.display(), message.as_deref().unwrap_or(error.message()))
}
