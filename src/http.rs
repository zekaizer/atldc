use std::cell::Cell;
use std::collections::HashSet;
use std::fmt::Display;
use std::io::{ErrorKind, Read};
use std::thread::sleep;
use std::time::Duration;

use dc_markup::{Image, Lost};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};
use ureq::typestate::WithBody;
use ureq::{Agent, Body, RequestBuilder, Timeout, http::Response};
use url::Url;

use crate::servers::{Product, Selected};
use crate::token::Token;

const ATTEMPTS: u32 = 3;
/// Longer than this, the caller is better told than kept waiting.
const LONGEST_WAIT: u64 = 30;
const LONGEST_REQUEST: Duration = Duration::from_secs(60);
const LARGEST_ANSWER: u64 = 64 * 1024 * 1024;

/// A request that did not give the wanted answer, with the exit code that says why.
pub struct Failure {
    pub code: u8,
    pub message: String,
    /// The request was a change, and the server may have carried it out.
    pub unsure: bool,
    /// What the server answered with, if that is the failure. None if it does not take the token or asks to wait.
    pub status: Option<u16>,
}

impl Failure {
    pub const OTHER: u8 = 1;
    /// As clap uses for a call it rejects: nothing was changed.
    pub const REFUSED: u8 = 2;
    pub const LOGIN: u8 = 3;
    pub const NOT_FOUND: u8 = 4;
    pub const RATE_LIMIT: u8 = 5;

    pub fn new(code: u8, message: String) -> Self {
        Self { code, message, unsure: false, status: None }
    }

    pub fn refused(message: String) -> Self {
        Self::new(Self::REFUSED, message)
    }

    /// Adds what the caller knows of the state that the failure leaves.
    pub fn and(self, note: &str) -> Self {
        Self { message: format!("{}; {note}", self.message), ..self }
    }

    pub fn if_unsure(self, note: &str) -> Self {
        if self.unsure { self.and(note) } else { self }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Post,
    Put,
    Delete,
}

/// A change, as `write` sends it and `preview` shows it.
#[derive(Serialize)]
pub struct Request {
    pub method: Method,
    pub url: Url,
    /// Null for a DELETE, which has none, and for a file.
    #[serde(skip_serializing_if = "Value::is_null")]
    pub body: Value,
    /// What a POST attaches, in place of a body.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "name_and_size")]
    file: Option<Image>,
    /// What the body lost in the conversion from Markdown. It is shown and not sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    simplified: Option<String>,
    /// Says if an answer, which is null if it is empty, names what was changed.
    #[serde(skip)]
    names: fn(&Value) -> bool,
}

impl Request {
    pub fn post(url: Url, body: Value) -> Self {
        Self { method: Method::Post, url, body, file: None, simplified: None, names: has_id }
    }

    /// A POST that makes nothing with an id, so that `is_done` has to know its answer.
    pub fn act(url: Url, body: Value, is_done: fn(&Value) -> bool) -> Self {
        Self { names: is_done, ..Self::post(url, body) }
    }

    /// Attaches `file` to what has its attachments at `url`, or as a new version to the attachment that is there.
    pub fn attach(url: Url, file: Image) -> Self {
        Self { file: Some(file), ..Self::post(url, Value::Null) }
    }

    pub fn put(url: Url, body: Value) -> Self {
        Self { method: Method::Put, names: |made| made.is_null() || has_id(made), ..Self::post(url, body) }
    }

    pub fn delete(url: Url) -> Self {
        Self { method: Method::Delete, names: Value::is_null, ..Self::post(url, Value::Null) }
    }

    pub fn simplified(self, lost: &Lost) -> Self {
        Self { simplified: (!lost.is_empty()).then(|| lost.to_string()), ..self }
    }
}

fn name_and_size<S: Serializer>(file: &Option<Image>, to: S) -> Result<S::Ok, S::Error> {
    file.as_ref().map(|file| json!({"name": file.name, "bytes": file.content.len()})).serialize(to)
}

/// Talks to one product on one server, with the token of that pair.
pub struct Client<'a> {
    pub server: &'a str,
    pub base: &'a Url,
    product: Product,
    agent: Agent,
    token: Token,
    /// The server has said who the user is.
    known: Cell<bool>,
}

impl<'a> Client<'a> {
    pub fn new(server: &Selected<'a>, product: Product, token: Token) -> Result<Self, String> {
        let roots = match &server.ca_file {
            None => RootCerts::PlatformVerifier,
            Some(path) => {
                let pem = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                let certs: Vec<_> = parse_pem(&pem)
                    .filter_map(|item| match item {
                        Ok(PemItem::Certificate(cert)) => Some(cert),
                        _ => None,
                    })
                    .collect();
                if certs.is_empty() {
                    return Err(format!("{} has no certificate in PEM form", path.display()));
                }
                RootCerts::new_with_certs(&certs)
            }
        };
        // Redirects are not followed: the token must reach no other host, and a login page is no answer.
        let agent = Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent(concat!("atldc/", env!("CARGO_PKG_VERSION")))
            .tls_config(TlsConfig::builder().root_certs(roots).build())
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(LONGEST_REQUEST))
            .build()
            .new_agent();
        Ok(Self { server: server.name, base: server.base, product, agent, token, known: Cell::new(false) })
    }

    /// The answer of the API, which always has `name`.
    pub fn get(&self, path: &[&str], query: &[(&str, &str)], name: &str) -> Result<Value, Failure> {
        self.named(self.any(path, query)?, name)
    }

    /// As `get`, for an answer that is a list and has no names.
    pub fn any(&self, path: &[&str], query: &[(&str, &str)]) -> Result<Value, Failure> {
        let mut url = self.url(path);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        self.ask(|| self.fetch(&url))
    }

    /// All of a list that the server gives in parts, each with some of it in `name`.
    pub fn all(&self, path: &[&str], query: &[(&str, &str)], name: &str) -> Result<Vec<Value>, Failure> {
        let (start, size) = match self.product {
            Product::Jira => ("startAt", "maxResults"),
            Product::Confluence => ("start", "limit"),
        };
        let mut all = Vec::new();
        let mut next = 0;
        loop {
            let mut part = self.get(path, &[query, &[(start, &next.to_string())]].concat(), name)?;
            if let Value::Array(found) = part[name].take() {
                all.extend(found);
            }
            let is_last = match self.product {
                Product::Jira => part["isLast"] != false,
                Product::Confluence => part["_links"]["next"].is_null(),
            };
            if is_last {
                return Ok(all);
            }
            next += part[size].as_u64().unwrap_or(1).max(1);
        }
    }

    /// As `get`, for a question that is a POST with `body`. It must be one that changes nothing on the server.
    pub fn question(&self, path: &[&str], body: &Value, name: &str) -> Result<Value, Failure> {
        let (url, body) = (self.url(path), body.to_string());
        let send = || {
            let request = self.signed(self.agent.post(url.as_str()).content_type("application/json"));
            request.send(body.as_bytes()).map_err(|e| self.unreachable(&e))
        };
        self.named(self.ask(send)?, name)
    }

    fn named(&self, found: Value, name: &str) -> Result<Value, Failure> {
        if found[name].is_null() {
            let Self { server, base, product, .. } = self;
            let message = format!(
                "the answer of server {server} has no {name:?}, unlike those of {product}; is {base} the right URL?"
            );
            return Err(Failure::new(Failure::OTHER, message));
        }
        Ok(found)
    }

    /// The content of an attachment, or `None` if it is larger than `LARGEST_ANSWER`. The server must have accepted the
    /// token in an answer before.
    pub fn download(&self, url: &Url) -> Result<Option<Vec<u8>>, Failure> {
        match body(&mut self.file(url)?) {
            Err(ureq::Error::BodyExceedsLimit(_)) => Ok(None),
            body => body.map(Some).map_err(|e| self.broken_off(&e)),
        }
    }

    /// As `download`, but gives the content to `take` piece by piece, so that it can have any size. It must have `size`
    /// bytes: Confluence answers with 200 and a page if there is no such attachment.
    pub fn copy(
        &self,
        url: &Url,
        size: u64,
        mut take: impl FnMut(&[u8]) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let mut response = self.file(url)?;
        let mut content = response.body_mut().with_config().limit(u64::MAX).reader();
        let mut piece = vec![0; 64 * 1024];
        let mut taken = 0;
        let wrong = |found: String| {
            let message = format!("server {} sent {found} the {size} bytes that the attachment has", self.server);
            Failure::new(Failure::OTHER, message)
        };
        loop {
            match content.read(&mut piece).map_err(|e| self.broken_off(&e))? {
                0 if taken < size => return Err(wrong(format!("{taken} bytes instead of"))),
                0 => return Ok(()),
                length => {
                    taken += length as u64;
                    if taken > size {
                        return Err(wrong("more than".to_owned()));
                    }
                    take(&piece[..length])?;
                }
            }
        }
    }

    /// The answer with the content of an attachment.
    fn file(&self, url: &Url) -> Result<Response<Body>, Failure> {
        let send =
            || self.signed(while_it_moves(self.agent.get(url.as_str()))).call().map_err(|e| self.unreachable(&e));
        self.accepted(self.patiently(send)?)
    }

    fn ask(&self, send: impl Fn() -> Result<Response<Body>, Failure>) -> Result<Value, Failure> {
        let response = self.patiently(send)?;
        let status = response.status().as_u16();
        if matches!(status, 200..300 | 400..500) && status != 401 && !self.logged_in(&response)? {
            return Err(self.not_accepted());
        }
        self.answer(response)
    }

    /// Makes the change. The answer is null if the server has nothing to say about it.
    pub fn send(&self, request: &Request) -> Result<Value, Failure> {
        if let Some(file) = &request.file {
            return self.attach(&request.url, file);
        }
        let (url, body) = (request.url.as_str(), request.body.to_string());
        let with_body = |request: RequestBuilder<WithBody>| {
            self.signed(request.content_type("application/json")).send(body.as_bytes())
        };
        match request.method {
            Method::Post => self.change(|| with_body(self.agent.post(url)), request.names),
            Method::Put => self.change(|| with_body(self.agent.put(url)), request.names),
            Method::Delete => self.change(|| self.signed(self.agent.delete(url)).call(), request.names),
        }
    }

    /// Attaches `image` to what has its attachments at `url`.
    pub fn attach(&self, url: &Url, image: &Image) -> Result<Value, Failure> {
        let Image { name, media_type, content } = image;
        let boundary = boundary(content);
        let head = format!("Content-Disposition: form-data; name=\"file\"; filename=\"{name}\"");
        let start = format!("--{boundary}\r\n{head}\r\nContent-Type: {media_type}\r\n\r\n");
        let body = [start.as_bytes(), content, format!("\r\n--{boundary}--\r\n").as_bytes()].concat();
        let request = || {
            // Without this header the servers take the request for one that a web page forged.
            let request = while_it_moves(self.agent.post(url.as_str())).header("X-Atlassian-Token", "no-check");
            self.signed(request.content_type(format!("multipart/form-data; boundary={boundary}"))).send(&body)
        };
        // Jira gives a list, Confluence one in `results`, or the attachment itself if it has a new version.
        self.change(request, |made| made.is_array() || made["results"].is_array() || has_id(made))
    }

    /// Asks who the user is before the first change: a server that ignores the token could let anyone write. Nothing is
    /// asked after a change, as a failure would then hide that it worked. `names` says if an answer, which is null if it is
    /// empty, names what was changed.
    fn change(
        &self,
        send: impl Fn() -> Result<Response<Body>, ureq::Error>,
        names: fn(&Value) -> bool,
    ) -> Result<Value, Failure> {
        if !self.known.get() {
            self.ask(|| self.fetch(&self.me()))?;
            self.known.set(true);
        }
        let response = self.patiently(|| {
            send().map_err(|e| {
                if unconnected(&e) {
                    return self.unreachable(&e);
                }
                let message = format!("no answer from server {} at {}: {e}", self.server, self.base);
                Failure { unsure: true, ..Failure::new(Failure::OTHER, message) }
            })
        })?;
        let status = response.status().as_u16();
        // A 5xx can come from a proxy that did not wait for the server, or from a step after the change.
        let unsure = matches!(status, 200..300 | 500..);
        let made = match status {
            204 => Ok(Value::Null),
            // Jira has nothing to say about a new link. Its answer can have a length all the same, as it is compressed.
            201 => self
                .content(response)
                .and_then(|content| if content.is_empty() { Ok(Value::Null) } else { self.parsed(&content) }),
            _ => self.answer(response),
        };
        let made = made.map_err(|failure| Failure { unsure, ..failure })?;
        if !names(&made) {
            // With 207 the API of the boards says that it did not rank the issue. An entry has the status and the reasons.
            let refusal = made["entries"].as_array().into_iter().flatten().find_map(|entry| {
                let status = u16::try_from(entry["status"].as_u64()?).ok().filter(|status| *status >= 400)?;
                Some(self.refusal(status, &reasons(entry)))
            });
            return Err(refusal.unwrap_or_else(|| {
                let message = format!("the answer of server {} does not name what was changed", self.server);
                Failure { unsure: true, ..Failure::new(Failure::OTHER, message) }
            }));
        }
        Ok(made)
    }

    /// Repeats a request that is answered with 429, which says that the server did not process it. If the answer does not
    /// say how long to wait, each wait is twice the one before.
    fn patiently(&self, send: impl Fn() -> Result<Response<Body>, Failure>) -> Result<Response<Body>, Failure> {
        let mut attempt = 1;
        loop {
            let response = send()?;
            if response.status() != 429 {
                return Ok(response);
            }
            let wait =
                header(&response, "Retry-After").and_then(|value| value.parse().ok()).unwrap_or(1 << (attempt - 1));
            if attempt == ATTEMPTS || wait > LONGEST_WAIT {
                let message = format!("rate limit of server {}; try again in {wait} seconds", self.server);
                return Err(Failure::new(Failure::RATE_LIMIT, message));
            }
            sleep(Duration::from_secs(wait));
            attempt += 1;
        }
    }

    fn fetch(&self, url: &Url) -> Result<Response<Body>, Failure> {
        self.signed(self.agent.get(url.as_str())).call().map_err(|e| self.unreachable(&e))
    }

    fn signed<B>(&self, request: RequestBuilder<B>) -> RequestBuilder<B> {
        let request = request.header("Accept", "application/json");
        request.header("Authorization", format!("Bearer {}", self.token.value))
    }

    pub fn url(&self, path: &[&str]) -> Url {
        below(self.base, path)
    }

    /// Where the server says who the user is.
    fn me(&self) -> Url {
        match self.product {
            Product::Jira => self.url(&["rest", "api", "2", "myself"]),
            Product::Confluence => self.url(&["rest", "api", "user", "current"]),
        }
    }

    /// Confluence before 9 answers a wrong token as if there were none: a page looks missing and a search finds less.
    /// The header with the user name is then absent, but a proxy can drop it too, so its absence is checked.
    fn logged_in(&self, response: &Response<Body>) -> Result<bool, Failure> {
        if header(response, "X-AUSERNAME").is_some_and(|user| user != "anonymous") {
            return Ok(true);
        }
        let me = self.patiently(|| self.fetch(&self.me()))?;
        let user = match me.status().as_u16() {
            401 | 403 => return Ok(false),
            404 => Value::Null,
            _ => self.answer(me)?,
        };
        // Confluence has a `type`, Jira a `name`.
        if !user["type"].is_string() && !user["name"].is_string() {
            let message =
                format!("server {} does not say who the user is; is {} the right URL?", self.server, self.base);
            return Err(Failure::new(Failure::OTHER, message));
        }
        Ok(user["type"] != "anonymous")
    }

    fn unreachable(&self, error: &ureq::Error) -> Failure {
        // The server can also need too long, as for a search that is too wide.
        let is_late = matches!(error, ureq::Error::Timeout(_)) && !unconnected(error);
        let problem = if is_late { "no answer from" } else { "cannot reach" };
        Failure::new(Failure::OTHER, format!("{problem} server {} at {}: {error}", self.server, self.base))
    }

    fn broken_off(&self, error: &impl Display) -> Failure {
        Failure::new(Failure::OTHER, format!("the answer of server {} broke off: {error}", self.server))
    }

    fn not_accepted(&self) -> Failure {
        let message = format!("server {} does not accept the token {}", self.server, self.token.variable);
        Failure::new(Failure::LOGIN, message)
    }

    fn answer(&self, response: Response<Body>) -> Result<Value, Failure> {
        let status = Some(response.status().as_u16());
        self.parsed(&self.content(response)?).map_err(|failure| Failure { status, ..failure })
    }

    fn parsed(&self, content: &[u8]) -> Result<Value, Failure> {
        let message = format!("the answer of server {} is not JSON; is {} the right URL?", self.server, self.base);
        serde_json::from_slice(content).map_err(|_| Failure::new(Failure::OTHER, message))
    }

    fn content(&self, response: Response<Body>) -> Result<Vec<u8>, Failure> {
        body(&mut self.accepted(response)?).map_err(|e| self.broken_off(&e))
    }

    /// The answer if it is what was asked for, and else what the server says is wrong.
    fn accepted(&self, mut response: Response<Body>) -> Result<Response<Body>, Failure> {
        let server = self.server;
        let status = response.status().as_u16();
        if status == 401 {
            return Err(self.not_accepted());
        }
        if let Some(target) = header(&response, "Location").filter(|_| (300..400).contains(&status)) {
            let target = target.split('?').next().unwrap_or_default();
            let message = format!("server {server} redirects to {target}; check its URL in the config");
            return Err(Failure { status: Some(status), ..Failure::new(Failure::OTHER, message) });
        }
        if (200..300).contains(&status) {
            return Ok(response);
        }
        let body = body(&mut response).map_err(|e| self.broken_off(&e))?;
        let reasons = match serde_json::from_slice(&body) {
            Ok(body) => reasons(&body),
            // The API says in JSON what it does not have.
            Err(_) if status == 404 => format!("; is {} the right URL?", self.base),
            Err(_) => reason(&words(&String::from_utf8_lossy(&body))),
        };
        Err(self.refusal(status, &reasons))
    }

    fn refusal(&self, status: u16, reasons: &str) -> Failure {
        let code = if matches!(status, 403 | 404) { Failure::NOT_FOUND } else { Failure::OTHER };
        let message = format!("server {} answered {status}{reasons}", self.server);
        Failure { status: Some(status), ..Failure::new(code, message) }
    }
}

/// What needs no encoding in a path. Confluence takes a `+` for a space and refuses a `[`, though a URL may have both.
const PLAIN: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

/// A URL below the base URL of a server.
pub fn below(base: &Url, path: &[&str]) -> Url {
    let mut url = base.clone();
    let start = base.path().trim_end_matches('/');
    let path = path.iter().map(|segment| format!("/{}", utf8_percent_encode(segment, PLAIN)));
    url.set_path(&(start.to_owned() + &path.collect::<String>()));
    url
}

/// Each issue, page and comment that is made or changed comes back with its id.
fn has_id(made: &Value) -> bool {
    made["id"].is_string()
}

/// Whether the error came before there was a connection, so that the server cannot have seen the request.
fn unconnected(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::HostNotFound | ureq::Error::Timeout(Timeout::Resolve | Timeout::Connect) => true,
        ureq::Error::Io(e) => e.kind() == ErrorKind::ConnectionRefused,
        _ => false,
    }
}

/// Lets a request take as long as it needs for an attachment, and ends it when nothing moves for a minute.
fn while_it_moves<B>(request: RequestBuilder<B>) -> RequestBuilder<B> {
    let longest = Some(LONGEST_REQUEST);
    request.config().timeout_global(None).timeout_per_read(longest).timeout_per_write(longest).build()
}

fn body(response: &mut Response<Body>) -> Result<Vec<u8>, ureq::Error> {
    response.body_mut().with_config().limit(LARGEST_ANSWER).read_to_vec()
}

/// A boundary for a request with `content`, which must not have it.
fn boundary(content: &[u8]) -> String {
    const START: &[u8] = b"atldc-";
    // `atldc-1` is also in `atldc-12`. More digits are never needed: a content with all numbers of 8 has over 1 GB.
    let mut taken = HashSet::new();
    for (place, _) in content.windows(START.len()).enumerate().filter(|(_, part)| *part == START) {
        let digits = content[place + START.len()..].iter().take(8).take_while(|byte| byte.is_ascii_digit());
        digits.fold(0, |number, digit| {
            let number = number * 10 + u32::from(digit - b'0');
            taken.insert(number);
            number
        });
    }
    let free = (0..).find(|number| !taken.contains(number)).unwrap_or_default();
    format!("atldc-{free}")
}

fn header(response: &Response<Body>, name: &str) -> Option<String> {
    Some(response.headers().get(name)?.to_str().ok()?.to_owned())
}

/// Jira has `errorMessages` and `errors`, by field or as a list, and Confluence has `message`. An app or a proxy that
/// stands before the API can have any other form, which is given as it is.
fn reasons(body: &Value) -> String {
    let general = [&body["errorMessages"], &body["errors"]].into_iter().filter_map(Value::as_array).flatten();
    let general = general.chain([&body["message"]]);
    let mut all: Vec<String> = general.filter_map(|m| m.as_str().map(str::to_owned)).collect();
    let fields = body["errors"].as_object().into_iter().flatten();
    all.extend(fields.map(|(field, m)| format!("{field}: {}", m.as_str().unwrap_or_default())));
    if all.is_empty() {
        return match body {
            Value::String(text) => reason(&words(text)),
            Value::Object(fields) if !fields.is_empty() => reason(&body.to_string()),
            Value::Array(items) if !items.is_empty() => reason(&body.to_string()),
            _ => String::new(),
        };
    }
    all.iter().map(|reason| format!(": {reason}")).collect()
}

/// `text` as the reason of a refusal. It can be a whole page, whose start is enough.
fn reason(text: &str) -> String {
    const LONGEST: usize = 300;
    let start: String = text.chars().take(LONGEST).collect();
    let more = if start.len() < text.len() { "…" } else { "" };
    if text.is_empty() { String::new() } else { format!(": {start}{more}") }
}

/// The text on one line, without the tags if it is a page in HTML or XML.
fn words(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text.trim_start();
    if rest.starts_with('<') {
        while let Some((before, tag)) = rest.split_once('<') {
            out += before;
            out.push(' ');
            let is =
                |tag: &str, name: &str| tag.get(..name.len()).is_some_and(|start| start.eq_ignore_ascii_case(name));
            // Their content is no text, and can have a `<`.
            let end = match ["script", "style"].into_iter().find(|name| is(tag, name)) {
                Some(name) => tag.match_indices("</").map(|(at, _)| &tag[at + 2..]).find(|end| is(end, name)),
                None => Some(tag),
            };
            rest = end.and_then(|end| end.split_once('>')).map_or("", |(_, after)| after);
        }
    }
    out += rest;
    out.split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
