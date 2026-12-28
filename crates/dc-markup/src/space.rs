use quick_xml::Reader;
use quick_xml::escape::escape;
use quick_xml::events::Event;

/// The storage format of a page of `space` for a page of another space, and how many links it changes: a link to a page that
/// names no space means the one that it stands in, so it gets the key of `space`. All else stays as it is.
///
/// An error is a body that is not well-formed.
pub fn with_space_key(storage: &str, space: &str) -> Result<(String, usize), String> {
    let key = format!(" ri:space-key=\"{}\"", escape(space));
    // The reader does not count a mark of the byte order at the start.
    let text = storage.strip_prefix('\u{feff}').unwrap_or(storage);
    let mut reader = Reader::from_str(text);
    let (mut out, mut copied, mut count) = (storage[..storage.len() - text.len()].to_owned(), 0, 0);
    loop {
        let start = reader.buffer_position() as usize;
        let tag = match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(tag) | Event::Empty(tag) => tag,
            Event::Eof => break,
            _ => continue,
        };
        let has = |name| tag.try_get_attribute(name).map(|found| found.is_some()).map_err(|e| e.to_string());
        let name = tag.name();
        if ["ri:page", "ri:blog-post"].contains(&name.as_ref()) && has("ri:content-title")? && !has("ri:space-key")? {
            let end = start + "<".len() + name.as_ref().len();
            out += &text[copied..end];
            out += &key;
            (copied, count) = (end, count + 1);
        }
    }
    Ok((out + &text[copied..], count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn check(storage: &str, expected: &str, count: usize) {
        assert_eq!(with_space_key(storage, "DEV"), Ok((expected.to_owned(), count)));
    }

    #[test]
    fn a_link_that_names_no_space_gets_the_key() {
        check(
            "<p>&nbsp;글 <ac:link><ri:page ri:content-title=\"A &gt; b\" /></ac:link></p>",
            "<p>&nbsp;글 <ac:link><ri:page ri:space-key=\"DEV\" ri:content-title=\"A &gt; b\" /></ac:link></p>",
            1,
        );
        check(
            "<ri:blog-post\n ri:posting-day='2026/12/28' ri:content-title='x>y'></ri:blog-post>",
            "<ri:blog-post ri:space-key=\"DEV\"\n ri:posting-day='2026/12/28' ri:content-title='x>y'></ri:blog-post>",
            1,
        );
        // The page of an attachment, and that of a macro.
        let resource = "<ri:attachment ri:filename=\"a.png\"><ri:page ri:content-title=\"A\"/></ri:attachment>";
        let parameter =
            "<ac:parameter ac:name=\"\"><ac:link><ri:page ri:content-title=\"B\"/></ac:link></ac:parameter>";
        let storage = format!("\u{feff}{resource}{parameter}");
        check(&storage, &storage.replace("<ri:page ", "<ri:page ri:space-key=\"DEV\" "), 2);
    }

    #[test]
    fn all_else_stays() {
        for storage in [
            "",
            "text",
            "<ri:page ri:space-key=\"OPS\" ri:content-title=\"A\" />",
            "<ri:page ri:content-title=\"A\" ri:space-key=\"OPS\" />",
            // The page that has it.
            "<ac:link ac:anchor=\"top\" /><ri:attachment ri:filename=\"a.png\" /><ri:page />",
            "<ri:space ri:space-key=\"OPS\" /><ri:user ri:userkey=\"1\" /><ri:pages ri:content-title=\"A\" />",
            "<ac:plain-text-body><![CDATA[<ri:page ri:content-title=\"A\" />]]></ac:plain-text-body>",
            "<!-- <ri:page ri:content-title=\"A\" /> --><p>&lt;ri:page ri:content-title=\"A\" /&gt;</p>",
        ] {
            check(storage, storage, 0);
        }
    }

    #[test]
    fn a_key_cannot_end_its_attribute() {
        let (text, _) = with_space_key("<ri:page ri:content-title=\"A\"/>", "a\"<&").expect("storage format");
        assert_eq!(text, "<ri:page ri:space-key=\"a&quot;&lt;&amp;\" ri:content-title=\"A\"/>");
    }

    #[test]
    fn a_body_that_is_not_well_formed_is_an_error() {
        for storage in
            ["<p><ri:page ri:content-title=\"A\"/></b>", "<ri:page ri:content-title=\"A", "<ri:page a=1 a=1/>"]
        {
            assert!(with_space_key(storage, "DEV").is_err(), "{storage}");
        }
    }
}
