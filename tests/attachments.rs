//! Runs the commands for the files that are attached to issues and pages, against servers of the test's own. The answers
//! have the shape that Jira 9.12 and Confluence 9.2 give.

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Value, json};

use common::{Out, Reply, Server, done, failed, home, json_of, lab, ok, run, status};

/// The folder in which a test runs, without what an earlier run left there.
fn clean(name: &str) -> PathBuf {
    let home = home(name);
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).expect("folder");
    home
}

/// An attachment of an issue.
fn file(id: &str, name: &str, kind: Value, size: usize) -> Value {
    json!({
        "id": id, "filename": name, "mimeType": kind, "size": size, "created": "2026-12-28T11:00:53.057+0000",
        "author": {"name": "kim", "displayName": "Kim"}, "content": "http://elsewhere.example.com/x"
    })
}

/// In no order, as Jira gives them.
fn files() -> Value {
    json!([
        file("100", "보고 a\\b;1%.pdf", json!("application/pdf"), 12),
        file("11", "a.log", json!("text/plain"), 5),
        file("9", "a.log", json!("text/plain"), 70_000_000),
        file("12", "x\nId: 1.txt", Value::Null, 0),
    ])
}

const CONTENT: &[u8] = b"%PDF\0\xff\r\n\x1b[2J";

/// An issue with `files`, of which each request for content gets `content`.
fn issue_with(files: Value, content: impl Fn() -> Reply + Send + 'static) -> Server {
    Server::by_line(move |line, _| match line {
        "GET /rest/api/2/issue/PROJ-1?fields=summary%2Cattachment" => {
            ok(json!({"key": "PROJ-1", "fields": {"summary": "Login fails", "attachment": files}}))
        }
        line if line.starts_with("GET /secure/attachment/") => content(),
        _ => status(404, json!({"errorMessages": ["Issue Does Not Exist"], "errors": {}})),
    })
}

fn content(bytes: &'static [u8]) -> impl Fn() -> Reply + Send + 'static {
    move || Reply { body: bytes.into(), ..ok(Value::Null) }
}

fn save(name: &str, server: &Server, attachment: &str, file: &str) -> Out {
    run(name, &lab(server), &["read", "issue", "attachment", "PROJ-1", attachment, "--save", file])
}

#[test]
fn the_attachments_of_an_issue_are_listed_from_the_oldest() {
    let server = issue_with(files(), content(b""));
    let args = ["read", "issue", "attachments", "PROJ-1"];
    let out = run("list", &lab(&server), &args);
    done(&out);
    let by = "2026-12-28T11:00:53.057+0000, Kim (kim)";
    let expected = format!(
        "PROJ-1 Login fails
{}/browse/PROJ-1 (server lab)

Attachments: 4
TYPE | BYTES | ID | ADDED | NAME
text/plain | 70000000 | 9 | {by} | a.log
text/plain | 5 | 11 | {by} | a.log
- | 0 | 12 | {by} | x Id: 1.txt
application/pdf | 12 | 100 | {by} | 보고 a\\b;1%.pdf
",
        server.url
    );
    assert_eq!(out.stdout, expected);
    let answer = json_of(&run("list", &lab(&server), &[&args[..], &["--json"]].concat()));
    let ids: Vec<_> = answer["response"].as_array().expect("list").iter().map(|one| one["id"].clone()).collect();
    assert_eq!(ids, ["9", "11", "12", "100"]);
}

#[test]
fn an_issue_without_attachments_has_an_empty_list() {
    for none in [json!([]), Value::Null] {
        let server = issue_with(none, content(b""));
        let out = run("empty-list", &lab(&server), &["read", "issue", "attachments", "PROJ-1"]);
        done(&out);
        assert!(out.stdout.ends_with("\n\nAttachments: 0\n"), "{}", out.stdout);
        failed(&save("empty-list", &server, "a.log", "a.log"), 4, &["issue PROJ-1 has no attachment \"a.log\""]);
    }
}

#[test]
fn an_attachment_of_an_issue_is_saved_as_it_is() {
    let home = clean("saved");
    let server = issue_with(files(), content(CONTENT));
    let out = save("saved", &server, "보고 a\\b;1%.pdf", "new/report.PDF");
    done(&out);
    let expected = "Attachment 보고 a\\b;1%.pdf on issue PROJ-1 (server lab)

Id: 100
Type: application/pdf
Added: 2026-12-28T11:00:53.057+0000, Kim (kim)

File (12 bytes): saved to new/report.PDF
";
    assert_eq!(out.stdout, expected);
    assert_eq!(fs::read(home.join("new/report.PDF")).expect("file"), CONTENT);
    // Jira goes by the id, and refuses a URL with a `\` in it.
    let issue = "GET /rest/api/2/issue/PROJ-1?fields=summary%2Cattachment";
    assert_eq!(server.lines(), [issue, "GET /secure/attachment/100/file"]);

    let server = issue_with(files(), content(b""));
    done(&save("saved", &server, "12", "empty.txt"));
    assert_eq!(fs::read(home.join("empty.txt")).expect("file"), b"");
}

#[test]
fn of_several_with_one_name_the_newest_is_saved() {
    clean("newest");
    let server = issue_with(files(), content(b"hello"));
    let out = save("newest", &server, "a.log", "a.log");
    done(&out);
    let note = "\nId: 11\nType: text/plain\nAdded: 2026-12-28T11:00:53.057+0000, Kim (kim)\n\
                Others with this name, by id: 9\n\nFile (5 bytes): saved to a.log\n";
    assert!(out.stdout.ends_with(note), "{}", out.stdout);
    assert_eq!(server.lines()[1], "GET /secure/attachment/11/file");

    // The older one has another size, so what comes is not it.
    failed(&save("newest", &server, "9", "old.log"), 1, &["5 bytes instead of the 70000000", "a.log was not saved"]);
    assert_eq!(server.lines()[3], "GET /secure/attachment/9/file");
}

#[test]
fn an_attachment_that_an_issue_does_not_have_is_refused_with_those_that_it_has() {
    let home = clean("unknown");
    let server = issue_with(files(), content(CONTENT));
    let known = ["issue PROJ-1 has no attachment \"A.log\"", "a.log (9), a.log (11), x Id: 1.txt (12), 보고"];
    failed(&save("unknown", &server, "A.log", "a.log"), 4, &known);
    for file in ["a.sh", "a.txt/", "docs", ".txt"] {
        failed(&save("unknown", &server, "a.log", file), 2, &["cannot save to", "add .bin"]);
    }
    assert_eq!(server.lines().len(), 1);
    assert!(!home.join("a.log").exists());
}

/// Takes files for the issue PROJ-1 and the page 123, and up to 21 MB for a file of the issue. `special` can answer in its
/// place: it gets the method and the path, and how many files came before.
fn taking(special: impl Fn(&str, usize) -> Option<Reply> + Send + 'static) -> Server {
    let taken = AtomicUsize::new(0);
    let page_file = |name: &str| {
        let version = json!({"number": 3, "when": "2026-12-25", "by": {"username": "kim", "displayName": "Kim"}});
        json!({"id": "att9", "title": name, "extensions": {"mediaType": "text/plain", "fileSize": 70}, "version": version})
    };
    let usual = move |line: &str| match line {
        "GET /rest/api/2/myself" => ok(json!({"name": "kim"})),
        "GET /rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
        "GET /rest/api/2/attachment/meta" => ok(json!({"enabled": true, "uploadLimit": 21_000_000})),
        "GET /rest/api/2/issue/PROJ-1?fields=summary%2Cattachment" => {
            ok(json!({"key": "PROJ-1", "fields": {"summary": "Login fails", "attachment": files()}}))
        }
        "POST /rest/api/2/issue/PROJ-1/attachments" => ok(json!([{"id": "200"}])),
        "GET /rest/api/content/123?expand=space" => ok(json!({"id": "123", "type": "page", "title": "Notes"})),
        // In any case, as Confluence finds it.
        "GET /rest/api/content/123/child/attachment?filename=old.txt&expand=version"
        | "GET /rest/api/content/123/child/attachment?filename=OLD.txt&expand=version" => {
            ok(json!({"results": [page_file("old.txt")]}))
        }
        line if line.starts_with("GET /rest/api/content/123/child/attachment?") => ok(json!({"results": []})),
        "POST /rest/api/content/123/child/attachment" => ok(json!({"results": [page_file("new.txt")]})),
        // The second one was deleted.
        "GET /rest/experimental/content/att9/version?limit=100&start=0" => {
            ok(json!({"results": [{"number": 3}, {"number": 1}], "limit": 100, "_links": {}}))
        }
        "POST /rest/api/content/123/child/attachment/att9/data" => ok(page_file("old.txt")),
        line if line.starts_with("DELETE ") => Reply { body: vec![], ..status(204, Value::Null) },
        _ => status(404, json!({"message": "Not in this test"})),
    };
    Server::by_line(move |line, _| {
        let before = if line.starts_with("POST ") { taken.fetch_add(1, Ordering::Relaxed) } else { 0 };
        special(line, before).unwrap_or_else(|| usual(line))
    })
}

/// The path and the name of each file that was sent, and what it has. A file goes in a request of its own.
#[track_caller]
fn sent(server: &Server) -> Vec<(String, String, Vec<u8>)> {
    let requests = server.requests.lock().expect("requests");
    let posts = requests.iter().filter(|request| !request.line.starts_with("GET "));
    let one = |request: &common::Request| {
        let head = request.head.to_ascii_lowercase();
        assert!(head.contains("\r\nx-atlassian-token: no-check\r\n"), "{head}");
        let boundary = head.split_once("multipart/form-data; boundary=").expect("boundary").1.lines().next();
        let boundary = boundary.expect("boundary");
        let start = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"");
        let rest = request.body.strip_prefix(start.as_bytes()).expect("start of the part");
        let content = rest.strip_suffix(format!("\r\n--{boundary}--\r\n").as_bytes()).expect("end of the part");
        // The server chooses the kind by the name then.
        let kind = b"\"\r\nContent-Type: application/octet-stream\r\n\r\n";
        let end = content.windows(kind.len()).position(|part| part == kind).expect("kind of the part");
        let name = String::from_utf8(content[..end].to_vec()).expect("name");
        let path = request.line.strip_prefix("POST ").expect("POST").to_owned();
        (path, name, content[end + kind.len()..].to_vec())
    };
    posts.map(one).collect()
}

const TO_ISSUE: &str = "/rest/api/2/issue/PROJ-1/attachments";
const TO_PAGE: &str = "/rest/api/content/123/child/attachment";

fn attach(name: &str, server: &Server, grade: &str, what: &str, options: &[&str]) -> Out {
    let target = if what == "issue" { "PROJ-1" } else { "123" };
    run(name, &lab(server), &[&[grade, what, "attach", target], options].concat())
}

#[test]
fn files_are_attached_to_an_issue_as_they_are() {
    let home = clean("to-issue");
    fs::create_dir(home.join("새 폴더")).expect("folder");
    fs::write(home.join("새 폴더/보고 1%22.pdf"), CONTENT).expect("file");
    fs::write(home.join("a.log"), b"").expect("file");
    let given = ["새 폴더/보고 1%22.pdf", "a.log"];
    let changes = "Attachment 보고 1%22.pdf: - -> 12 bytes\n\
                   Attachment a.log: - -> 0 bytes, beside 2 others with this name\n";
    let server = taking(|_, _| None);
    let out = attach("to-issue", &server, "preview", "issue", &given);
    done(&out);
    assert!(out.stdout.starts_with("Preview: nothing was changed. "), "{}", out.stdout);
    assert!(out.stdout.ends_with(&format!("\n\nChange of issue PROJ-1 Login fails\n{changes}")), "{}", out.stdout);
    assert_eq!(sent(&server), []);

    let out = attach("to-issue", &server, "write", "issue", &given);
    done(&out);
    let head = format!("Changed issue PROJ-1 Login fails\n{}/browse/PROJ-1 (server lab)\n", server.url);
    assert_eq!(out.stdout, format!("{head}{changes}"));
    let expected = [("보고 1%22.pdf", CONTENT), ("a.log", b"")];
    assert_eq!(sent(&server), expected.map(|(name, bytes)| (TO_ISSUE.to_owned(), name.to_owned(), bytes.to_vec())));
}

#[test]
fn json_names_the_files_with_their_size() {
    let home = clean("attach-json");
    fs::write(home.join("a.pdf"), CONTENT).expect("file");
    let server = taking(|_, _| None);
    let url = format!("{}{TO_ISSUE}", server.url);
    let request = json!({"method": "POST", "url": url, "file": {"name": "a.pdf", "bytes": 12}});
    let (name, browse) = ("issue PROJ-1 Login fails", format!("{}/browse/PROJ-1", server.url));
    let changed = ["Attachment a.pdf: - -> 12 bytes"];
    let preview = json_of(&attach("attach-json", &server, "preview", "issue", &["a.pdf", "--json"]));
    let expected = json!({"server": "lab", "name": name, "url": browse, "changes": changed, "requests": [request]});
    assert_eq!(preview, expected);
    let written = json_of(&attach("attach-json", &server, "write", "issue", &["a.pdf", "--json"]));
    let responses = json!([[{"id": "200"}]]);
    let expected = json!({"server": "lab", "name": name, "url": browse, "changed": changed, "responses": responses});
    assert_eq!(written, expected);
}

#[test]
fn a_file_of_a_page_gets_a_new_version_only_on_demand() {
    let home = clean("to-page");
    for name in ["old.txt", "new.txt", "OLD.txt"] {
        fs::write(home.join(name), name).expect("file");
    }
    let to_page = |grade: &str, options: &[&str]| {
        let server = taking(|_, _| None);
        (attach("to-page", &server, grade, "page", options), server)
    };
    for (options, words) in [
        (
            &["new.txt", "old.txt"][..],
            &["page 123 Notes has old.txt already", "--new-version", "nothing was changed"][..],
        ),
        (&["OLD.txt"], &["has old.txt already"]),
        // Confluence takes these for one name.
        (&["OLD.txt", "--new-version"], &["OLD.txt", "the name is old.txt there", "nothing was changed"]),
        (&["old.txt", "OLD.txt", "--new-version"], &["two of the files", "OLD.txt"]),
        (&["new.txt", "./new.txt"], &["two of the files", "new.txt"]),
    ] {
        for grade in ["preview", "write"] {
            let (out, server) = to_page(grade, options);
            failed(&out, 2, words);
            assert_eq!(sent(&server), [], "{options:?}");
        }
    }
    let changes = "Attachment new.txt: - -> 7 bytes\nAttachment old.txt: 70 bytes, version 3 -> 7 bytes, version 4\n";
    let options = ["new.txt", "old.txt", "--new-version"];
    let (out, server) = to_page("preview", &options);
    done(&out);
    assert!(out.stdout.ends_with(&format!("\n\nChange of page 123 Notes\n{changes}")), "{}", out.stdout);
    assert_eq!(sent(&server), []);

    let (out, server) = to_page("write", &options);
    done(&out);
    let head = format!("Changed page 123 Notes\n{}/pages/viewpage.action?pageId=123 (server lab)\n", server.url);
    assert_eq!(out.stdout, format!("{head}{changes}"));
    let version = format!("{TO_PAGE}/att9/data");
    let expected = [(TO_PAGE, "new.txt"), (&version, "old.txt")];
    assert_eq!(sent(&server), expected.map(|(path, name)| (path.to_owned(), name.to_owned(), name.into())));
}

#[test]
fn files_are_attached_to_pages_only() {
    let home = clean("no-page");
    fs::write(home.join("a.txt"), "a").expect("file");
    let server = taking(|line, _| {
        let comment = json!({"id": "123", "type": "comment", "title": "Re: Notes"});
        (line == "GET /rest/api/content/123?expand=space").then(|| ok(comment.clone()))
    });
    failed(&attach("no-page", &server, "write", "page", &["a.txt"]), 4, &["123 is no page; its type is comment"]);
    assert_eq!(sent(&server), []);
}

#[test]
fn a_failure_names_what_is_attached_and_what_is_not() {
    let home = clean("middle");
    for name in ["a.txt", "b.txt", "c.txt"] {
        fs::write(home.join(name), "x").expect("file");
    }
    let changed = "changed: Attachment a.txt: - -> 1 bytes; not changed: ";
    let left = "Attachment b.txt: - -> 1 bytes, Attachment c.txt: - -> 1 bytes";
    let maybe = "may have been changed all the same: Attachment b.txt: - -> 1 bytes; ";
    for what in ["issue", "page"] {
        for (code, reply, expected) in [
            (4, status(403, json!({"message": "No"})), format!("; {changed}{left}")),
            (1, status(400, json!({"message": "Same file name"})), format!("Same file name; {changed}{left}")),
            (1, status(500, json!({"message": "Disk"})), format!("{maybe}{changed}Attachment c.txt: - -> 1 bytes")),
            (1, status(0, Value::Null), format!("{maybe}{changed}Attachment c.txt: - -> 1 bytes")),
            (1, ok(json!({"message": "Log in"})), format!("{maybe}{changed}Attachment c.txt: - -> 1 bytes")),
        ] {
            let reply = Mutex::new(Some(reply));
            let server = taking(move |_, before| if before == 1 { reply.lock().expect("reply").take() } else { None });
            let out = attach("middle", &server, "write", what, &["a.txt", "b.txt", "c.txt"]);
            failed(&out, code, &[&expected]);
            assert_eq!(server.lines().iter().filter(|line| line.starts_with("POST ")).count(), 2, "{expected}");
        }
    }
}

#[test]
fn what_is_no_file_with_a_name_is_refused_before_a_request() {
    let home = clean("no-file");
    fs::create_dir_all(home.join("folder")).expect("folder");
    let odd = [
        "a\"; x=\"b.txt",
        "a\nb.txt",
        " a.txt",
        "a.txt ",
        // As a mail program can leave a name. The server decodes it, or answers 400 if it cannot.
        "=?UTF-8?B?67O06rOg?=.txt",
        "a =?utf-8?q?b=5Fc?= d.txt",
        "=?x?y??=",
    ];
    for name in odd.iter().chain(&["good.txt"]) {
        fs::write(home.join(name), "x").expect("file");
    }
    let server = taking(|_, _| None);
    let missing = ["gone.txt", "good.txt/"].map(|name| (name, "cannot read"));
    let none = ["folder", "folder/", ".", "..", "/dev/null"].map(|name| (name, "is no file"));
    let odd = odd.map(|name| (name, "rename it"));
    for (name, problem) in missing.into_iter().chain(none).chain(odd) {
        for (grade, what) in [("preview", "issue"), ("write", "issue"), ("write", "page")] {
            let out = attach("no-file", &server, grade, what, &["good.txt", name]);
            failed(&out, 2, &[problem, "nothing was changed"]);
        }
    }
    failed(&attach("no-file", &server, "write", "issue", &["good.txt", ""]), 2, &["<FILE>..."]);
    assert_eq!(server.lines(), [""; 0]);
}

/// Confluence 9.2 keeps these names.
#[test]
fn a_name_that_only_looks_encoded_is_taken() {
    let home = clean("not-encoded");
    let names = ["=?x.txt", "a=?UTF-8?Q?b?=.txt", "=?UTF-8?B?67O0", "a?=b.txt", "=?a?=.txt"];
    for name in names {
        fs::write(home.join(name), "x").expect("file");
    }
    let server = taking(|_, _| None);
    done(&attach("not-encoded", &server, "write", "page", &names));
    assert_eq!(sent(&server).into_iter().map(|(_, name, _)| name).collect::<Vec<_>>(), names);
}

#[test]
fn a_file_that_jira_does_not_take_is_refused_before_the_first_is_sent() {
    let home = clean("limit");
    fs::write(home.join("small.bin"), b"12345").expect("file");
    fs::write(home.join("large.bin"), b"123456").expect("file");
    for (meta, words) in [
        (
            json!({"enabled": true, "uploadLimit": 5}),
            &["more than 5 bytes", "large.bin has 6", "nothing was changed"][..],
        ),
        (json!({"enabled": false}), &["server lab", "no attachments", "nothing was changed"]),
    ] {
        for grade in ["preview", "write"] {
            let meta = meta.clone();
            let server = taking(move |line, _| line.ends_with("/attachment/meta").then(|| ok(meta.clone())));
            failed(&attach("limit", &server, grade, "issue", &["small.bin", "large.bin"]), 2, words);
            assert_eq!(sent(&server), []);
        }
    }
    let meta = json!({"enabled": true, "uploadLimit": 5});
    let server = taking(move |line, _| line.ends_with("/attachment/meta").then(|| ok(meta.clone())));
    done(&attach("limit", &server, "write", "issue", &["small.bin"]));
}

#[test]
fn a_large_file_arrives_byte_by_byte() {
    let home = clean("large");
    // With the start of what atldc puts between the parts of a request.
    let content: Vec<u8> = (0..20_000_000u32).map(|at| (at % 251) as u8).chain(*b"\r\n--atldc-0--\r\n").collect();
    fs::write(home.join("large.bin"), &content).expect("file");
    for (what, path) in [("issue", TO_ISSUE), ("page", TO_PAGE)] {
        let server = taking(|_, _| None);
        done(&attach("large", &server, "write", what, &["large.bin"]));
        let all = sent(&server);
        assert_eq!((all.len(), all[0].0.as_str(), all[0].1.as_str()), (1, path, "large.bin"));
        assert!(all[0].2 == content, "{what}");
    }
}

fn delete(name: &str, server: &Server, grade: &str, what: &str, attachment: &str) -> Out {
    let config = lab(server).replace("[servers.lab]\n", "[servers.lab]\nallow_delete = true\n");
    let target = if what == "issue" { "PROJ-1" } else { "123" };
    run(name, &config, &[grade, what, "delete-attachment", target, attachment])
}

#[test]
fn one_attachment_is_deleted() {
    let by = "2026-12-28T11:00:53.057+0000, Kim (kim)";
    let (issue, page) = ("issue PROJ-1 Login fails", "page 123 Notes");
    let (of_issue, of_page) = ("/rest/api/2/attachment/", "/rest/api/content/");
    let in_trash = "Attachment old.txt: 70 bytes, version 3, 2026-12-25, Kim (kim) -> in the trash of its space, \
                    with 1 earlier version\n";
    for (what, name, wanted, changes, path) in [
        (
            "issue",
            issue,
            "보고 a\\b;1%.pdf",
            format!("Attachment 보고 a\\b;1%.pdf: 12 bytes, id 100, {by} -> deleted for good\n"),
            format!("{of_issue}100"),
        ),
        (
            "issue",
            issue,
            "9",
            format!("Attachment a.log: 70000000 bytes, id 9, {by} -> deleted for good\n"),
            format!("{of_issue}9"),
        ),
        ("page", page, "old.txt", in_trash.to_owned(), format!("{of_page}att9")),
    ] {
        let server = taking(|_, _| None);
        let out = delete("delete", &server, "preview", what, wanted);
        done(&out);
        assert!(out.stdout.ends_with(&format!("\n\nChange of {name}\n{changes}")), "{}", out.stdout);
        assert!(server.lines().iter().all(|line| line.starts_with("GET ")), "{:?}", server.lines());

        let out = delete("delete", &server, "write", what, wanted);
        done(&out);
        assert!(out.stdout.starts_with(&format!("Changed {name}\n")), "{}", out.stdout);
        assert!(out.stdout.ends_with(&format!(" (server lab)\n{changes}")), "{}", out.stdout);
        let lines = server.lines();
        let deletes: Vec<_> = lines.iter().filter(|line| !line.starts_with("GET ")).collect();
        assert_eq!(deletes, [&format!("DELETE {path}")]);
    }
}

/// The refusal of a name that several have gives their ids, and a file can have one of those for a name.
#[test]
fn a_name_that_is_the_id_of_another_is_refused() {
    clean("name-or-id");
    let kind = || json!("text/plain");
    let try_all = |all: Value, wanted: &str| {
        let server = taking(move |line, _| {
            let issue = json!({"key": "PROJ-1", "fields": {"summary": "Login fails", "attachment": all}});
            line.starts_with("GET /rest/api/2/issue/PROJ-1?").then(|| ok(issue))
        });
        let deleted = delete("name-or-id", &server, "write", "issue", wanted);
        let saved = save("name-or-id", &server, wanted, "x.txt");
        let lines = server.lines();
        let id = lines.iter().find_map(|line| line.strip_prefix("DELETE /rest/api/2/attachment/").map(str::to_owned));
        (deleted, saved, id)
    };
    let mixed = || json!([file("9", "a.log", kind(), 5), file("11", "a.log", kind(), 5), file("20", "9", kind(), 5)]);
    let refusal = |wanted: &str, all: &str| {
        format!(
            "{wanted:?} is the name and the id of different attachments of issue PROJ-1; give one of these: {all}\n"
        )
    };
    let (deleted, saved, _) = try_all(mixed(), "9");
    let words = refusal("9", "\"a.log (9)\", \"9 (20)\"");
    failed(&deleted, 2, &[&words]);
    failed(&saved, 2, &[&words]);
    for (wanted, id) in [("a.log (9)", "9"), ("9 (20)", "20"), ("11", "11"), ("20", "20")] {
        let (deleted, _, gone) = try_all(mixed(), wanted);
        done(&deleted);
        assert_eq!(gone.as_deref(), Some(id), "{wanted}");
    }
    // The id is that of one with this name.
    let same = || json!([file("9", "9", kind(), 5), file("20", "9", kind(), 5)]);
    failed(&try_all(same(), "9").0, 2, &[&refusal("9", "\"9 (9)\", \"9 (20)\"")]);
    let (deleted, _, gone) = try_all(json!([file("9", "9", kind(), 5)]), "9");
    done(&deleted);
    assert_eq!(gone.as_deref(), Some("9"));
    // A name can look like what a refusal gives.
    let like = json!([file("9", "a.log", kind(), 5), file("20", "a.log (9)", kind(), 5)]);
    let words = refusal("a.log (9)", "\"a.log (9)\", \"a.log (9) (20)\"");
    failed(&try_all(like, "a.log (9)").0, 2, &[&words]);
}

/// One name in two forms of Unicode: with letters that have their accent, and with accents of their own, as from macOS.
const COMPOSED: &str = "r\u{e9}sum\u{e9}.txt";
const DECOMPOSED: &str = "re\u{301}sume\u{301}.txt";

/// Finds a name in its own form only, as Confluence 9.2 does.
fn with_page_files(names: &'static [&'static str]) -> Server {
    let file = |(at, name): (usize, &&str)| {
        let version = json!({"number": 1, "when": "2026-12-25", "by": {"username": "kim", "displayName": "Kim"}});
        json!({"id": format!("att{at}"), "title": name, "extensions": {"mediaType": "text/plain", "fileSize": 4}, "version": version})
    };
    let all: Vec<_> = names.iter().enumerate().map(file).collect();
    taking(move |line, _| {
        if line.starts_with("GET /download/attachments/123/") {
            return Some(Reply { body: b"text".into(), ..ok(Value::Null) });
        }
        if line.contains("/data") {
            return Some(ok(json!({"id": "att0"})));
        }
        let query = line.strip_prefix("GET /rest/api/content/123/child/attachment?")?;
        let of_name = |file: &&Value| {
            let name = file["title"].as_str().expect("title").replace('\u{e9}', "%C3%A9").replace('\u{301}', "%CC%81");
            query.starts_with(&format!("filename={name}&"))
        };
        let found: Vec<_> =
            if query.starts_with("filename=") { all.iter().filter(of_name).collect() } else { all.iter().collect() };
        Some(ok(json!({"results": found, "limit": 100, "_links": {}})))
    })
}

#[test]
fn a_file_of_a_page_is_found_in_any_form_of_its_name() {
    let home = clean("page-forms");
    let read = |server: &Server, name: &str| {
        let _ = fs::remove_file(home.join("x.txt"));
        run("page-forms", &lab(server), &["read", "page", "attachment", "123", name, "--save", "x.txt"])
    };
    let both: &[&str] = &[DECOMPOSED, COMPOSED];
    let (composed, decomposed) = ("r%C3%A9sum%C3%A9.txt", "re%CC%81sume%CC%81.txt");
    for (names, wanted, url, id) in [
        (&[DECOMPOSED][..], COMPOSED, decomposed, "att0"),
        (&[COMPOSED], DECOMPOSED, composed, "att0"),
        // Its own form goes first.
        (both, COMPOSED, composed, "att1"),
        (both, DECOMPOSED, decomposed, "att0"),
    ] {
        let server = with_page_files(names);
        done(&read(&server, wanted));
        let last = server.lines().pop().expect("request");
        assert_eq!(last, format!("GET /download/attachments/123/{url}?download=true"));
        done(&delete("page-forms", &server, "write", "page", wanted));
        assert_eq!(server.lines().pop().expect("request"), format!("DELETE /rest/api/content/{id}"));
    }
    let server = with_page_files(&[DECOMPOSED]);
    failed(&read(&server, "r\u{e8}sum\u{e9}.txt"), 4, &["page 123 has no attachment"]);
    // A name in ASCII has one form.
    let server = with_page_files(&[DECOMPOSED]);
    failed(&read(&server, "resume.txt"), 4, &["page 123 has no attachment"]);
    assert!(server.lines().iter().all(|line| !line.contains("limit=")), "{:?}", server.lines());
}

/// Confluence would make a second file of the same name, or give the first one the other form.
#[test]
fn a_file_with_another_form_of_a_name_is_the_same_file() {
    let home = clean("attach-forms");
    for name in [COMPOSED, DECOMPOSED, "R\u{e9}sum\u{e9}.txt"] {
        fs::write(home.join(name), "new").expect("file");
    }
    let attach = |options: &[&str]| {
        let server = with_page_files(&[DECOMPOSED]);
        (attach("attach-forms", &server, "write", "page", options), sent(&server))
    };
    let (out, files) = attach(&[COMPOSED]);
    failed(&out, 2, &[&format!("page 123 Notes has {DECOMPOSED} already; --new-version")]);
    assert_eq!(files, []);
    let (out, files) = attach(&[COMPOSED, "--new-version"]);
    done(&out);
    let line = format!("Attachment {DECOMPOSED}: 4 bytes, version 1 -> 3 bytes, version 2\n");
    assert!(out.stdout.ends_with(&line), "{}", out.stdout);
    assert_eq!(files, [(format!("{TO_PAGE}/att0/data"), DECOMPOSED.to_owned(), b"new".to_vec())]);
    let (out, files) = attach(&["R\u{e9}sum\u{e9}.txt", "--new-version"]);
    failed(&out, 2, &[&format!("the name is {DECOMPOSED} there; rename the file")]);
    assert_eq!(files, []);
    let (out, _) = attach(&[COMPOSED, DECOMPOSED, "--new-version"]);
    failed(&out, 2, &["two of the files have the name"]);
}

#[test]
fn a_file_of_an_issue_is_found_in_any_form_of_its_name() {
    let home = clean("issue-forms");
    fs::write(home.join(COMPOSED), "new").expect("file");
    let of = |id: &str, name: &str| file(id, name, json!("text/plain"), 4);
    let try_all = |all: Value, wanted: &str| {
        let server = taking(move |line, _| {
            let issue = json!({"key": "PROJ-1", "fields": {"summary": "Login fails", "attachment": all}});
            line.starts_with("GET /rest/api/2/issue/PROJ-1?").then(|| ok(issue))
        });
        let out = delete("issue-forms", &server, "write", "issue", wanted);
        let shown = attach("issue-forms", &server, "preview", "issue", &[COMPOSED]).stdout;
        (out, server.lines().into_iter().find(|line| line.starts_with("DELETE ")), shown)
    };
    let gone = |id: &str| Some(format!("DELETE /rest/api/2/attachment/{id}"));
    let one = json!([of("5", DECOMPOSED)]);
    let both = json!([of("5", COMPOSED), of("6", DECOMPOSED)]);
    for (all, wanted, id) in [
        (&one, COMPOSED.to_owned(), "5"),
        (&one, format!("{COMPOSED} (5)"), "5"),
        (&both, COMPOSED.to_owned(), "5"),
        (&both, DECOMPOSED.to_owned(), "6"),
    ] {
        let (out, deleted, _) = try_all(all.clone(), &wanted);
        done(&out);
        assert_eq!(deleted, gone(id), "{wanted}");
    }
    let (_, _, shown) = try_all(both, "5");
    assert!(shown.ends_with(": - -> 3 bytes, beside 2 others with this name\n"), "{shown}");
    let twice = json!([of("5", DECOMPOSED), of("6", DECOMPOSED)]);
    failed(&try_all(twice, COMPOSED).0, 2, &["has 2 attachments with the name", "6 (4 bytes", "5 (4 bytes"]);
}

/// Confluence deletes all versions at once.
#[test]
fn the_versions_that_go_along_are_counted() {
    let delete = |versions: Vec<Value>, number: u64| {
        let server = taking(move |line, _| {
            let version = json!({"number": number, "when": "2026-12-25", "by": {"username": "kim"}});
            let file = json!({"id": "att9", "title": "a.txt", "extensions": {"fileSize": 7}, "version": version});
            match line {
                line if line.contains("/child/attachment?filename=a.txt") => Some(ok(json!({"results": [file]}))),
                line if line.contains("/att9/version?") => Some(match versions.is_empty() {
                    true => status(500, json!({"message": "Busy"})),
                    false => ok(json!({"results": versions, "limit": 100, "_links": {}})),
                }),
                _ => None,
            }
        });
        (delete("versions", &server, "write", "page", "a.txt"), server.lines())
    };
    let all = |numbers: &[u64]| numbers.iter().map(|number| json!({"number": number})).collect::<Vec<_>>();
    for (versions, number, end) in [
        (all(&[4, 3, 1]), 4, "-> in the trash of its space, with 2 earlier versions\n"),
        (all(&[4]), 4, "-> in the trash of its space\n"),
        // There is nothing to ask for.
        (vec![], 1, "-> in the trash of its space\n"),
    ] {
        let (out, _) = delete(versions, number);
        done(&out);
        assert!(out.stdout.ends_with(end), "{}", out.stdout);
    }
    let (out, lines) = delete(vec![], 2);
    failed(&out, 1, &["500: Busy"]);
    assert!(lines.iter().all(|line| line.starts_with("GET ")), "{lines:?}");
}

#[test]
fn an_attachment_that_is_not_clear_is_not_deleted() {
    let several = [
        "issue PROJ-1 has 2 attachments with the name a.log",
        "11 (5 bytes, 2026",
        "9 (70000000 bytes",
        "nothing was changed",
    ];
    for (what, wanted, code, words) in [
        ("issue", "a.log", 2, &several[..]),
        ("issue", "7", 4, &["no attachment \"7\"", "a.log (9)"]),
        ("page", "gone.txt", 4, &["page 123 has no attachment \"gone.txt\"", "read page attachments"]),
    ] {
        for grade in ["preview", "write"] {
            let server = taking(|_, _| None);
            failed(&delete("not-deleted", &server, grade, what, wanted), code, words);
            assert!(server.lines().iter().all(|line| line.starts_with("GET ")), "{:?}", server.lines());
        }
    }
}

#[test]
fn a_failure_says_if_the_attachment_can_be_gone() {
    for (reply, code, words) in [
        (status(403, json!({"message": "No"})), 4, "403: No; not changed: Attachment old.txt: 70 bytes"),
        (
            status(500, json!({"message": "Disk"})),
            1,
            "may have been changed all the same: Attachment old.txt: 70 bytes",
        ),
    ] {
        let reply = Mutex::new(Some(reply));
        let server = taking(move |line, _| line.starts_with("DELETE ").then(|| reply.lock().expect("reply").take())?);
        failed(&delete("delete-fails", &server, "write", "page", "old.txt"), code, &[words]);
    }
}

/// A server can take a blank name for none, and then gives any attachment.
#[test]
fn an_attachment_with_another_name_is_left_alone() {
    let home = clean("other-name");
    fs::write(home.join("a.txt"), "a").expect("file");
    for wanted in ["", " ", "a.txt"] {
        let server = taking(|line, _| {
            let any =
                json!({"id": "att9", "title": "old.txt", "extensions": {"fileSize": 70}, "version": {"number": 3}});
            line.contains("child/attachment?filename=").then(|| ok(json!({"results": [any]})))
        });
        let words = [&*format!("page 123 has no attachment {wanted:?}")];
        failed(&delete("other-name", &server, "write", "page", wanted), 4, &words);
        let args = ["read", "page", "attachment", "123", wanted, "--save", "b.txt"];
        failed(&run("other-name", &lab(&server), &args), 4, &words);
        assert!(server.lines().iter().all(|line| line.starts_with("GET /rest/")), "{:?}", server.lines());
    }
}
