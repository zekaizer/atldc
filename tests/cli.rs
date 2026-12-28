//! Runs the built binary. Every case ends before a request.

use std::fs;
use std::os::unix::fs::PermissionsExt;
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

/// Runs with a `.env` of the given mode. The variables of the test process are not passed on.
fn with_env(name: &str, env: &str, mode: u32, args: &[&str]) -> Out {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name).join("atldc");
    fs::create_dir_all(&dir).expect("config dir");
    // A file left by an earlier run can be read-only.
    let _ = fs::remove_file(dir.join(".env"));
    fs::write(dir.join(".env"), env).expect(".env");
    fs::set_permissions(dir.join(".env"), fs::Permissions::from_mode(mode)).expect("mode");
    // Nothing listens on port 1.
    atldc(name, Some("[servers.lab]\njira = \"http://127.0.0.1:1\"\n"), args)
}

struct Out {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// `name` must be unique per call: it is the directory that holds the config. atldc runs in it and finds a body in
/// `note.md` and in stdin, and fields in `f.json`.
fn atldc(name: &str, config: Option<&str>, args: &[&str]) -> Out {
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let dir = home.join("atldc");
    fs::create_dir_all(&dir).expect("config dir");
    match config {
        Some(text) => fs::write(dir.join("config.toml"), text).expect("config"),
        None => assert!(!dir.join("config.toml").exists()),
    }
    let note = home.join("note.md");
    fs::write(&note, "Done in build 7").expect("body file");
    fs::write(home.join("f.json"), "{}").expect("fields file");
    let out = Command::new(env!("CARGO_BIN_EXE_atldc"))
        .args(args)
        .env("XDG_CONFIG_HOME", &home)
        .current_dir(&home)
        .stdin(fs::File::open(note).expect("body file"))
        .output()
        .expect("run");
    Out {
        code: out.status.code(),
        stdout: String::from_utf8(out.stdout).expect("utf-8"),
        stderr: String::from_utf8(out.stderr).expect("utf-8"),
    }
}

/// The call was accepted and would go to `server`: it stops there for want of a token, or it is a preview.
#[track_caller]
fn reaches(out: &Out, server: &str) {
    let (text, stop) = if out.code == Some(2) { (&out.stderr, "no token") } else { (&out.stdout, "nothing was sent") };
    assert!(text.contains(stop), "code {:?}, stderr: {}", out.code, out.stderr);
    let named = text.split_once("server ").and_then(|(_, rest)| rest.split([' ', ',', ';']).next());
    assert_eq!(named, Some(server), "{text}");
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
    &["read", "page", "show", "123456", "--part", "2"],
    &["read", "issue", "show", "PROJ-123", "--part", "all"],
    &["read", "page", "search", "space = DEV"],
    &["read", "issue", "fields", "--project", "OPS", "--type", "Bug"],
    &["read", "issue", "show", "PROJ-123", "--fields", "Status,Assignee"],
    &["read", "issue", "comment", "PROJ-123", "10100", "--save", "c.md"],
    &["read", "page", "comments", "123456", "--part", "2"],
    &["read", "issue", "attachments", "PROJ-123", "--json"],
    &["read", "issue", "attachment", "PROJ-123", "a b.pdf", "--save", "b.pdf"],
    &["read", "page", "attachments", "123456"],
    &["read", "page", "history", "123456"],
    &["read", "page", "show", "123456", "--version", "3", "--save", "old.md"],
    &["read", "page", "attachment", "123456", "a b.pdf", "--save", "b.pdf"],
    &["read", "issue", "show", "PROJ-123", "--save", "c.md", "--with-comments"],
    &["read", "page", "comment", "123456", "778", "--part", "all"],
];
const WRITES: &[&[&str]] = &[
    &["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails", "--body-file", "note.md"],
    &["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails"],
    &["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails", "--fields-file", "f.json"],
    &["issue", "create", "--project", "OPS", "--type", "Sub-task", "--title", "Write tests", "--parent", "OPS-7"],
    &["issue", "create", "--project", "OPS", "--type", "Bug", "--title", "Login fails", "--set", "Priority=High"],
    &["issue", "comment", "PROJ-123", "--body-file", "-"],
    &["page", "create", "--space", "DEV", "--title", "Notes", "--parent", "123456", "--body-file", "note.md"],
    &["page", "comment", "123456", "--body-file", "note.md"],
    &["page", "comment", "123456", "--body-file", "note.md", "--reply-to", "778"],
    &["issue", "update", "PROJ-123", "--body-file", "note.md", "--body-hash", "x"],
    &["issue", "update-comment", "PROJ-123", "10100", "--body-file", "note.md", "--body-hash", "x", "--allow-loss"],
    &["page", "update", "123456", "--body-file", "note.md", "--body-hash", "x"],
    &["page", "update", "123456", "--body-file", "note.md", "--body-hash", "x", "--note", "Ports"],
    &["page", "update-comment", "123456", "778", "--body-file", "note.md", "--body-hash", "x"],
    &["page", "copy", "123456", "--title", "New", "--space", "DEV", "--parent", "1234", "--allow-loss"],
    &["page", "rename", "123456", "--title", "New"],
    &["page", "move", "123456", "--parent", "1234"],
    &["page", "label", "123456", "--add", "a, b", "--add", "c", "--remove", "d"],
    &["issue", "attach", "PROJ-123", "note.md", "f.json"],
    &["page", "attach", "123456", "note.md", "--new-version"],
    &["issue", "link", "PROJ-123", "is blocked by", "PROJ-7"],
    &["issue", "unlink", "PROJ-123", "blocks", "PROJ-7"],
    &["issue", "link-url", "PROJ-123", "https://wiki.example.com/x/1", "--title", "Notes"],
    &["issue", "unlink-url", "PROJ-123", "https://wiki.example.com/x/1"],
    &["issue", "delete", "PROJ-123", "--body-hash", "x"],
    &["issue", "delete-comment", "PROJ-123", "10100", "--body-hash", "x"],
    &["page", "delete", "123456", "--body-hash", "x"],
    &["page", "delete-comment", "123456", "778", "--body-hash", "x"],
    &["issue", "delete-attachment", "PROJ-123", "a b.pdf"],
    &["page", "delete-attachment", "123456", "a b.pdf"],
    &["issue", "delete-unused-images", "PROJ-123"],
    &["page", "delete-unused-images", "123456"],
];

#[test]
fn accepts_every_command_under_its_grade() {
    for args in READS {
        reaches(&atldc("reads", Some(ONE), args), "lab");
    }
    for args in WRITES {
        for grade in ["preview", "write"] {
            let config = format!("{ONE}allow_delete = true\n");
            reaches(&atldc("writes", Some(&config), &[&[grade], *args].concat()), "lab");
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
        &["write", "page", "update", "123456", "--body-file", "note.md"],
        &["write", "issue", "attach", "PROJ-123"],
        &["write", "issue", "attach", "PROJ-123", "note.md", "--new-version"],
        &["write", "page", "attach", "123456", "--new-version"],
        &["write", "page", "delete-attachment", "123456"],
        &["write", "page", "delete", "123456"],
        &["write", "page", "delete", "123456", "778", "--body-hash", "x"],
        &["write", "issue", "link", "PROJ-123", "PROJ-7"],
        &["r", "issue", "show", "PROJ-123"],
        &["read", "issue", "show", "PROJ-123", "--serv", "lab"],
        &["read", "page", "show", "1", "--part", "2", "--json"],
        &["read", "page", "search", "x", "--part", "2"],
        &["read", "issue", "show", "PROJ-123", "--fields", "Status", "--json"],
        &["read", "page", "comments", "123456", "--save", "c.md"],
        &["read", "page", "attachments", "123456", "--save", "files"],
        &["read", "issue", "attachments", "PROJ-123", "--save", "files"],
        &["read", "issue", "attachment", "PROJ-123", "a.pdf"],
        &["read", "issue", "attachment", "PROJ-123", "a.pdf", "--save", "a.pdf", "--json"],
        &["read", "page", "attachment", "123456", "a.pdf"],
        &["read", "page", "attachment", "123456", "--save", "a.pdf"],
        &["read", "page", "attachment", "123456", "a.pdf", "--save", "a.pdf", "--json"],
        &["read", "issue", "show", "PROJ-123", "--with-comments"],
        &["read", "page", "show", "123456", "--save", "c.md", "--with-comments"],
        &["read", "issue", "comment", "PROJ-123"],
        &["write", "page", "label", "123456"],
        &[
            "write",
            "page",
            "update-comment",
            "123456",
            "7",
            "--body-file",
            "note.md",
            "--body-hash",
            "x",
            "--note",
            "a",
        ],
    ];
    for args in cases {
        refused(&atldc("shapes", Some(ONE), args), &["Usage: atldc"]);
    }
}

#[test]
fn a_comment_is_named_by_its_id() {
    for comment in ["https://wiki.lab.example.com/x", "", "1/../2"] {
        refused(&atldc("comment-id", Some(ONE), &["read", "page", "comment", "123456", comment]), &["id of a comment"]);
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
        // A tool that tidies paths makes one slash of two, and a URL can still be read from it.
        "https:/wiki.other.example.com/pages/viewpage.action?pageId=1",
        "https:wiki.other.example.com/pages/viewpage.action?pageId=1",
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

/// The key alone would be an issue of the same name on the other server.
#[test]
fn all_issues_of_a_call_are_on_one_server() {
    let edit = |issues: &[&str]| {
        atldc("several", Some(TWO), &[&["preview", "issue", "edit"], issues, &["--set", "Priority=High"]].concat())
    };
    let (lab, corp) = ("https://jira.lab.example.com/browse/PROJ-1", "https://jira.corp.example.com/browse/PROJ-2");
    reaches(&edit(&["PROJ-3", lab]), "lab");
    refused(&edit(&[lab, corp]), &[corp, "is on server corp, not on lab"]);
    refused(&edit(&[lab, "https://jira.other.example.com/browse/PROJ-2"]), &["no registered Jira server"]);
    for place in ["--before", "--after"] {
        let rank = atldc("several", Some(TWO), &["preview", "issue", "rank", lab, place, corp]);
        refused(&rank, &[corp, "is on server corp, not on lab"]);
    }
}

#[test]
fn a_parent_url_names_the_server_of_a_new_issue() {
    let parent = "https://jira.lab.example.com/browse/OPS-7";
    let args =
        ["preview", "issue", "create", "--project", "OPS", "--type", "Sub-task", "--title", "T", "--parent", parent];
    reaches(&atldc("issue-parent", Some(TWO), &args), "lab");
    refused(&atldc("issue-parent", Some(TWO), &[&args[..], &["--server", "corp"]].concat()), &["lab", "corp"]);
}

#[test]
fn both_issues_of_a_link_are_on_one_server() {
    let link =
        |issue: &str, other: &str| atldc("link", Some(TWO), &["preview", "issue", "link", issue, "blocks", other]);
    let (lab, corp) = ("https://jira.lab.example.com/browse/PROJ-7", "https://jira.corp.example.com/browse/PROJ-7");
    reaches(&link("PROJ-123", lab), "lab");
    reaches(&link(corp, "PROJ-123"), "corp");
    refused(&link(lab, corp), &["PROJ-7 is on server corp, not on lab"]);
    refused(&link("PROJ-123", "PROJ-7"), &["--server", "corp", "lab"]);
}

#[test]
fn a_parent_url_names_the_server_of_a_new_page() {
    let parent = "https://wiki.lab.example.com/pages/viewpage.action?pageId=123456";
    let args =
        ["write", "page", "create", "--space", "DEV", "--title", "T", "--body-file", "note.md", "--parent", parent];
    reaches(&atldc("parent", Some(TWO), &args), "lab");
    refused(&atldc("parent", Some(TWO), &[&args[..], &["--server", "corp"]].concat()), &["lab", "corp"]);
}

#[test]
fn a_page_and_its_new_parent_are_on_one_server() {
    let url = |server: &str| format!("https://wiki.{server}.example.com/pages/viewpage.action?pageId=5");
    let corp = url("corp").replace("/pages", "/confluence/pages");
    for command in [&["move"][..], &["copy", "--title", "New"]] {
        let below = |page: &str, parent: &str| {
            atldc("move", Some(TWO), &[&["preview", "page"], command, &[page, "--parent", parent]].concat())
        };
        reaches(&below(&url("lab"), "5"), "lab");
        reaches(&below("5", &url("lab")), "lab");
        refused(&below(&url("lab"), &corp), &[&format!("{corp} is on server corp, not on lab")]);
        refused(&below("5", "6"), &["--server"]);
    }
}

#[test]
fn a_read_only_server_takes_reads_and_previews_but_no_write() {
    let comment = |grade| {
        atldc("ro", Some(TWO), &[grade, "issue", "comment", "PROJ-1", "--body-file", "note.md", "--server", "corp"])
    };
    refused(&comment("write"), &["corp", "read_only"]);
    reaches(&comment("preview"), "corp");
    reaches(&atldc("ro", Some(TWO), &["read", "issue", "show", "PROJ-1", "--server", "corp"]), "corp");
    reaches(
        &atldc("ro", Some(TWO), &["write", "issue", "comment", "PROJ-1", "--body-file", "note.md", "--server", "lab"]),
        "lab",
    );
    let url = "https://wiki.corp.example.com/confluence/pages/viewpage.action?pageId=1";
    refused(
        &atldc("ro", Some(TWO), &["write", "page", "comment", url, "--body-file", "note.md"]),
        &["corp", "read_only"],
    );
}

#[test]
fn a_server_deletes_only_if_its_config_allows_it() {
    let corp = TWO.replace("read_only = true", "allow_delete = true");
    for command in [
        &["issue", "delete", "PROJ-1"][..],
        &["issue", "delete-comment", "PROJ-1", "5"],
        &["page", "delete", "1"],
        &["page", "delete-comment", "1", "5"],
        &["issue", "delete-attachment", "PROJ-1", "a.pdf"],
        &["page", "delete-attachment", "1", "a.pdf"],
        &["issue", "delete-unused-images", "PROJ-1"],
        &["page", "delete-unused-images", "1"],
    ] {
        let call = |config: &str, grade: &str, server: &str| {
            let has_body = !["delete-unused-images", "delete-attachment"].contains(&command[1]);
            let hash: &[&str] = if has_body { &["--body-hash", "x"] } else { &[] };
            let args = [&[grade], command, hash, &["--server", server]].concat();
            atldc("allow-delete", Some(config), &args)
        };
        refused(&call(&corp, "write", "lab"), &["server lab", "allow_delete", "allow-delete/atldc/config.toml"]);
        reaches(&call(&corp, "preview", "lab"), "lab");
        reaches(&call(&corp, "write", "corp"), "corp");
        refused(
            &call(&TWO.replace("read_only = true", "read_only = true\nallow_delete = true"), "write", "corp"),
            &["read_only"],
        );
    }
}

#[test]
fn a_bad_config_is_refused_with_its_path() {
    let show = ["read", "issue", "show", "PROJ-1"];
    refused(&atldc("missing", None, &show), &["missing/atldc/config.toml"]);
    refused(&atldc("empty", Some(""), &show), &["Jira", "empty/atldc/config.toml"]);
    refused(&atldc("syntax", Some("[servers.lab"), &show), &["syntax/atldc/config.toml"]);
    refused(&atldc("typo", Some(&ONE.replace("jira", "jria")), &show), &["typo/atldc/config.toml", "jria"]);
    // Above the first table it would protect no server.
    let above = format!("read_only = true\n{ONE}");
    refused(&atldc("above", Some(&above), &show), &["above/atldc/config.toml", "line 1", "read_only"]);
    refused(
        &atldc("scheme", Some("[servers.lab]\njira = \"ftp://jira.lab.example.com\"\n"), &show),
        &["ftp://jira.lab.example.com"],
    );
}

/// A read could not tell which language such a macro is.
#[test]
fn a_macro_is_for_one_language() {
    let show = ["read", "issue", "show", "PROJ-1"];
    let with = |macros: &str| format!("{ONE}[servers.lab.confluence_macros]\n{macros}");
    reaches(&atldc("macros", Some(&with("puml = \"plantuml\"\ndot = \"graphviz\"\n")), &show), "lab");
    let out = atldc("macros", Some(&with("puml = \"s3cret\"\ndot = \"a\"\nplantuml = \"s3cret\"\n")), &show);
    refused(&out, &["macros/atldc/config.toml: server lab: confluence_macros", "plantuml and puml"]);
    assert!(!out.stderr.contains("s3cret"), "stderr: {}", out.stderr);
    let out = atldc("macros", Some(&with("sh = \"code\"\n")), &show);
    refused(&out, &["macros/atldc/config.toml: server lab: confluence_macros", "code for sh"]);
    for language in ["", "puml, plantuml", "puml dot"] {
        let out = atldc("macros", Some(&with(&format!("\"{language}\" = \"s3cret\"\n"))), &show);
        refused(&out, &["macros/atldc/config.toml: server lab: confluence_macros", &format!("{language:?}")]);
        assert!(!out.stderr.contains("s3cret"), "stderr: {}", out.stderr);
    }
    for name in ["", "s3cret\\n", "s3cret\\u0001"] {
        let out = atldc("macros", Some(&with(&format!("puml = \"{name}\"\n"))), &show);
        refused(&out, &["macros/atldc/config.toml: server lab: confluence_macros", "for puml"]);
        assert!(!out.stderr.contains("s3cret"), "stderr: {}", out.stderr);
    }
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

    // The token in the place of another value.
    for (config, reason) in [
        ("[servers.lab]\njira = \"s3cret-value\"\n", "relative URL"),
        ("[servers.lab]\nread_only = \"s3cret \\\"value\\\"\"\n", "expected a boolean"),
        ("[servers]\nlab = \"s3cret-value\"\n", "invalid type"),
        ("[servers.lab]\nconfluence_macros = \"s3cret-value\"\n", "expected a map"),
        ("[servers.lab.confluence_macros]\npuml = [\"s3cret-value\"]\n", "expected a string"),
        ("[servers.lab.confluence_macros]\npuml = { name = \"s3cret-value\" }\n", "expected a string"),
    ] {
        let out = atldc("leak", Some(config), &["read", "issue", "show", "PROJ-1"]);
        refused(&out, &["line 2", reason]);
        assert!(!out.stderr.contains("s3cret") && !out.stderr.contains("value"), "stderr: {}", out.stderr);
    }
}

/// atldc shows the base URL in links and errors, and signs in with nothing but the token.
#[test]
fn a_base_url_with_a_password_is_refused() {
    for url in ["https://kim:s3cret@jira.example.com", "https://s3cret@jira.example.com", "ftp://kim:s3cret@j"] {
        let config = format!("[servers.lab]\njira = \"{url}\"\n");
        let out = atldc("userinfo", Some(&config), &["read", "issue", "show", "PROJ-1"]);
        refused(&out, &["userinfo/atldc/config.toml", "server lab", "user name or password"]);
        assert!(!out.stderr.contains("s3cret"), "stderr: {}", out.stderr);
    }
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
        "Made by Luke Lee",
    ] {
        assert!(out.stdout.contains(line), "{line:?} not in: {}", out.stdout);
    }
}

const LAB_ISSUE: [&str; 6] = ["read", "issue", "show", "PROJ-1", "--server", "lab"];

/// The token was found: the call gets as far as the server, which is not there.
#[track_caller]
fn has_token(out: &Out) {
    assert_eq!(out.code, Some(1), "stderr: {}", out.stderr);
    assert!(out.stderr.contains("cannot reach server lab"), "stderr: {}", out.stderr);
}

#[test]
fn a_token_comes_from_the_env_file() {
    for env in [
        "ATLDC_LAB_JIRA_TOKEN=abc",
        "# lab\n\nATLDC_LAB_JIRA_TOKEN = abc \nOTHER=1\n",
        "export ATLDC_LAB_JIRA_TOKEN=\"abc\"\r\n",
        "ATLDC_LAB_JIRA_TOKEN='abc'\n",
        // Some editors on Windows start a file with a byte order mark.
        "\u{feff}ATLDC_LAB_JIRA_TOKEN=abc\r\n",
    ] {
        has_token(&with_env("token", env, 0o600, &LAB_ISSUE));
    }
}

#[test]
fn a_token_is_only_for_its_server_and_product() {
    let env = "ATLDC_CORP_JIRA_TOKEN=abc\nATLDC_LAB_CONFLUENCE_TOKEN=abc\nATLDC_LAB_JIRA_TOKEN=\n";
    let words = ["no token for Jira on server lab", "ATLDC_LAB_JIRA_TOKEN", "other/atldc/.env"];
    refused(&with_env("other", env, 0o600, &LAB_ISSUE), &words);
}

#[test]
fn a_missing_env_file_is_named() {
    refused(&atldc("noenv", Some(TWO), &LAB_ISSUE), &["no token for Jira on server lab", "noenv/atldc/.env"]);
}

#[test]
fn a_preview_needs_no_token() {
    for target in [["page", "comment", "123456"], ["issue", "comment", "PROJ-1"]] {
        let args = [&["preview"], &target[..], &["--body-file", "note.md", "--server", "lab"]].concat();
        let out = atldc("preview", Some(TWO), &args);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    }
}

#[test]
fn an_env_file_open_to_others_is_refused() {
    for mode in [0o644, 0o640, 0o604, 0o620] {
        refused(&with_env("mode", "ATLDC_LAB_JIRA_TOKEN=abc", mode, &LAB_ISSUE), &["mode/atldc/.env", "chmod 600"]);
    }
    has_token(&with_env("mode", "ATLDC_LAB_JIRA_TOKEN=abc", 0o400, &LAB_ISSUE));
}

#[test]
fn a_bad_env_file_is_refused_by_line_without_its_text() {
    for (env, line) in [
        ("A=1\ns3cret-value\n", "line 2"),
        ("ATLDC_LAB_JIRA_TOKEN=s3cret-1\nATLDC_LAB_JIRA_TOKEN=s3cret-2\n", "line 2"),
        ("ATLDC_LAB_JIRA_TOKEN=s3cret value\n", "line 1"),
        ("ATLDC_LAB_JIRA_TOKEN=\"s3cret-value\n", "line 1"),
    ] {
        let out = with_env("badenv", env, 0o600, &LAB_ISSUE);
        refused(&out, &["badenv/atldc/.env", line]);
        assert!(!out.stderr.contains("s3cret"), "stderr: {}", out.stderr);
    }
}

/// Names that differ only in case or in `-` and `_` would share a variable, and so a token.
#[test]
fn a_server_name_maps_to_one_variable() {
    for name in ["Lab", "a_b", "a.b", "-a", ""] {
        let config = format!("[servers.\"{name}\"]\njira = \"https://j.example.com\"\n");
        refused(
            &atldc("names", Some(&config), &["read", "issue", "show", "PROJ-1"]),
            &["names/atldc/config.toml", "server name"],
        );
    }
    let config = "[servers.team-2]\njira = \"https://j.example.com\"\n";
    refused(&atldc("names", Some(config), &["read", "issue", "show", "PROJ-1"]), &["ATLDC_TEAM_2_JIRA_TOKEN"]);
}
