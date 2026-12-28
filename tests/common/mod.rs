//! A server of the test's own, and the built binary run against it.

// Each test file compiles this one for itself, and none needs all of it.
#![allow(dead_code)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::{Value, json};

pub const TOKEN: &str = "T0kenOfTheLabServer";

pub struct Reply {
    /// With 0 the server closes the connection without an answer.
    pub status: u16,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

pub fn ok(body: Value) -> Reply {
    Reply { status: 200, headers: vec![("X-AUSERNAME", "kim".into())], body: body.to_string().into_bytes() }
}

pub fn status(status: u16, body: Value) -> Reply {
    Reply { status, ..ok(body) }
}

impl Reply {
    pub fn header(mut self, name: &'static str, value: &str) -> Self {
        self.headers.retain(|(known, _)| *known != name);
        self.headers.push((name, value.to_owned()));
        self
    }
}

pub struct Request {
    /// The method and the path with its query.
    pub line: String,
    pub head: String,
    pub body: Vec<u8>,
}

pub struct Server {
    pub url: String,
    pub requests: Arc<Mutex<Vec<Request>>>,
}

impl Server {
    /// `answer` gets the path with its query, and how many requests came before.
    pub fn start(answer: impl Fn(&str, usize) -> Reply + Send + 'static) -> Self {
        let path = |line: &str| line.split_once(' ').expect("path").1.to_owned();
        Self::by_line(move |line, before| answer(&path(line), before))
    }

    /// As `start`, for a Jira whose issues have no links to web pages.
    pub fn jira(answer: impl Fn(&str) -> Reply + Send + 'static) -> Self {
        Self::start(move |path, _| if path.ends_with("/remotelink") { ok(json!([])) } else { answer(path) })
    }

    /// As `start`, but `answer` gets the method too, as in `GET /path`.
    pub fn by_line(answer: impl Fn(&str, usize) -> Reply + Send + 'static) -> Self {
        Self::accept("http", answer, |stream, handle| handle(&mut { stream }))
    }

    /// `answer` gets the method and the path with its query, and how many requests came before.
    pub fn accept(
        scheme: &str,
        answer: impl Fn(&str, usize) -> Reply + Send + 'static,
        wrap: impl Fn(std::net::TcpStream, &mut dyn FnMut(&mut dyn Stream)) + Send + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("{scheme}://localhost:{}", listener.local_addr().expect("address").port());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        thread::spawn(move || {
            for stream in listener.incoming() {
                wrap(stream.expect("connection"), &mut |stream| serve(stream, &answer, &seen));
            }
        });
        Self { url, requests }
    }

    pub fn lines(&self) -> Vec<String> {
        self.requests.lock().expect("requests").iter().map(|r| r.line.clone()).collect()
    }
}

pub trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

fn serve(stream: &mut dyn Stream, answer: &impl Fn(&str, usize) -> Reply, seen: &Mutex<Vec<Request>>) {
    let mut head = String::new();
    let mut reader = BufReader::new(&mut *stream);
    while !head.ends_with("\r\n\r\n") {
        // A client that refuses the certificate leaves without a request.
        if !matches!(reader.read_line(&mut head), Ok(1..)) {
            return;
        }
    }
    let line = head.lines().next().expect("request line").trim_end_matches(" HTTP/1.1").to_owned();
    let length = head.lines().find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length: ")?.parse().ok());
    let mut body = vec![0; length.unwrap_or(0)];
    reader.read_exact(&mut body).expect("request body");
    let mut seen = seen.lock().expect("requests");
    let reply = answer(&line, seen.len());
    seen.push(Request { line, head, body });
    if reply.status == 0 {
        return;
    }
    let mut out =
        format!("HTTP/1.1 {} X\r\nConnection: close\r\nContent-Length: {}\r\n", reply.status, reply.body.len());
    for (name, value) in reply.headers {
        out += &format!("{name}: {value}\r\n");
    }
    let _ = stream.write_all(&[format!("{out}\r\n").as_bytes(), &reply.body].concat());
    let _ = stream.flush();
}

pub struct Out {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub fn run(name: &str, config: &str, args: &[&str]) -> Out {
    run_with(name, config, args, "")
}

/// The directory that atldc runs in. `name` must be unique per test.
pub fn home(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", env!("CARGO_CRATE_NAME")))
}

pub fn run_with(name: &str, config: &str, args: &[&str], stdin: &str) -> Out {
    configure(name, config);
    call(name, args, stdin)
}

pub fn configure(name: &str, config: &str) {
    let home = home(name);
    fs::create_dir_all(home.join("atldc")).expect("config dir");
    fs::write(home.join("atldc/config.toml"), config).expect("config");
    let env = home.join("atldc/.env");
    let tokens = "ATLDC_LAB_JIRA_TOKEN=T\nATLDC_LAB_CONFLUENCE_TOKEN=T\nATLDC_CORP_JIRA_TOKEN=OtherToken\n";
    fs::write(&env, tokens.replace("=T\n", &format!("={TOKEN}\n"))).expect(".env");
    fs::set_permissions(&env, fs::Permissions::from_mode(0o600)).expect("mode");
}

/// Runs atldc with the config that is there, so that several can run at once.
pub fn call(name: &str, args: &[&str], stdin: &str) -> Out {
    let home = home(name);
    let mut child = Command::new(env!("CARGO_BIN_EXE_atldc"))
        .args(args)
        .env_clear()
        .env("XDG_CONFIG_HOME", &home)
        // In place of the CAs of the system: on a busy disk, reading them can take as long as a connection may.
        .env("SSL_CERT_FILE", home.join("system.pem"))
        .current_dir(&home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run");
    // Fails if atldc has ended without reading it.
    let _ = child.stdin.take().expect("stdin").write_all(stdin.as_bytes());
    let out = child.wait_with_output().expect("exit");
    let out = Out {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).expect("utf-8"),
        stderr: String::from_utf8(out.stderr).expect("utf-8"),
    };
    for text in [&out.stdout, &out.stderr] {
        assert!(!text.contains(TOKEN) && !text.contains("OtherToken"), "a token is in the output: {text}");
    }
    out
}

pub fn lab(server: &Server) -> String {
    format!("[servers.lab]\njira = \"{0}\"\nconfluence = \"{0}\"\n", server.url)
}

/// As `lab`, with a macro for the code blocks in the languages `puml` and `dot`.
pub fn lab_with_macros(server: &Server) -> String {
    format!("{}[servers.lab.confluence_macros]\npuml = \"plantuml\"\ndot = \"a&<\\\"b\"\n", lab(server))
}

/// A file for --body-file. `name` must be unique per test.
pub fn file(name: &str, content: impl AsRef<[u8]>) -> String {
    let path = home(name).with_extension("md");
    fs::write(&path, content).expect("body file");
    path.to_str().expect("path").to_owned()
}

/// What a call with --json printed.
#[track_caller]
pub fn json_of(out: &Out) -> Value {
    done(out);
    serde_json::from_str(&out.stdout).expect("JSON")
}

#[track_caller]
pub fn done(out: &Out) {
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "stdout: {}", out.stdout);
}

#[track_caller]
pub fn failed(out: &Out, code: i32, words: &[&str]) {
    assert_eq!(out.code, Some(code), "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "");
    for word in words {
        assert!(out.stderr.contains(word), "{word:?} not in stderr: {}", out.stderr);
    }
}
