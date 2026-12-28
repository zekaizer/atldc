use std::collections::BTreeSet;

use quick_xml::escape::resolve_html5_entity;
use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};

/// The names of the attachments of its own page that a page in storage format refers to.
///
/// # Errors
///
/// If `storage` is not well-formed.
pub fn attached_names(storage: &str) -> Result<BTreeSet<String>, String> {
    let mut reader = Reader::from_str(storage);
    let mut names = BTreeSet::new();
    // The name in the last start tag, until its end or an element inside says whose it is.
    let mut open = None;
    loop {
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let tag = match &event {
            Event::Start(tag) | Event::Empty(tag) => tag,
            Event::End(_) => {
                names.extend(open.take());
                continue;
            }
            Event::Eof => return Ok(names),
            _ => continue,
        };
        // Another page is an element inside.
        open = None;
        if tag.name().as_ref() != "ri:attachment" {
            continue;
        }
        if let Some(name) = tag.try_get_attribute("ri:filename").map_err(|e| e.to_string())? {
            let name = name.normalized_value_with(XmlVersion::Implicit1_0, 1, resolve_html5_entity);
            let name = name.map_err(|e| e.to_string())?.into_owned();
            match event {
                Event::Start(_) => open = Some(name),
                _ => _ = names.insert(name),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(storage: &str, expected: &[&str]) {
        let names = attached_names(storage).expect("storage format");
        assert_eq!(names.iter().map(String::as_str).collect::<Vec<_>>(), expected, "{storage}");
    }

    #[test]
    fn each_name_is_there_once_and_as_the_page_has_it() {
        let file = |name: &str| format!("<ri:attachment ri:filename=\"{name}\" ri:version-at-save=\"1\" />");
        let (a, b) = (file("a &amp; b&#46;png"), file("ü &uuml; 글.pdf"));
        check(
            &format!("<ac:image>{a}</ac:image><ac:link>{b}</ac:link><ac:image>{a}</ac:image>"),
            &["a & b.png", "ü ü 글.pdf"],
        );
        let parameter =
            format!("<ac:structured-macro ac:name=\"viewpdf\"><ac:parameter ac:name=\"name\">{a}</ac:parameter>");
        check(&format!("\u{feff}{parameter}</ac:structured-macro>"), &["a & b.png"]);
        check(
            "<ri:attachment ri:filename=\"a\"></ri:attachment><ri:attachment ri:filename=\"b\">\n</ri:attachment>",
            &["a", "b"],
        );
    }

    #[test]
    fn all_else_is_no_attachment_of_the_page() {
        for other in ["<ri:page ri:content-title=\"B\" />", "<ri:page ri:content-title=\"B\"></ri:page>"] {
            let storage = format!("<ri:attachment ri:filename=\"a\">{other}</ri:attachment><p>x</p>");
            check(&storage, &[]);
            check(&format!("{storage}<ri:attachment ri:filename=\"b\"/>"), &["b"]);
        }
        check("", &[]);
        check("<ri:attachment /><ri:url ri:filename=\"a\" /><![CDATA[<ri:attachment ri:filename=\"a\" />]]>", &[]);
        check("<!-- <ri:attachment ri:filename=\"a\" /> -->&lt;ri:attachment ri:filename=\"a\" /&gt;", &[]);
    }

    #[test]
    fn a_body_that_is_not_well_formed_is_an_error() {
        for storage in ["<p>a</b>", "<ri:attachment ri:filename=\"a>", "<ri:attachment ri:filename=\"&nobody;\" />"] {
            assert!(attached_names(storage).is_err(), "{storage}");
        }
    }
}
