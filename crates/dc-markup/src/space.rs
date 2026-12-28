use quick_xml::Reader;
use quick_xml::escape::escape;
use quick_xml::events::Event;

/// What these parameters of these macros name with words that are no title: a place that the macro finds from the page that
/// it is on, or that of its space. With the key of a space, Confluence 9.2 takes such a word for a title.
const PLACES: [(&str, &str, &[&str]); 2] =
    [("pagetree", "root", &["@self", "@parent", "@home", "@none"]), ("children", "page", &["/"])];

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
    // The names of the macros around the place of the reader, and of the last parameter.
    let (mut macros, mut parameter) = (Vec::new(), String::new());
    loop {
        let start = reader.buffer_position() as usize;
        let event = reader.read_event().map_err(|e| e.to_string())?;
        let tag = match &event {
            Event::Start(tag) | Event::Empty(tag) => tag,
            Event::End(tag) if tag.name().as_ref() == "ac:structured-macro" => {
                macros.pop();
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let value = |name| {
            let found = tag.try_get_attribute(name).map_err(|e| e.to_string())?;
            Ok::<_, String>(found.map(|attribute| attribute.value.into_owned()))
        };
        let name = tag.name();
        match name.as_ref() {
            "ac:structured-macro" if matches!(event, Event::Start(_)) => {
                macros.push(value("ac:name")?.unwrap_or_default());
            }
            "ac:parameter" => parameter = value("ac:name")?.unwrap_or_default(),
            _ => {}
        }
        let is_place = |title: &str| {
            let is_here =
                |(name, of, _): &&(&str, &str, _)| macros.last().is_some_and(|it| it == name) && parameter == *of;
            PLACES.iter().find(is_here).is_some_and(|(.., titles)| titles.contains(&title))
        };
        if ["ri:page", "ri:blog-post"].contains(&name.as_ref())
            && value("ri:content-title")?.is_some_and(|title| !is_place(&title))
            && value("ri:space-key")?.is_none()
        {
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

    fn with_page(name: &str, parameter: &str, title: &str) -> String {
        format!(
            "<ac:structured-macro ac:name=\"{name}\"><ac:parameter ac:name=\"{parameter}\"><ac:link>\
             <ri:page ri:content-title=\"{title}\" /></ac:link></ac:parameter></ac:structured-macro>"
        )
    }

    /// Confluence 9.2 answers `DEV:@self` in another space with an error in place of the macro.
    #[test]
    fn a_place_that_a_macro_finds_from_its_page_stays() {
        for title in ["@self", "@parent", "@home", "@none"] {
            let tree = with_page("pagetree", "root", title);
            check(&tree, &tree, 0);
        }
        let children = with_page("children", "page", "/");
        check(&children, &children, 0);
        // Behind the body of a macro too, which can have others.
        let nested = format!(
            "<ac:structured-macro ac:name=\"pagetree\"><ac:rich-text-body>{children}</ac:rich-text-body>\
             <ac:parameter ac:name=\"root\"><ri:page ri:content-title=\"@self\" /></ac:parameter></ac:structured-macro>"
        );
        check(&nested, &nested, 0);
    }

    /// Confluence 9.2 takes each of these as the title of a page.
    #[test]
    fn elsewhere_such_a_place_is_a_title() {
        let link = "<ac:link><ri:page ri:content-title=\"@self\" /></ac:link>".to_owned();
        for storage in [
            with_page("include", "", "@self"),
            with_page("children", "page", "@self"),
            with_page("pagetree", "root", "/"),
            with_page("pagetree", "root", "Home"),
            with_page("pagetree", "x", "@self"),
            format!("{}{link}", with_page("panel", "x", "y").replace("ri:page ", "ri:page ri:space-key=\"OPS\" ")),
            link,
        ] {
            let expected =
                storage.replace("<ri:page ri:content-title", "<ri:page ri:space-key=\"DEV\" ri:content-title");
            check(&storage, &expected, 1);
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
