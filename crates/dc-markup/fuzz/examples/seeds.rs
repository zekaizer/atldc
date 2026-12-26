//! Writes the first inputs of the raw targets: the cases of the tests and, from a folder with answers of the REST API of
//! Confluence, the bodies of pages.
//!
//! `cargo run --example seeds -- [FOLDER]`

use std::fs;
use std::path::Path;

use serde_json::Value;

/// Markup of Jira, and pages, that once named a file of the one who reads them, or lost a part of a link.
const WIKI: &[&str] = &[
    "[^see \\[1\\]: b|https://x.y|![](d.svg)]",
    "[{{a\\]:b}}|https://x.y|![](d.svg)]",
    "x <foo a=\"> <img src='d.svg'>\">",
    "<foo a=\">\">\n<img src=\"d.svg\">",
    "[*{anchor:w}*|mailto:a@b.c|제목]",
    "^[1|#fn1|제목]^\n\n----\n# {anchor:fn1}a",
    "a{^}[1|#fn1]{^} [b[^1]|https://b.c]<img src=\"d.svg\">\n\n----\n# {anchor:fn1}c",
    "![`[http://[`](d.svg)]",
];
const PAGES: &[&str] = &[
    "<p><a href=\"https://x.y/![](x.svg)\">^see [1]: b</a></p>",
    "<p><a href=\"https://x.y/![](x.svg)\"><code>a]:b</code></a></p>",
    "<p>x &lt;foo a=\"&gt; &lt;img src='x.svg'&gt;\"&gt;</p>",
    "<p>&lt;foo a=\"&gt;\"&gt;<br />&lt;img src=\"x.svg\"&gt;</p>",
    "<p><ac:image ac:title=\"![](x.svg)\" ac:alt=\"a]: &lt;img src='x.svg'&gt;\"><ri:url ri:value=\"https://x.y/a.png\" /></ac:image></p>",
];

fn main() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read = |path: &Path| -> Value {
        let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let save = |target: &str, name: &str, text: &str| {
        let folder = root.join("corpus").join(target);
        fs::create_dir_all(&folder).expect("folder");
        fs::write(folder.join(name), text).expect("file");
    };
    let cases = read(&root.join("../tests/storage.json"));
    for case in cases.as_array().expect("cases") {
        let text = |key: &str| case[key].as_str().expect("text");
        save("write_raw", text("name"), text("markdown"));
        save("read_raw", text("name"), text("storage"));
        save("round_trip_raw", text("name"), text("markdown"));
        save("round_trip_raw", &format!("{}.storage", text("name")), text("storage"));
    }
    for (file, target) in [("wiki_read", "wiki_read_raw"), ("wiki", "wiki_write_raw")] {
        let cases = read(&root.join(format!("../tests/{file}.json")));
        for case in cases.as_array().expect("cases") {
            let text = |key: &str| case[key].as_str().expect("text");
            save(target, &format!("{file}-{}", text("name")), text(if file == "wiki" { "markdown" } else { "wiki" }));
            save("wiki_round_trip_raw", &format!("{file}-{}", text("name")), text("wiki"));
        }
    }
    for (i, wiki) in WIKI.iter().enumerate() {
        save("wiki_read_raw", &format!("found-{i}"), wiki);
        save("wiki_round_trip_raw", &format!("found-{i}"), wiki);
    }
    for (i, page) in PAGES.iter().enumerate() {
        save("read_raw", &format!("found-{i}"), page);
        save("round_trip_raw", &format!("found-{i}.storage"), page);
    }
    let Some(folder) = std::env::args().nth(1) else { return };
    for entry in fs::read_dir(folder).expect("folder").map(|entry| entry.expect("entry").path()) {
        let page = read(&entry);
        let name = entry.file_stem().and_then(|name| name.to_str()).expect("name");
        let body = page["body"]["storage"]["value"].as_str().expect("body");
        save("read_raw", name, body);
        save("round_trip_raw", name, body);
    }
}
