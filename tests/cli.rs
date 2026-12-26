//! Runs the built binary. Every case ends before a request: the commands themselves are not implemented yet.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const TWO: &str = r#"
[servers.corp]
jira = "https://jira.corp.example.com"
confluence = "https://wiki.corp.example.com/confluence"
read_only = true

[servers.lab]
jira = "https://jira.lab.example.com"
confluence = "https://wiki.lab.example.com"
"#;

const ONE: &str = r#"
[servers.lab]
jira = "https://jira.lab.example.com"
confluence = "https://wiki.lab.example.com"
"#;

struct Out {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// `name` must be unique per call: it is the directory that holds the config.
fn atldc(name: &str, config: Option<&str>, args: &[&str]) -> Out {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let dir = home.join("atldc");
    fs::create_dir_all(&dir).expect("config dir");
    match config {
        Some(text) => fs::write(dir.join("config.toml"), text).expect("config"),
        None => assert!(!dir.join("config.toml").exists()),
    }
    let out = Command::new(env!("CARGO_BIN_EXE_atldc")).args(args).env("XDG_CONFIG_HOME", &home).output().expect("run");
    Out {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).expect("utf-8"),
        stderr: String::from_utf8(out.stderr).expect("utf-8"),
    }
}

/// The call was accepted and would go to `server`.
#[track_caller]
fn reaches(out: &Out, server: &str) {
    assert_eq!(out.code, Some(1), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("not implemented yet"), "stderr: {}", out.stderr);
    assert!(out.stderr.contains(&format!("server {server},")), "stderr: {}", out.stderr);
}

/// The call was refused and `words` say why.
#[track_caller]
fn refused(out: &Out, words: &[&str]) {
    assert_eq!(out.code, Some(2), "stderr: {}", out.stderr);
    assert_eq!(out.stdout, "");
    for word in words {
        assert!(out.stderr.contains(word), "{word:?} not in stderr: {}", out.stderr);
    }
}

const READS: &[&[&str]] = &[
    &["read", "issue", "show", "PROJ-123"],
    &["read", "issue", "search", "assignee = currentUser()", "--limit", "5"],
    &["read", "page", "show", "123456", "--json"],
    &["read", "page", "search", "space = DEV"],
];
const WRITES: &[&[&str]] = &[
    &["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails", "--body-file", "desc.md"],
    &["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails"],
    &["issue", "comment", "PROJ-123", "--body-file", "-"],
    &["page", "create", "--space", "DEV", "--title", "Notes", "--parent", "123456", "--body-file", "notes.md"],
    &["page", "comment", "123456", "--body-file", "note.md"],
];

#[test]
fn accepts_every_command_under_its_grade() {
    for args in READS {
        reaches(&atldc("reads", Some(ONE), args), "lab");
    }
    for args in WRITES {
        for grade in ["preview", "write"] {
            reaches(&atldc("writes", Some(ONE), &[&[grade], *args].concat()), "lab");
        }
    }
}

#[test]
fn refuses_other_shapes() {
    let cases: &[&[&str]] = &[
        &[],
        &["issue", "show", "PROJ-123"],
        &["jira", "issue", "show", "PROJ-123"],
        &["read", "issue", "comment", "PROJ-123", "--body-file", "note.md"],
        &["write", "issue", "show", "PROJ-123"],
        &["preview", "write", "page", "comment", "123456", "--body-file", "note.md"],
        &["write", "page", "comment", "123456", "--body-file", "note.md", "--dry-run"],
        &["write", "page", "comment", "123456"],
        &["r", "issue", "show", "PROJ-123"],
        &["read", "issue", "show", "PROJ-123", "--serv", "lab"],
    ];
    for args in cases {
        refused(&atldc("shapes", Some(ONE), args), &["Usage: atldc"]);
    }
}

/// A permission rule matches the start of the command line, so nothing may come before the grade.
#[test]
fn takes_no_option_before_the_grade() {
    refused(&atldc("before", Some(ONE), &["--server", "lab", "read", "issue", "show", "PROJ-123"]), &["--server"]);
    refused(&atldc("before", Some(ONE), &["--json", "read", "issue", "show", "PROJ-123"]), &["--json"]);
}

#[test]
fn an_id_needs_a_server_when_several_have_the_product() {
    refused(&atldc("id", Some(TWO), &["read", "page", "show", "123456"]), &["--server", "corp", "lab"]);
    refused(&atldc("id", Some(TWO), &["read", "issue", "search", "project = X"]), &["--server", "corp", "lab"]);
    reaches(&atldc("id", Some(TWO), &["read", "page", "show", "123456", "--server", "lab"]), "lab");
    reaches(&atldc("id", Some(TWO), &["read", "issue", "show", "PROJ-1", "--server", "corp"]), "corp");
}

#[test]
fn only_servers_with_the_product_count() {
    let config = format!("{ONE}\n[servers.docs]\nconfluence = \"https://docs.example.com\"\n");
    reaches(&atldc("product", Some(&config), &["read", "issue", "show", "PROJ-1"]), "lab");
    refused(&atldc("product", Some(&config), &["read", "page", "show", "123456"]), &["docs", "lab"]);
    refused(
        &atldc("product", Some(&config), &["read", "issue", "show", "PROJ-1", "--server", "docs"]),
        &["docs", "Jira"],
    );
}

#[test]
fn an_unknown_server_is_refused_with_the_list() {
    refused(
        &atldc("unknown", Some(TWO), &["read", "issue", "show", "PROJ-1", "--server", "prod"]),
        &["prod", "corp", "lab"],
    );
}

#[test]
fn a_url_names_its_server() {
    let show = |url: &str| atldc("url", Some(TWO), &["read", "page", "show", url]);
    reaches(&show("https://wiki.lab.example.com/pages/viewpage.action?pageId=123456"), "lab");
    reaches(&show("https://wiki.corp.example.com/confluence/display/DEV/Notes"), "corp");
    reaches(&show("HTTPS://WIKI.LAB.EXAMPLE.COM:443/x/AwAG"), "lab");
    reaches(&atldc("url", Some(TWO), &["read", "issue", "show", "https://jira.lab.example.com/browse/PROJ-77"]), "lab");
}

#[test]
fn a_url_of_no_registered_server_is_refused() {
    for url in [
        "https://wiki.other.example.com/pages/viewpage.action?pageId=1",
        "https://wiki.lab.example.com.evil.test/pages/1",
        "https://wiki.lab.example.com@evil.test/pages/1",
        "http://wiki.lab.example.com/pages/1",
        "https://wiki.lab.example.com:8443/pages/1",
        "https://wiki.corp.example.com/pages/1",
        "https://wiki.corp.example.com/confluence2/pages/1",
        "https://jira.lab.example.com/browse/PROJ-77",
    ] {
        refused(
            &atldc("foreign", Some(TWO), &["read", "page", "show", url]),
            &["no registered Confluence server", "corp", "lab"],
        );
    }
}

#[test]
fn the_longest_base_url_wins() {
    let config = "[servers.root]\nconfluence = \"https://h.example.com\"\n[servers.sub]\nconfluence = \"https://h.example.com/wiki/\"\n";
    let show = |url: &str| atldc("longest", Some(config), &["read", "page", "show", url]);
    reaches(&show("https://h.example.com/wiki/pages/1"), "sub");
    reaches(&show("https://h.example.com/wiki"), "sub");
    reaches(&show("https://h.example.com/pages/1"), "root");
}

#[test]
fn a_url_and_another_server_are_refused() {
    let url = "https://wiki.lab.example.com/pages/viewpage.action?pageId=123456";
    refused(&atldc("clash", Some(TWO), &["read", "page", "show", url, "--server", "corp"]), &["lab", "corp"]);
    reaches(&atldc("clash", Some(TWO), &["read", "page", "show", url, "--server", "lab"]), "lab");
}

#[test]
fn a_parent_url_names_the_server_of_a_new_page() {
    let parent = "https://wiki.lab.example.com/pages/viewpage.action?pageId=123456";
    let args = ["write", "page", "create", "--space", "DEV", "--title", "T", "--body-file", "b.md", "--parent", parent];
    reaches(&atldc("parent", Some(TWO), &args), "lab");
    refused(&atldc("parent", Some(TWO), &[&args[..], &["--server", "corp"]].concat()), &["lab", "corp"]);
}

#[test]
fn a_read_only_server_takes_reads_and_previews_but_no_write() {
    let comment = |grade| {
        atldc("ro", Some(TWO), &[grade, "issue", "comment", "PROJ-1", "--body-file", "n.md", "--server", "corp"])
    };
    refused(&comment("write"), &["corp", "read_only"]);
    reaches(&comment("preview"), "corp");
    reaches(&atldc("ro", Some(TWO), &["read", "issue", "show", "PROJ-1", "--server", "corp"]), "corp");
    reaches(
        &atldc("ro", Some(TWO), &["write", "issue", "comment", "PROJ-1", "--body-file", "n.md", "--server", "lab"]),
        "lab",
    );
    let url = "https://wiki.corp.example.com/confluence/pages/viewpage.action?pageId=1";
    refused(&atldc("ro", Some(TWO), &["write", "page", "comment", url, "--body-file", "n.md"]), &["corp", "read_only"]);
}

#[test]
fn a_bad_config_is_refused_with_its_path() {
    let show = ["read", "issue", "show", "PROJ-1"];
    refused(&atldc("missing", None, &show), &["missing/atldc/config.toml"]);
    refused(&atldc("empty", Some(""), &show), &["Jira", "empty/atldc/config.toml"]);
    refused(&atldc("syntax", Some("[servers.lab"), &show), &["syntax/atldc/config.toml"]);
    refused(&atldc("typo", Some(&ONE.replace("jira", "jria")), &show), &["typo/atldc/config.toml", "jria"]);
    refused(
        &atldc("scheme", Some("[servers.lab]\njira = \"ftp://jira.lab.example.com\"\n"), &show),
        &["ftp://jira.lab.example.com"],
    );
}

#[test]
fn two_names_for_one_url_need_a_server() {
    let config = "[servers.main]\njira = \"https://j.example.com\"\n[servers.safe]\njira = \"https://j.example.com/\"\nread_only = true\n";
    let show = ["read", "issue", "show", "https://j.example.com/browse/PROJ-1"];
    refused(&atldc("twins", Some(config), &show), &["--server", "main", "safe"]);
    reaches(&atldc("twins", Some(config), &[&show[..], &["--server", "safe"]].concat()), "safe");
}

/// The parser's own message quotes the source line, which can hold a token someone put there.
#[test]
fn a_config_error_does_not_print_values() {
    let config = format!("{ONE}token = \"s3cret-value\"\n");
    let out = atldc("leak", Some(&config), &["read", "issue", "show", "PROJ-1"]);
    refused(&out, &["token", "line 5"]);
    assert!(!out.stderr.contains("s3cret"), "stderr: {}", out.stderr);
}

#[test]
fn help_goes_to_stdout() {
    let out = atldc("help", None, &["--help"]);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    for line in [
        "Usage: atldc <read|preview|write> <issue|page> <COMMAND> [OPTIONS]",
        "atldc read page search <CQL>",
        "atldc <preview|write> page comment <PAGE> --body-file <FILE>",
        "--server <NAME>",
    ] {
        assert!(out.stdout.contains(line), "{line:?} not in: {}", out.stdout);
    }
}
