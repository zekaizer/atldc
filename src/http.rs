use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;
use ureq::tls::{PemItem, RootCerts, TlsConfig, parse_pem};
use ureq::{Agent, Body, http::Response};
use url::Url;

use crate::servers::{Product, Selected};
use crate::token::Token;

const ATTEMPTS: u32 = 3;
/// Longer than this, the caller is better told than kept waiting.
const LONGEST_WAIT: u64 = 30;
const LARGEST_ANSWER: u64 = 64 * 1024 * 1024;

/// A request that did not give the wanted answer, with the exit code that says why.
pub struct Failure {
    pub code: u8,
    pub message: String,
}

impl Failure {
    pub const OTHER: u8 = 1;
    pub const LOGIN: u8 = 3;
    pub const NOT_FOUND: u8 = 4;
    pub const RATE_LIMIT: u8 = 5;

    pub fn new(code: u8, message: String) -> Self {
        Self { code, message }
    }
}

/// Talks to one product on one server, with the token of that pair.
pub struct Client<'a> {
    pub server: &'a str,
    pub base: &'a Url,
    product: Product,
    agent: Agent,
    token: Token,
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
            .timeout_global(Some(Duration::from_secs(60)))
            .build()
            .new_agent();
        Ok(Self { server: server.name, base: server.base, product, agent, token })
    }

    pub fn get(&self, path: &[&str], query: &[(&str, &str)]) -> Result<Value, Failure> {
        let mut url = self.url(path);
        url.query_pairs_mut().extend_pairs(query);
        let mut attempt = 1;
        loop {
            let response = self.send(&url)?;
            if response.status() != 429 {
                return self.answer(response);
            }
            let wait = header(&response, "Retry-After").and_then(|value| value.parse().ok()).unwrap_or(1);
            if attempt == ATTEMPTS || wait > LONGEST_WAIT {
                let message = format!("rate limit of server {}; try again in {wait} seconds", self.server);
                return Err(Failure::new(Failure::RATE_LIMIT, message));
            }
            sleep(Duration::from_secs(wait));
            attempt += 1;
        }
    }

    fn send(&self, url: &Url) -> Result<Response<Body>, Failure> {
        let request = self.agent.get(url.as_str()).header("Accept", "application/json");
        let request = request.header("Authorization", format!("Bearer {}", self.token.value));
        request.call().map_err(|e| self.unreachable(&e))
    }

    /// A URL below the base URL of the server.
    pub fn url(&self, path: &[&str]) -> Url {
        below(self.base, path)
    }

    /// Confluence before 9 answers a wrong token as if there were none: a page looks missing and a search finds less.
    /// The header with the user name is then absent, but a proxy can drop it too, so its absence is checked.
    fn logged_in(&self, response: &Response<Body>) -> Result<bool, Failure> {
        if header(response, "X-AUSERNAME").is_some_and(|user| user != "anonymous") {
            return Ok(true);
        }
        let mut me = self.send(&match self.product {
            Product::Jira => self.url(&["rest", "api", "2", "myself"]),
            Product::Confluence => self.url(&["rest", "api", "user", "current"]),
        })?;
        let user: Option<Value> = me.body_mut().read_to_vec().ok().and_then(|body| serde_json::from_slice(&body).ok());
        Ok(me.status() == 200 && user.is_some_and(|user| user.is_object() && user["type"] != "anonymous"))
    }

    fn unreachable(&self, error: &ureq::Error) -> Failure {
        Failure::new(Failure::OTHER, format!("cannot reach server {} at {}: {error}", self.server, self.base))
    }

    fn answer(&self, mut response: Response<Body>) -> Result<Value, Failure> {
        let server = self.server;
        let status = response.status().as_u16();
        if status == 401 || (matches!(status, 200..300 | 400..500) && !self.logged_in(&response)?) {
            let message = format!("server {server} does not accept the token {}", self.token.variable);
            return Err(Failure::new(Failure::LOGIN, message));
        }
        if let Some(target) = header(&response, "Location").filter(|_| (300..400).contains(&status)) {
            let target = target.split('?').next().unwrap_or_default();
            let message = format!("server {server} redirects to {target}; check its URL in the config");
            return Err(Failure::new(Failure::OTHER, message));
        }
        let body = response.body_mut().with_config().limit(LARGEST_ANSWER).read_to_vec();
        let body = serde_json::from_slice::<Value>(&body.map_err(|e| self.unreachable(&e))?);
        if (200..300).contains(&status) {
            let message = format!("the answer of server {server} is not JSON; is {} the right URL?", self.base);
            return body.map_err(|_| Failure::new(Failure::OTHER, message));
        }
        let code = if matches!(status, 403 | 404) { Failure::NOT_FOUND } else { Failure::OTHER };
        let reasons = body.map_or(String::new(), |body| reasons(&body));
        Err(Failure::new(code, format!("server {server} answered {status}{reasons}")))
    }
}

pub fn below(base: &Url, path: &[&str]) -> Url {
    let mut url = base.clone();
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.pop_if_empty().extend(path);
    }
    url
}

fn header(response: &Response<Body>, name: &str) -> Option<String> {
    Some(response.headers().get(name)?.to_str().ok()?.to_owned())
}

/// Jira has `errorMessages` and `errors` by field, Confluence has `message`.
fn reasons(body: &Value) -> String {
    let general = body["errorMessages"].as_array().into_iter().flatten().chain([&body["message"]]);
    let mut all: Vec<String> = general.filter_map(|m| m.as_str().map(str::to_owned)).collect();
    let fields = body["errors"].as_object().into_iter().flatten();
    all.extend(fields.map(|(field, m)| format!("{field}: {}", m.as_str().unwrap_or_default())));
    all.iter().map(|reason| format!(": {reason}")).collect()
}
