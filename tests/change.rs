//! Runs the commands that replace what exists, against servers of the test's own. The answers have the shape that Jira
//! 9.12 and Confluence 9.2 give.

mod common;

use serde_json::{Value, json};

use common::{
    Out, Reply, Server, call, configure, done, failed, file, home, json_of, lab, lab_with_macros, ok, run, status,
};

const GRADES: [&str; 2] = ["preview", "write"];
const UPDATE_PAGE: [&str; 3] = ["page", "update", "123"];
const UPDATE_PAGE_COMMENT: [&str; 4] = ["page", "update-comment", "123", "778"];
const UPDATE_ISSUE: [&str; 3] = ["issue", "update", "PROJ-1"];
const UPDATE_ISSUE_COMMENT: [&str; 4] = ["issue", "update-comment", "PROJ-1", "10100"];
const UPDATES: [&[&str]; 4] = [&UPDATE_PAGE, &UPDATE_PAGE_COMMENT, &UPDATE_ISSUE, &UPDATE_ISSUE_COMMENT];

const DELETE_PAGE: [&str; 3] = ["page", "delete", "123"];
const DELETE_PAGE_COMMENT: [&str; 4] = ["page", "delete-comment", "123", "778"];
const DELETE_ISSUE: [&str; 3] = ["issue", "delete", "PROJ-1"];
const DELETE_ISSUE_COMMENT: [&str; 4] = ["issue", "delete-comment", "PROJ-1", "10100"];
const DELETES: [&[&str]; 4] = [&DELETE_PAGE, &DELETE_PAGE_COMMENT, &DELETE_ISSUE, &DELETE_ISSUE_COMMENT];

/// The bodies on the server.
#[derive(Clone)]
struct Bodies {
    page: &'static str,
    page_comment: &'static str,
    issue: Value,
    issue_comment: &'static str,
    /// What is attached to the page and to the issue, by id.
    attached: &'static [(&'static str, &'static str)],
}

fn plain() -> Bodies {
    Bodies {
        page: "<p>Old page</p>",
        page_comment: "<p>Old note</p>",
        issue: json!("Old issue"),
        issue_comment: "Old remark",
        attached: &[],
    }
}

/// As `read` prints it.
fn hash(body: &str) -> String {
    format!("{:016x}", dc_markup::hash(body.as_bytes()))
}

impl Bodies {
    /// The hash of the body that `command` replaces.
    fn hash(&self, command: &[&str]) -> String {
        hash(match (command[0], command.len()) {
            ("page", 3) => self.page,
            ("page", _) => self.page_comment,
            (_, 3) => self.issue.as_str().unwrap_or_default(),
            _ => self.issue_comment,
        })
    }

    fn answer(&self, line: &str) -> Reply {
        let by = json!({"username": "kim", "displayName": "Kim", "name": "kim"});
        let storage = |body: &str| json!({"storage": {"value": body, "representation": "storage"}});
        let version = json!({"number": 7, "when": "2026-12-25T02:59:51.436Z", "by": by});
        let space = json!({"key": "DEV", "name": "Development"});
        let comment = json!({"id": "10100", "author": by, "created": "2026-12-25", "updated": "2026-12-25",
                             "body": self.issue_comment});
        let page_comment = json!({"id": "778", "type": "comment", "title": "Re: Notes", "space": space, "version": version,
                                  "container": {"id": "123", "type": "page"}, "body": storage(self.page_comment)});
        let attached = self.attached.iter().map(|(id, name)| json!({"id": id, "filename": name}));
        let attached: Vec<_> = attached.collect();
        match line.split('?').next().expect("line") {
            "GET /rest/api/user/current" => ok(json!({"type": "known", "username": "kim"})),
            "GET /rest/api/2/myself" => ok(json!({"name": "kim"})),
            "GET /rest/api/content/123" => ok(json!({"id": "123", "type": "page", "title": "Notes", "space": space,
                "version": version, "body": storage(self.page)})),
            "GET /rest/api/content/778" => ok(page_comment),
            "GET /rest/api/content/123/child/comment" => ok(json!({"results": [page_comment], "_links": {}})),
            "GET /rest/api/content/123/child/attachment" if line.contains("filename=") => {
                ok(json!({"results": [], "_links": {}}))
            }
            "GET /rest/api/content/123/child/attachment" => {
                let all = self.attached.iter().map(|(id, name)| json!({"id": format!("att{id}"), "title": name}));
                ok(json!({"results": all.collect::<Vec<_>>(), "_links": {}}))
            }
            "GET /rest/api/2/issue/PROJ-1/comment/10100" => ok(comment),
            "GET /rest/api/2/issue/PROJ-1/remotelink" => ok(json!([])),
            "GET /rest/api/2/issue/PROJ-1" => ok(json!({"key": "PROJ-1", "names": {}, "fields": {
                "summary": "Login fails", "description": self.issue, "attachment": attached,
                "comment": {"total": 1, "comments": [comment]}}})),
            "PUT /rest/api/content/123" => ok(json!({"id": "123", "type": "page"})),
            "PUT /rest/api/content/778" => ok(json!({"id": "778", "type": "comment"})),
            "PUT /rest/api/2/issue/PROJ-1" => Reply { body: vec![], ..status(204, json!(0)) },
            "PUT /rest/api/2/issue/PROJ-1/comment/10100" => ok(json!({"id": "10100"})),
            "DELETE /rest/api/content/123"
            | "DELETE /rest/api/content/778"
            | "DELETE /rest/api/2/issue/PROJ-1"
            | "DELETE /rest/api/2/issue/PROJ-1/comment/10100" => Reply { body: vec![], ..status(204, json!(0)) },
            line if line.starts_with("DELETE /rest/api/content/att")
                || line.starts_with("DELETE /rest/api/2/attachment/") =>
            {
                Reply { body: vec![], ..status(204, json!(0)) }
            }
            line if line.starts_with("POST ") && line.contains("/attachment") => ok(json!({"results": []})),
            _ => status(404, json!({"message": "No content found", "errorMessages": []})),
        }
    }

    fn serve(self) -> Server {
        Server::by_line(move |line, _| self.answer(line))
    }

    /// As `serve`, but answers the requests that start with `failing` with `reply`.
    fn serve_but(self, failing: &'static str, reply: impl Fn() -> Reply + Send + 'static) -> Server {
        Server::by_line(move |line, _| if line.starts_with(failing) { reply() } else { self.answer(line) })
    }
}

/// The requests that could change something.
fn changes(server: &Server) -> Vec<String> {
    server.lines().into_iter().filter(|line| !line.starts_with("GET ")).collect()
}

fn sent(server: &Server) -> Value {
    let requests = server.requests.lock().expect("requests");
    serde_json::from_slice(&requests.last().expect("request").body).expect("JSON")
}

/// Runs an update with a new text and the hash of the old one.
fn update(name: &str, server: &Server, grade: &str, command: &[&str], hash: &str, more: &[&str]) -> Out {
    let body = file(name, "New *text*\n");
    let args = [&[grade], command, &["--body-file", &body, "--body-hash", hash], more].concat();
    run(name, &lab(server), &args)
}

#[test]
fn a_body_is_replaced_and_nothing_else() {
    let storage = json!({"storage": {"value": "<p>New <em>text</em></p>", "representation": "storage"}});
    let page = json!({"type": "page", "title": "Notes", "version": {"number": 8}, "body": storage});
    let comment = json!({"type": "comment", "title": "Re: Notes", "version": {"number": 8}, "body": storage});
    for (command, line, body, named) in [
        (UPDATES[0], "PUT /rest/api/content/123", page, "page 123 Notes\n{}/pages/viewpage.action?pageId=123"),
        (
            UPDATES[1],
            "PUT /rest/api/content/778",
            comment,
            "comment 778 on page 123\n{}/pages/viewpage.action?pageId=123&focusedCommentId=778",
        ),
        (
            UPDATES[2],
            "PUT /rest/api/2/issue/PROJ-1",
            json!({"fields": {"description": "New _text_"}}),
            "issue PROJ-1 Login fails\n{}/browse/PROJ-1",
        ),
        (
            UPDATES[3],
            "PUT /rest/api/2/issue/PROJ-1/comment/10100",
            json!({"body": "New _text_"}),
            "comment 10100 on PROJ-1\n{}/browse/PROJ-1?focusedCommentId=10100",
        ),
    ] {
        let server = plain().serve();
        let out = update("replaced", &server, "write", command, &plain().hash(command), &[]);
        done(&out);
        assert_eq!(changes(&server), [line]);
        assert_eq!(server.lines().last().map(String::as_str), Some(line));
        assert_eq!(sent(&server), body);
        assert_eq!(out.stdout, format!("Changed {} (server lab)\n", named.replace("{}", &server.url)));
    }
}

#[test]
fn the_hash_that_read_prints_is_the_one_that_write_takes() {
    let issue = Bodies { issue: Value::Null, ..plain() };
    for (read, command) in [
        (&["read", "page", "show", "123"][..], UPDATES[0]),
        (&["read", "page", "comment", "123", "778"], UPDATES[1]),
        (&["read", "issue", "show", "PROJ-1", "--fields", "description"], UPDATES[2]),
        (&["read", "issue", "comment", "PROJ-1", "10100"], UPDATES[3]),
    ] {
        let server = issue.clone().serve();
        let names = r#""names":{"description":"Description"}"#;
        let bodies = issue.clone();
        let reading = Server::by_line(move |line, _| {
            let reply = bodies.answer(line);
            let body = String::from_utf8(reply.body).expect("UTF-8").replace(r#""names":{}"#, names);
            Reply { body: body.into(), ..reply }
        });
        let out = run("hash", &lab(&reading), read);
        done(&out);
        let hash = out.stdout.split_once("\nBody hash: ").expect("hash").1.split('\n').next().expect("line");
        done(&update("hash", &server, "write", command, hash, &[]));
    }
}

#[test]
fn a_body_that_is_not_the_one_that_was_read_stays() {
    for command in UPDATES {
        for grade in GRADES {
            let server = plain().serve();
            let out = update("other-hash", &server, grade, command, &hash("Older"), &[]);
            failed(&out, 2, &[&hash("Older"), "read it again", "nothing was changed"]);
            // With the hash, the next call could skip the reading.
            assert!(!out.stderr.contains(&plain().hash(command)), "{}", out.stderr);
            assert_eq!(changes(&server), [""; 0]);
        }
    }
}

#[test]
fn a_body_with_what_markdown_cannot_hold_is_replaced_only_on_demand() {
    let bodies = Bodies {
        page: "<p>a <ac:emoticon ac:name=\"tick\" /></p>",
        page_comment: "<p>Not XML",
        issue: json!("{color:red}a{color}"),
        issue_comment: "{panel:bgColor=red}\na\n{panel}",
        attached: &[],
    };
    for (command, loss) in UPDATES.into_iter().zip(["emoticon", "not converted", "colour", "colour"]) {
        for grade in GRADES {
            let server = bodies.clone().serve();
            let call = |more| update("loss", &server, grade, command, &bodies.hash(command), more);
            failed(&call(&[]), 2, &["Markdown cannot hold", loss, "--allow-loss", "nothing was changed"]);
            assert_eq!(changes(&server), [""; 0]);
            let out = call(&["--allow-loss"]);
            done(&out);
            assert_eq!(changes(&server).len(), usize::from(grade == "write"));
            assert_eq!(out.stdout.contains(loss), grade == "preview", "{}", out.stdout);
        }
    }
}

/// A body with parts that Markdown cannot hold, and with an image whose name is not one of atldc.
const RICH: &str = "<ac:layout><ac:layout-section ac:type=\"two_equal\"><ac:layout-cell>\
    <ac:structured-macro ac:name=\"toc\" ac:macro-id=\"m1\" />\
    <p style=\"color: red;\">One <ac:inline-comment-marker ac:ref=\"r1\">marked</ac:inline-comment-marker> word</p>\
    </ac:layout-cell><ac:layout-cell>\
    <p><ac:image ac:align=\"right\"><ri:attachment ri:filename=\"screenshot.png\" /></ac:image></p>\
    <p><ac:link><ri:user ri:userkey=\"k1\" /></ac:link> and <ac:emoticon ac:name=\"tick\" /></p>\
    </ac:layout-cell></ac:layout-section></ac:layout>";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\nold";

fn rich() -> Bodies {
    Bodies { page: RICH, page_comment: RICH, ..plain() }
}

/// As `Bodies::serve`, with the image that `RICH` shows.
fn serve_image(image: impl Fn() -> Reply + Send + 'static) -> Server {
    Server::by_line(move |line, _| match line {
        "GET /rest/api/content/123/child/attachment?filename=screenshot.png" => ok(json!({"results": [{}]})),
        "GET /download/attachments/123/screenshot.png?download=true" => image(),
        _ => rich().answer(line),
    })
}

/// The Markdown of the page or comment, printed and saved. The image is beside the file of the second one.
fn read_twice(name: &str, server: &Server, command: &[&str]) -> [(String, String); 2] {
    let shown = if command.len() == 3 { vec!["page", "show", "123"] } else { vec!["page", "comment", "123", "778"] };
    let printed = run(name, &lab(server), &[&["read"], &shown[..]].concat());
    done(&printed);
    let printed = printed.stdout.split_once("no write takes it):\n").expect("body").1.to_owned();
    let folder = home(name);
    for file in ["page.md", "screenshot.png"] {
        _ = std::fs::remove_file(folder.join(file));
    }
    done(&call(name, &[&["read"], &shown[..], &["--save", "page.md"]].concat(), ""));
    let saved = std::fs::read_to_string(folder.join("page.md")).expect("page.md");
    assert!(
        saved.contains("(screenshot.png)") && printed.contains("(attachment:screenshot.png)"),
        "{saved}\n{printed}"
    );
    [("printed.md".to_owned(), printed), ("page.md".to_owned(), saved)]
}

fn png() -> Reply {
    Reply { body: PNG.into(), ..ok(Value::Null) }
}

/// Runs an update of `RICH` with `text` in the file `file` of the folder that atldc runs in.
fn update_rich(name: &str, grade: &str, command: &[&str], (file, text): (&str, &str), more: &[&str]) -> Out {
    std::fs::write(home(name).join(file), text).expect("file");
    call(name, &[&[grade], command, &["--body-file", file, "--body-hash", &hash(RICH)], more].concat(), "")
}

#[test]
fn what_the_markdown_does_not_change_stays_as_it_is() {
    for command in &UPDATES[..2] {
        let server = serve_image(png);
        for (file, text) in read_twice("stays", &server, command) {
            for (from, to, old, new) in [
                ("", "", "", ""),
                ("\n", "\r\n", "", ""),
                ("word", "text", " word</p>", " text</p>"),
                ("marked", "noted", ">marked<", ">noted<"),
                (
                    "One marked word",
                    "One marked word\n\nTwo **new**",
                    "word</p>",
                    "word</p><p>Two <strong>new</strong></p>",
                ),
                (
                    "One marked word\n\n",
                    "",
                    &RICH[RICH.find("<p style").expect("p")..RICH.find("</ac:layout-cell>").expect("cell")],
                    "",
                ),
            ] {
                let text = if from.is_empty() { text.clone() } else { text.replace(from, to) };
                let out = update_rich("stays", "write", command, (&file, &text), &[]);
                done(&out);
                let body = &sent(&server)["body"]["storage"]["value"];
                assert_eq!(body.as_str(), Some(RICH.replacen(old, new, 1).as_str()), "{file}: {from:?} is {to:?}");
                assert!(!out.stdout.contains("attached") && !out.stdout.contains("simplified"), "{}", out.stdout);
            }
        }
        let attached = changes(&server).into_iter().filter(|line| !line.starts_with("PUT ")).collect::<Vec<_>>();
        assert_eq!(attached, [""; 0]);
    }
}

#[test]
fn a_refusal_names_only_what_the_changed_parts_lose() {
    for command in &UPDATES[..2] {
        let server = serve_image(png);
        let [(file, text), _] = read_twice("names", &server, command);
        // The words around the emoticon can change, but not the emoticon.
        let text = text.replace(":tick:", "x").replace("(tick)", "x");
        for grade in GRADES {
            let out = update_rich("names", grade, command, (&file, &text), &[]);
            failed(&out, 2, &["Markdown cannot hold", "emoticon", "nothing was changed", "--allow-loss"]);
            for kept in ["layout", "colour", "inline comment", "toc"] {
                assert!(!out.stderr.contains(kept), "{kept}: {}", out.stderr);
            }
        }
        assert_eq!(changes(&server), [""; 0]);
        done(&update_rich("names", "write", command, (&file, &text), &["--allow-loss"]));
        let body = sent(&server)["body"]["storage"]["value"].as_str().expect("body").to_owned();
        let changed = RICH.find("<p><ac:link>").expect("p");
        assert_eq!(body[..changed], RICH[..changed]);
        assert!(!body.contains("ac:emoticon"), "{body}");
    }
}

#[test]
fn what_goes_with_its_text_is_named() {
    let line = "removed with its text: colour, inline comment\n";
    for command in &UPDATES[..2] {
        let server = serve_image(png);
        let [(file, text), _] = read_twice("removed", &server, command);
        let less = text.replace("One marked word\n\n", "");
        assert_ne!(less, text);
        for grade in GRADES {
            let call = |text: &str, more: &[&str]| update_rich("removed", grade, command, (&file, text), more);
            let out = call(&less, &[]);
            done(&out);
            assert!(out.stdout.contains(line), "{}", out.stdout);
            assert_eq!(json_of(&call(&less, &["--json"]))["removed"], "colour, inline comment");
            assert_eq!(json_of(&call(&text, &["--json"]))["removed"], Value::Null);
            // The text is still there.
            failed(&call(&format!("{less}\n\n- One marked word"), &[]), 2, &["loses", "colour, inline comment"]);
        }
    }
}

#[test]
fn a_link_that_loses_its_heading_is_named() {
    const OLD: &str = "<h1>Setup</h1><p><ac:link ac:anchor=\"Setup\"><ac:link-body>how</ac:link-body></ac:link></p>";
    let old_hash = hash(OLD);
    for command in &UPDATES[..2] {
        for grade in GRADES {
            let server = Bodies { page: OLD, page_comment: OLD, ..plain() }.serve();
            configure("broken", &lab(&server));
            let call = |text: &str, more: &[&str]| {
                let options = [&[grade], *command, &["--body-file", "-", "--body-hash", &old_hash], more].concat();
                call("broken", &options, text)
            };
            let out = call("# Install\n\n[how](#Setup)", &[]);
            done(&out);
            let line = "links to a heading or an anchor that is gone: #Setup\n";
            assert!(out.stdout.contains(line) && !out.stdout.contains("simplified"), "{}", out.stdout);
            let out = json_of(&call("# Install\n\n[how](#Setup)", &["--json"]));
            assert_eq!(out["broken_links"], json!(["Setup"]));
            assert_eq!(json_of(&call("# Setup\n\n[now](#Setup)", &["--json"]))["broken_links"], json!([]));
            if grade == "write" {
                let body = sent(&server)["body"]["storage"]["value"].clone();
                assert_eq!(body, OLD.replace("how", "now"));
            }
        }
    }
}

#[test]
fn an_image_with_another_content_is_attached_and_takes_the_place() {
    let server = serve_image(png);
    let [_, (file, text)] = read_twice("content", &server, UPDATES[0]);
    std::fs::write(home("content").join("screenshot.png"), [PNG, b"er"].concat()).expect("image");
    let out = update_rich("content", "write", UPDATES[0], (&file, &text), &["--allow-loss"]);
    done(&out);
    let [image, _] = &changes(&server)[..] else { panic!("{:?}", server.lines()) };
    assert_eq!(image, "POST /rest/api/content/123/child/attachment");
    assert!(sent(&server).to_string().contains("screenshot-"), "{}", sent(&server));
    assert!(sent(&server).to_string().contains("ac:name=\\\"toc\\\""), "{}", sent(&server));
}

#[test]
fn an_image_that_cannot_be_compared_stops_the_update() {
    let server = serve_image(png);
    let [_, (file, text)] = read_twice("compared", &server, UPDATES[0]);
    let server = serve_image(|| status(403, json!({"message": "No permission"})));
    for grade in GRADES {
        configure("compared", &lab(&server));
        failed(&update_rich("compared", grade, UPDATES[0], (&file, &text), &[]), 4, &["403"]);
    }
    assert_eq!(changes(&server), [""; 0]);
    // Nothing is downloaded for a body that somebody has changed.
    let older = hash("Older");
    let args = [&["write"], UPDATES[0], &["--body-file", &file, "--body-hash", &older]].concat();
    let before = server.lines().len();
    failed(&call("compared", &args, ""), 2, &["read it again"]);
    assert!(!server.lines()[before..].iter().any(|line| line.contains("download")), "{:?}", server.lines());
}

#[test]
fn an_empty_text_does_not_empty_the_cells_of_a_layout() {
    for text in ["", "\n", "<!-- a -->\n"] {
        let server = rich().serve();
        configure("empty", &lab(&server));
        failed(&update_rich("empty", "write", UPDATES[0], ("empty.md", text), &["--allow-loss"]), 2, &["is empty"]);
        assert_eq!(changes(&server), [""; 0]);
    }
}

#[test]
fn a_preview_of_an_update_shows_the_new_body_and_changes_nothing() {
    for (command, about) in [
        (
            UPDATES[0],
            "Change of page 123 Notes\n\nNew body (Confluence storage format; what has the same Markdown as before is unchanged):\n<p>New <em>text</em></p>\n",
        ),
        (UPDATES[3], "Change of comment 10100 on PROJ-1\n\nNew body (Jira wiki markup):\nNew _text_\n"),
    ] {
        let server = plain().serve();
        let out = update("preview", &server, "preview", command, &plain().hash(command), &[]);
        done(&out);
        let head = "Preview: nothing was changed. The same command with write sends this to server lab at";
        assert_eq!(out.stdout, format!("{head} {}/\n\n{about}", server.url));
        assert_eq!(changes(&server), [""; 0]);
    }
}

#[test]
fn a_new_version_of_a_page_has_the_note() {
    let server = plain().serve();
    let hash = plain().hash(&UPDATE_PAGE);
    let call = |grade| update("note", &server, grade, &UPDATE_PAGE, &hash, &["--note", "Ports\nfixed"]);
    let out = call("preview");
    done(&out);
    assert!(out.stdout.contains("\nChange of page 123 Notes\nNote: Ports fixed\n\nNew body ("), "{}", out.stdout);
    done(&call("write"));
    assert_eq!(sent(&server)["version"], json!({"number": 8, "message": "Ports\nfixed"}));
}

#[test]
fn the_json_of_a_preview_has_the_request_of_the_write() {
    for command in UPDATES {
        let server = plain().serve();
        let call = |grade| {
            let out = update("json", &server, grade, command, &plain().hash(command), &["--json"]);
            json_of(&out)
        };
        let preview = call("preview");
        assert_eq!(changes(&server), [""; 0]);
        let written = call("write");
        let line = server.lines().pop().expect("line");
        let url = format!("{}{}", server.url, line.strip_prefix("PUT ").expect("PUT"));
        assert_eq!(preview["request"], json!({"method": "PUT", "url": url, "body": sent(&server)}));
        assert_eq!(written["response"].is_null(), command == UPDATE_ISSUE);
    }
}

#[test]
fn somebody_who_was_faster_is_not_overwritten() {
    let message = "Version must be incremented on update. Current version is: 8.";
    for command in &UPDATES[..2] {
        let server = plain().serve_but("PUT ", move || status(409, json!({"message": message})));
        let out = update("faster", &server, "write", command, &plain().hash(command), &[]);
        failed(&out, 2, &["409", message, "was not changed", "read it again"]);
        assert_eq!(changes(&server).len(), 1);
    }
}

/// The answer to a change, how the call ends then, and if the change may have been made.
type Answer = (fn() -> Reply, i32, bool);
const ANSWERS: [Answer; 6] = [
    (|| status(0, json!(0)), 1, true),
    (|| status(504, json!(0)), 1, true),
    (|| Reply { body: "<html>Sign in</html>".into(), ..ok(json!(0)) }, 1, true),
    (|| status(400, json!({"message": "Bad", "errorMessages": ["Bad"]})), 1, false),
    (|| status(403, json!({"message": "No permission"})), 4, false),
    (|| status(429, json!(0)).header("Retry-After", "0"), 5, false),
];

#[test]
fn an_update_that_may_have_worked_says_so() {
    for command in UPDATES {
        for (reply, code, is_unsure) in ANSWERS {
            let server = plain().serve_but("PUT ", reply);
            let out = update("unsure", &server, "write", command, &plain().hash(command), &[]);
            failed(&out, code, &[]);
            assert_eq!(out.stderr.contains("may have been changed all the same"), is_unsure, "{}", out.stderr);
            assert_eq!(changes(&server).len(), if code == 5 { 3 } else { 1 });
        }
    }
}

const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\"/>";

#[test]
fn a_replaced_body_comes_after_its_images() {
    let body = file("images", format!("One\n\n{SVG}\n"));
    for command in UPDATES {
        let hash = plain().hash(command);
        let args = [&["write"], command, &["--body-file", &body, "--body-hash", &hash]].concat();
        let server = plain().serve();
        let out = run("images", &lab(&server), &args);
        done(&out);
        let [image, text] = &changes(&server)[..] else { panic!("{:?}", server.lines()) };
        assert!(image.starts_with("POST ") && image.contains("/attachment"), "{image}");
        assert!(text.starts_with("PUT "), "{text}");
        let name = out.stdout.split_once("attached: ").expect("name").1.trim_end();
        assert!(sent(&server).to_string().contains(name), "{name}");

        for (failing, code, words) in [
            ("POST ", 4, ["not attached: image-", "was not changed"]),
            ("PUT ", 4, ["images are attached", "was not changed"]),
        ] {
            let server = plain().serve_but(failing, || status(403, json!({})));
            failed(&run("images", &lab(&server), &args), code, &words);
        }
        let server = plain().serve_but("PUT ", || status(409, json!({})));
        failed(&run("images", &lab(&server), &args), 1, &["images are attached", "read it again"]);
    }
}

#[test]
fn a_macro_that_the_server_does_not_have_stops_the_update() {
    let body = file("macro", "```puml\na\n```\n");
    let server = Server::by_line(|line, _| match line {
        "POST /rest/api/contentbody/convert/view" => ok(json!({"value": "<img class=\"wysiwyg-unknown-macro\" />"})),
        _ => plain().answer(line),
    });
    for command in &UPDATES[..2] {
        let hash = plain().hash(command);
        let args = [&["write"], *command, &["--body-file", &body, "--body-hash", &hash]].concat();
        failed(&run("macro", &lab_with_macros(&server), &args), 2, &["no macro plantuml"]);
    }
    assert!(!changes(&server).iter().any(|line| line.starts_with("PUT ")), "{:?}", server.lines());
}

/// What is there already needs no check, only what the change adds.
#[test]
fn only_a_new_macro_or_parameter_is_checked_for_an_update() {
    const OLD: &str = "<p style=\"color: red;\">a <ac:structured-macro ac:name=\"toc\" ac:macro-id=\"1\">\
        <ac:parameter ac:name=\"old\">1</ac:parameter></ac:structured-macro></p>\
        <ac:structured-macro ac:name=\"gone\" ac:macro-id=\"2\"><ac:parameter ac:name=\"b\">2</ac:parameter>\
        <ac:rich-text-body><p>c</p></ac:rich-text-body></ac:structured-macro>";
    let bodies = Bodies { page: OLD, page_comment: OLD, ..plain() };
    let text = "a [macro toc: old=1]\n\n[macro gone: b=2]\n\nc\n";
    let more = "1</ac:parameter><ac:parameter ac:name=\"maxLevel\">2</ac:parameter>";
    let again =
        "<ac:structured-macro ac:name=\"toc\"><ac:parameter ac:name=\"old\">1</ac:parameter></ac:structured-macro>";
    type Case = (&'static str, &'static str, &'static [&'static str], Result<String, &'static str>);
    let cases: [Case; 7] = [
        ("a", "b", &[], Ok(OLD.replace(">a <", ">b <"))),
        ("a", "a [macro toc: old=1]", &[], Ok(OLD.replace(">a <", &format!(">a {again} <")))),
        ("old=1", "old=1, maxLevel=2", &["toc"], Ok(OLD.replace("1</ac:parameter>", more))),
        ("old=1", "old=1, x=2", &["toc"], Err("the macro toc has no parameter x (it has maxLevel)")),
        // The description of a macro does not name each parameter that a page has.
        ("old=1", "old=2", &["toc"], Ok(OLD.replace(">1<", ">2<"))),
        // The app of a macro can be gone.
        ("b=2", "b=3", &["gone"], Ok(OLD.replace(">2<", ">3<"))),
        ("a", "a [macro gone: b=4]", &["gone"], Err("server lab has no macro gone")),
    ];
    for command in &UPDATES[..2] {
        for (from, to, asked, result) in &cases {
            let answers = bodies.clone();
            let server = Server::by_line(move |line, _| match line {
                "GET /plugins/macrobrowser/browse-macros-details.action?id=toc" => {
                    let level = json!({"name": "maxLevel", "type": {"name": "int"}, "enumValues": null, "aliases": []});
                    let form = json!({"body": {"bodyType": "NONE"}, "parameters": [level]});
                    ok(json!({"details": {"formDetails": form}}))
                }
                line if line.starts_with("GET /plugins/") => ok(json!({"details": null})),
                "POST /rest/api/contentbody/convert/view" => {
                    ok(json!({"value": "<img class=\"wysiwyg-unknown-macro\" />"}))
                }
                _ => answers.answer(line),
            });
            let (body, hash) = (file("macro-change", text.replacen(from, to, 1)), hash(OLD));
            let args = [&["write"], *command, &["--body-file", &body, "--body-hash", &hash]].concat();
            let out = run("macro-change", &lab(&server), &args);
            let lines = server.lines();
            let lines = lines.iter().filter_map(|line| Some(line.split_once("details.action?id=")?.1));
            assert_eq!(lines.collect::<Vec<_>>(), *asked, "{to}");
            match result {
                Ok(want) => {
                    done(&out);
                    assert_eq!(sent(&server)["body"]["storage"]["value"], json!(want), "{to}");
                }
                Err(problem) => {
                    failed(&out, 2, &[problem, "nothing was sent", "was not changed"]);
                    assert!(!changes(&server).iter().any(|line| line.starts_with("PUT ")), "{:?}", changes(&server));
                }
            }
        }
    }
}

const MENTIONS: &str = "<p style=\"color: red;\">Ask <ac:link><ri:user ri:userkey=\"k1\" /></ac:link> or \
    <ac:link><ri:user ri:userkey=\"k2\" /></ac:link> first</p><p>End</p>";

/// `names` answers the questions for the name of a user.
fn serve_mentions(names: impl Fn(&str) -> Reply + Send + 'static) -> Server {
    let bodies = Bodies { page: MENTIONS, page_comment: MENTIONS, ..plain() };
    Server::by_line(move |line, _| match line.split_once("/rest/api/user?") {
        Some((_, question)) => names(question),
        None => bodies.answer(line),
    })
}

fn known_user(question: &str) -> Reply {
    match question {
        "key=k1" | "username=lee" => ok(json!({"username": "lee", "userKey": "k1", "displayName": "Lee"})),
        "key=k2" | "username=park" => ok(json!({"username": "park", "userKey": "k2", "displayName": "Park"})),
        "key=k3" | "username=choi" => ok(json!({"username": "choi", "userKey": "k3", "displayName": "Choi"})),
        _ => status(404, json!({"message": "No user"})),
    }
}

/// Saves the page or comment to `name.md` and gives its text.
fn save_mentions(name: &str, server: &Server, command: &[&str]) -> String {
    let shown = if command.len() == 3 { vec!["page", "show", "123"] } else { vec!["page", "comment", "123", "778"] };
    configure(name, &lab(server));
    _ = std::fs::remove_file(home(name).join("saved.md"));
    done(&call(name, &[&["read"], &shown[..], &["--save", "saved.md"]].concat(), ""));
    std::fs::read_to_string(home(name).join("saved.md")).expect("saved.md")
}

/// Runs an update of `MENTIONS` with `text`, and gives the questions for users that it asks.
fn update_mentions(name: &str, server: &Server, grade: &str, command: &[&str], text: &str) -> (Out, Vec<String>) {
    std::fs::write(home(name).join("changed.md"), text).expect("file");
    let before = server.lines().len();
    let hash = hash(MENTIONS);
    let out = call(name, &[&[grade], command, &["--body-file", "changed.md", "--body-hash", &hash]].concat(), "");
    let lines = server.lines().split_off(before);
    (out, lines.iter().filter_map(|line| Some(line.split_once("/api/user?")?.1.to_owned())).collect())
}

#[test]
fn a_mention_that_stays_keeps_its_key() {
    let choi = "<ac:link><ri:user ri:username=\"choi\" /></ac:link>";
    for command in &UPDATES[..2] {
        let server = serve_mentions(known_user);
        let text = save_mentions("stays-user", &server, command);
        assert_eq!(text, "Ask [~lee] or [~park] first\n\nEnd\n");
        for (from, to, old, new, more) in [
            ("End", "Stop", "End", "Stop".to_owned(), None),
            ("first", "now", "first", "now".to_owned(), None),
            ("[~lee]", "[~userkey:k1]", "", String::new(), None),
            ("End", "[~lee]", "End", "<ac:link><ri:user ri:userkey=\"k1\" /></ac:link>".to_owned(), None),
            ("End", "End [~choi] [~choi]", "End", format!("End {choi} {choi}"), Some("username=choi")),
            ("End", "[~userkey:k3]", "End", choi.replace("username=\"choi", "userkey=\"k3"), Some("key=k3")),
        ] {
            let (out, asked) = update_mentions("stays-user", &server, "write", command, &text.replace(from, to));
            done(&out);
            let want = MENTIONS.replacen(old, &new, 1);
            assert_eq!(sent(&server)["body"]["storage"]["value"], json!(want), "{from} is {to}");
            assert_eq!(asked, ["key=k1", "key=k2"].into_iter().chain(more).collect::<Vec<_>>(), "{from} is {to}");
        }
        let (out, asked) = update_mentions("stays-user", &server, "write", command, &text.replace("End", "[~min]"));
        failed(&out, 2, &["no user \"min\"", "nothing was sent"]);
        assert_eq!(asked, ["key=k1", "key=k2", "username=min"]);
        let (out, _) = update_mentions("stays-user", &server, "write", command, &text.replace("End", "[~userkey:k9]"));
        failed(&out, 2, &["no user with the key \"k9\"", "nothing was sent"]);
        // A preview compares the users, but does not look for the new one.
        let (out, asked) = update_mentions("stays-user", &server, "preview", command, &text.replace("End", "[~min]"));
        done(&out);
        assert_eq!(asked, ["key=k1", "key=k2"]);
    }
}

#[test]
fn a_text_with_the_keys_of_users_needs_no_names() {
    for command in &UPDATES[..2] {
        let server = serve_mentions(|_| status(403, json!({"message": "No permission"})));
        let text = save_mentions("keys", &server, command);
        assert_eq!(text, "Ask [~userkey:k1] or [~userkey:k2] first\n\nEnd\n");
        for (from, to) in [("End", "End"), ("End", "Stop"), ("first", "now")] {
            let (out, asked) = update_mentions("keys", &server, "write", command, &text.replace(from, to));
            done(&out);
            assert_eq!(sent(&server)["body"]["storage"]["value"], json!(MENTIONS.replacen(from, to, 1)));
            assert_eq!(asked, [""; 0]);
        }
        // Only the key that the old text lacks. The server does not say that it is unknown.
        let (out, asked) = update_mentions("keys", &server, "write", command, &text.replace("End", "[~userkey:k3]"));
        done(&out);
        assert_eq!(asked, ["key=k3"]);
        // Without the names nobody knows if this is one of the two.
        let changed = changes(&server).len();
        for grade in GRADES {
            let (out, asked) = update_mentions("keys", &server, grade, command, &text.replace("End", "[~lee]"));
            failed(&out, 4, &["403", "[~lee]", "nothing was changed"]);
            assert_eq!(asked, ["key=k1"], "no more after a failure");
        }
        assert_eq!(changes(&server).len(), changed);
    }
}

/// Somebody who left stays in the text, and only a new mention is meant to reach someone.
#[test]
fn only_a_new_mention_of_nobody_stops_the_update() {
    let link = "<p><ac:link><ri:user ri:username=\"old\" /></ac:link></p>";
    let bodies =
        Bodies { page: link, page_comment: link, issue: json!("Ask [~old]"), issue_comment: "[~old]", attached: &[] };
    for command in UPDATES {
        for (text, code) in [("[~old] and more", 0), ("[~old] and [~new]", 2)] {
            let answers = bodies.clone();
            let server = Server::by_line(move |line, _| match line.split_once("/user") {
                Some((_, "/search?username=new&maxResults=10")) => ok(json!([])),
                Some((_, question)) if question.starts_with('?') => {
                    status(404, json!({"message": "No user", "errorMessages": [], "errors": {}}))
                }
                _ => answers.answer(line),
            });
            let body = file("mentions", text);
            let hash = bodies.hash(command);
            let args = [&["write"], command, &["--body-file", &body, "--body-hash", &hash]].concat();
            let out = run("mentions", &lab(&server), &args);
            let asked: Vec<_> = server.lines().into_iter().filter(|line| line.contains("/user?")).collect();
            if code == 0 {
                done(&out);
                assert_eq!(asked, [""; 0]);
            } else {
                failed(&out, code, &["no user \"new\"", "nothing was sent", "was not changed"]);
                assert!(asked.len() == 1 && asked[0].ends_with("/user?username=new"), "{asked:?}");
                assert_eq!(changes(&server), [""; 0]);
            }
        }
    }
}

/// Runs a deletion on a server that allows it.
fn delete(name: &str, server: &Server, grade: &str, command: &[&str], hash: &str, more: &[&str]) -> Out {
    clean(name, server, grade, command, &[&["--body-hash", hash], more].concat())
}

#[test]
fn what_was_read_is_deleted() {
    for (command, line, named) in [
        (DELETES[0], "DELETE /rest/api/content/123", "page 123 Notes"),
        (DELETES[1], "DELETE /rest/api/content/778", "comment 778 on page 123"),
        (DELETES[2], "DELETE /rest/api/2/issue/PROJ-1", "issue PROJ-1 Login fails"),
        (DELETES[3], "DELETE /rest/api/2/issue/PROJ-1/comment/10100", "comment 10100 on PROJ-1"),
    ] {
        let server = plain().serve();
        let out = delete("deleted", &server, "write", command, &plain().hash(command), &[]);
        done(&out);
        assert_eq!(changes(&server), [line]);
        assert_eq!(out.stdout, format!("Deleted {named} (server lab)\n"));
        let out = delete("deleted", &server, "write", command, &hash("Older"), &[]);
        failed(&out, 2, &[&hash("Older"), "read it again", "nothing was changed"]);
        assert_eq!(changes(&server), [line]);
    }
}

#[test]
fn a_preview_of_a_deletion_shows_what_goes() {
    // What Markdown cannot hold is no obstacle here.
    let bodies = Bodies { page: "<p>a <ac:emoticon ac:name=\"tick\" /></p>", ..plain() };
    for (command, about) in [
        (
            DELETES[0],
            "Deletion of page 123 Notes\nIt goes to the trash of space DEV, and the pages below it stay.\n\n\
             Body (Confluence storage format):\n<p>a <ac:emoticon ac:name=\"tick\" /></p>\n",
        ),
        (
            DELETES[1],
            "Deletion of comment 778 on page 123\nNothing can bring it back. The replies to it stay.\n\n\
             Body (Confluence storage format):\n<p>Old note</p>\n",
        ),
        (
            DELETES[2],
            "Deletion of issue PROJ-1 Login fails\nNothing can bring it back. Comments that go with it: 1, attachments: 0\n\n\
             Body (Jira wiki markup):\nOld issue\n",
        ),
        (
            DELETES[3],
            "Deletion of comment 10100 on PROJ-1\nNothing can bring it back.\n\nBody (Jira wiki markup):\nOld remark\n",
        ),
    ] {
        let server = bodies.clone().serve();
        let out = delete("goes", &server, "preview", command, &bodies.hash(command), &[]);
        done(&out);
        let head = "Preview: nothing was changed. The same command with write sends this to server lab at";
        assert_eq!(out.stdout, format!("{head} {}/\n\n{about}", server.url));
        let out = delete("goes", &server, "preview", command, &bodies.hash(command), &["--json"]);
        let preview = json_of(&out);
        assert_eq!(changes(&server), [""; 0]);
        done(&delete("goes", &server, "write", command, &bodies.hash(command), &[]));
        let url = changes(&server)[0].replace("DELETE ", &server.url);
        assert_eq!(preview["request"], json!({"method": "DELETE", "url": url}));
    }
}

/// Each text shows an image of its own and one that the others show too.
fn drawn() -> Bodies {
    Bodies {
        page: "<ac:image><ri:attachment ri:filename=\"page-0000000000000001.svg\" /></ac:image>\
               <ac:image><ri:attachment ri:filename=\"both-0000000000000003.png\" /></ac:image>",
        page_comment: "<ac:image><ri:attachment ri:filename=\"note-0000000000000002.svg\" /></ac:image>\
                       <ac:image><ri:attachment ri:filename=\"both-0000000000000003.png\" /></ac:image>",
        issue: json!("!page-0000000000000001.svg|width=30! !both-0000000000000003.png! !own.svg!"),
        issue_comment: "!note-0000000000000002.svg! !both-0000000000000003.png!",
        attached: &[
            ("1", "page-0000000000000001.svg"),
            ("2", "note-0000000000000002.svg"),
            ("3", "both-0000000000000003.png"),
            ("4", "그림-0000000000000004.png"),
            ("5", "own.svg"),
            ("6", "old-0000000000000006.drawio.svg"),
        ],
    }
}

#[test]
fn the_images_that_nothing_shows_any_more_are_named() {
    let (page, note) = ("page-0000000000000001.svg", "note-0000000000000002.svg");
    let commands = [
        (UPDATES[0], page),
        (UPDATES[1], note),
        (UPDATES[2], page),
        (UPDATES[3], note),
        (DELETES[1], note),
        (DELETES[3], note),
    ];
    for (command, name) in commands {
        for grade in GRADES {
            let server = drawn().serve();
            let call = |more: &[&str]| {
                let run = if command[1].starts_with("update") { update } else { delete };
                let more =
                    if command[1].starts_with("update") { [&["--allow-loss"], more].concat() } else { more.to_vec() };
                run("unshown", &server, grade, command, &drawn().hash(command), &more)
            };
            let out = call(&[]);
            done(&out);
            let line =
                format!("\nno longer shown, but still attached: {name}; delete-unused-images deletes such images\n");
            assert_eq!(out.stdout.matches(&line).count(), 1, "{}", out.stdout);
            assert_eq!(json_of(&call(&["--json"]))["unshown"], json!([name]));
        }
    }
    // Another text that is the same shows the image all the same.
    let (page, issue) =
        ("<ac:image><ri:attachment ri:filename=\"a-0000000000000001.svg\" /></ac:image>", "!a-0000000000000001.svg!");
    let same = || Bodies {
        page,
        page_comment: page,
        issue: json!(issue),
        issue_comment: issue,
        attached: &[("1", "a-0000000000000001.svg")],
    };
    for command in UPDATES {
        let out = update("unshown", &same().serve(), "write", command, &same().hash(command), &["--allow-loss"]);
        done(&out);
        assert!(!out.stdout.contains("no longer shown"), "{}", out.stdout);
    }
    // What is refused asks for no more than the text.
    let server = drawn().serve();
    failed(&update("unshown", &server, "write", UPDATES[0], &hash("Older"), &[]), 2, &["read it again"]);
    failed(&delete("unshown", &server, "write", DELETES[1], &hash("Older"), &[]), 2, &["read it again"]);
    assert_eq!(server.lines().len(), 2, "{:?}", server.lines());
    // Without an image in the old text there is nothing to ask for.
    let server = Bodies { attached: drawn().attached, ..plain() }.serve();
    let out = update("unshown", &server, "write", UPDATES[0], &plain().hash(UPDATES[0]), &[]);
    done(&out);
    assert!(!out.stdout.contains("no longer shown"), "{}", out.stdout);
    let lines = ["GET /rest/api/content/123?expand=body.storage%2Cversion%2Cspace", "GET /rest/api/user/current"];
    assert_eq!(server.lines()[..2], lines);
    assert_eq!(server.lines().len(), 3);
}

const UNUSED: [(&[&str], &str, &str); 2] = [
    (&["page", "delete-unused-images", "123"], "page 123 Notes", "/rest/api/content/att"),
    (&["issue", "delete-unused-images", "PROJ-1"], "issue PROJ-1 Login fails", "/rest/api/2/attachment/"),
];

/// Runs a command that takes no hash on a server that allows it to delete.
fn clean(name: &str, server: &Server, grade: &str, command: &[&str], more: &[&str]) -> Out {
    let config = lab(server).replace("[servers.lab]\n", "[servers.lab]\nallow_delete = true\n");
    run(name, &config, &[&[grade], command, more].concat())
}

#[test]
fn unused_images_are_deleted() {
    let names = "그림-0000000000000004.png\nold-0000000000000006.drawio.svg\n";
    for (command, named, path) in UNUSED {
        let server = drawn().serve();
        let out = clean("unused", &server, "preview", command, &[]);
        done(&out);
        let head = "Preview: nothing was changed. The same command with write sends this to server lab at";
        let effect = match command[0] {
            "page" => "They go to the trash of space DEV. Old versions of the page and other pages lose them too.",
            _ => "Nothing can bring them back.",
        };
        let expected = format!("{head} {}/\n\nDeletion of 2 unused images of {named}\n{effect}\n\n{names}", server.url);
        assert_eq!(out.stdout, expected);
        let out = clean("unused", &server, "preview", command, &["--json"]);
        let preview = json_of(&out);
        assert_eq!(changes(&server), [""; 0]);

        let out = clean("unused", &server, "write", command, &[]);
        done(&out);
        assert_eq!(out.stdout, format!("Deleted 2 unused images of {named} (server lab)\n{names}"));
        assert_eq!(changes(&server), ["4", "6"].map(|id| format!("DELETE {path}{id}")));
        let requests = ["4", "6"].map(|id| json!({"method": "DELETE", "url": format!("{}{path}{id}", server.url)}));
        let list: Vec<_> = names.lines().collect();
        assert_eq!(preview, json!({"server": "lab", "requests": requests, "images": list}));
        let out = clean("unused", &server, "write", command, &["--json"]);
        let written = json_of(&out);
        assert_eq!(written, json!({"server": "lab", "deleted": list}));
    }
}

#[test]
fn an_image_is_unused_only_if_no_text_has_it() {
    for (command, named, _) in UNUSED {
        let shown = "그림-0000000000000004.png old-0000000000000006.drawio.svg";
        let server = Server::by_line(move |line, _| {
            let reply = drawn().answer(line);
            // Another field of the issue, and the text of a comment on the page.
            let body = String::from_utf8(reply.body).expect("UTF-8");
            let body = body.replace("\"summary\":", &format!("\"environment\":\"{shown}\",\"summary\":"));
            Reply { body: body.replace("\"value\":\"", &format!("\"value\":\"{shown} ")).into(), ..reply }
        });
        for grade in GRADES {
            let out = clean("used", &server, grade, command, &[]);
            done(&out);
            assert_eq!(out.stdout, format!("No unused images of {named} (server lab)\n"));
        }
        assert_eq!(changes(&server), [""; 0]);
    }
    // Some of the comments are missing in the answer.
    let server = Server::by_line(|line, _| {
        let reply = drawn().answer(line);
        let body = String::from_utf8(reply.body).expect("UTF-8").replace("\"total\":1", "\"total\":2");
        Reply { body: body.into(), ..reply }
    });
    failed(&clean("used", &server, "write", UNUSED[1].0, &[]), 1, &["1 of 2 comments", "nothing was changed"]);
    assert_eq!(changes(&server), [""; 0]);
}

/// An issue comes with its first 20 work logs only.
#[test]
fn an_image_in_a_later_work_log_is_used() {
    let (command, named, _) = UNUSED[1];
    let server = |logs: Value| {
        Server::by_line(move |line, _| {
            if line.starts_with("GET /rest/api/2/issue/PROJ-1/worklog") {
                return status(200, logs.clone());
            }
            let reply = drawn().answer(line);
            let body = String::from_utf8(reply.body).expect("UTF-8");
            let few = "\"worklog\":{\"total\":21,\"worklogs\":[]},\"summary\":";
            Reply { body: body.replace("\"summary\":", few).into(), ..reply }
        })
    };
    let shown = json!({"comment": "!그림-0000000000000004.png! !old-0000000000000006.drawio.svg!"});
    let all = server(json!({"total": 1, "worklogs": [shown]}));
    let out = clean("logged", &all, "write", command, &[]);
    done(&out);
    assert_eq!(out.stdout, format!("No unused images of {named} (server lab)\n"));
    assert_eq!(changes(&all), [""; 0]);

    let some = server(json!({"total": 2, "worklogs": [shown]}));
    failed(&clean("logged", &some, "write", command, &[]), 1, &["1 of 2 work logs", "nothing was changed"]);
    assert_eq!(changes(&some), [""; 0]);
}

#[test]
fn nothing_is_asked_for_twice() {
    let body = file("once", format!("One\n\n{SVG}\n"));
    let issue = "GET /rest/api/2/issue/PROJ-1";
    let page = "GET /rest/api/content/123";
    let (comments, attached) = (&format!("{page}/child/comment"), &format!("{page}/child/attachment"));
    let update = |command: &'static [&'static str]| {
        let hash = drawn().hash(command);
        (command, vec!["--body-file".to_owned(), body.clone(), "--body-hash".to_owned(), hash])
    };
    let delete = |command: &'static [&'static str]| (command, vec!["--body-hash".to_owned(), drawn().hash(command)]);
    for ((command, more), expected) in [
        (update(UPDATES[0]), vec![page, comments, attached, attached]),
        (update(UPDATES[1]), vec!["GET /rest/api/content/778", comments, page, attached, attached]),
        (update(UPDATES[2]), vec![issue]),
        (update(UPDATES[3]), vec![issue]),
        (delete(DELETES[3]), vec![issue]),
        ((UNUSED[0].0, vec![]), vec![page, comments, attached]),
        ((UNUSED[1].0, vec![]), vec![issue]),
    ] {
        let server = drawn().serve();
        let more: Vec<_> = more.iter().map(String::as_str).collect();
        done(&clean("once", &server, "write", command, &[&more[..], &["--allow-loss"][..more.len() / 4]].concat()));
        let lines = server.lines();
        let paths =
            lines.iter().filter(|line| line.starts_with("GET ")).map(|line| line.split('?').next().expect("path"));
        let paths: Vec<_> =
            paths.filter(|path| !path.ends_with("/myself") && !path.ends_with("/user/current")).collect();
        assert_eq!(paths, expected, "{command:?}");
    }
}

#[test]
fn a_failure_names_the_images_that_are_left() {
    for (command, _, _) in UNUSED {
        for (reply, code, words) in [
            ((|| status(403, json!({}))) as fn() -> Reply, 4, "not deleted: old-0000000000000006.drawio.svg"),
            (|| status(0, json!(0)), 1, "old-0000000000000006.drawio.svg may have been deleted all the same"),
        ] {
            let server = Server::by_line(move |line, _| {
                if line.starts_with("DELETE ") && line.ends_with('6') { reply() } else { drawn().answer(line) }
            });
            let out = clean("left", &server, "write", command, &[]);
            failed(&out, code, &["deleted: 그림-0000000000000004.png", words]);
        }
    }
}

#[test]
fn a_deletion_that_may_have_worked_says_so() {
    for command in DELETES {
        for (reply, code, is_unsure) in ANSWERS {
            let server = plain().serve_but("DELETE ", reply);
            let out = delete("unsure-deletion", &server, "write", command, &plain().hash(command), &[]);
            failed(&out, code, &[]);
            assert_eq!(out.stderr.contains("may have been deleted all the same"), is_unsure, "{}", out.stderr);
            assert_eq!(out.stderr.contains("was not deleted"), !is_unsure, "{}", out.stderr);
            assert_eq!(changes(&server).len(), if code == 5 { 3 } else { 1 });
        }
    }
}

#[test]
fn a_command_takes_only_what_it_names() {
    let server = plain().serve();
    let old = plain();
    for (command, hash, reason) in [
        (&["page", "update", "778"][..], hash(old.page_comment), "778 is no page; its type is comment"),
        (&["page", "update-comment", "123", "123"], hash(old.page), "page 123 has no comment 123"),
        (&["page", "update-comment", "124", "778"], hash(old.page_comment), "page 124 has no comment 778"),
        (&["issue", "update-comment", "PROJ-1", "5"], hash(""), "404"),
    ] {
        for grade in GRADES {
            failed(&update("named", &server, grade, command, &hash, &[]), 4, &[reason]);
            let delete_it = command[1].replace("update", "delete");
            let command = [&[command[0], &delete_it], &command[2..]].concat();
            failed(&delete("named", &server, grade, &command, &hash, &[]), 4, &[reason]);
        }
    }
    assert_eq!(changes(&server), [""; 0]);
}

#[test]
fn a_read_only_server_shows_the_preview_of_an_update_only() {
    let server = plain().serve();
    let body = file("read-only", "New\n");
    let hash = plain().hash(&UPDATE_PAGE);
    let call = |grade| {
        let config = lab(&server).replace("[servers.lab]\n", "[servers.lab]\nread_only = true\n");
        run("read-only", &config, &[&[grade], &UPDATE_PAGE[..], &["--body-file", &body, "--body-hash", &hash]].concat())
    };
    failed(&call("write"), 2, &["read_only"]);
    done(&call("preview"));
    assert_eq!(changes(&server), [""; 0]);
}
