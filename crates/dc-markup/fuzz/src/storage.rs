//! Bodies in storage format from bytes, always well-formed.

use arbitrary::{Arbitrary, Result, Unstructured};

use crate::Choices;

/// What the writer can make.
pub struct Page(pub String);

/// What Confluence can store, also where it makes no sense.
pub struct Storage(pub String);

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::fmt::Debug for Storage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'a> Arbitrary<'a> for Page {
    fn arbitrary(bytes: &mut Unstructured<'a>) -> Result<Self> {
        let mut choices = Choices::new(bytes);
        choices.page_blocks(0, 5).map(Page)
    }
}

impl<'a> Arbitrary<'a> for Storage {
    fn arbitrary(bytes: &mut Unstructured<'a>) -> Result<Self> {
        let mut choices = Choices::new(bytes);
        choices.nodes(0, 6).map(Storage)
    }
}

/// Texts that look like Markdown or a part of it.
const TEXT: &[&str] = &[
    "a",
    " ",
    ".",
    ",",
    "1",
    "é",
    "“",
    "😀",
    "\u{301}",
    "\u{200b}",
    "*",
    "**",
    "***",
    "_",
    "__",
    "~",
    "~~",
    "~~~",
    "`",
    "``",
    "```",
    "[",
    "]",
    "(",
    ")",
    "](",
    "[a]",
    "(b)",
    "!",
    "![",
    "&lt;",
    "&gt;",
    "&lt;b&gt;",
    "&lt;/b&gt;",
    "&lt;br&gt;",
    "&lt;!--",
    "--&gt;",
    "&lt;a",
    "&lt;a ",
    "&lt;T&gt;",
    "&lt;/",
    "/&gt;",
    "&lt;?",
    "&lt;details&gt;",
    "&lt;svg&gt;",
    "&lt;/svg&gt;",
    "&lt;svg/&gt;",
    "&lt;svg:0:0:&gt;",
    "svg:0:0:",
    "&lt;img src=",
    "&lt;img src=\"b.svg\"&gt;",
    "&lt;img src='x.svg'&gt;",
    "![](x.svg)",
    "&lt;foo a=\"&gt; ",
    "&lt;foo a='&gt;",
    "\"&gt;",
    "a]:b",
    "^see [1]: b",
    "&lt;https://x.y/&gt;",
    "&lt;a@x.y&gt;",
    "&lt;x:y&gt;",
    "&amp;",
    "&amp;amp;",
    "&amp;#35;",
    "&amp;lt;",
    "amp;",
    ";",
    "\\",
    "\\\\",
    "|",
    "#",
    "# ",
    "##",
    "- ",
    "-",
    "---",
    "+ ",
    "+",
    "1. ",
    "01. ",
    "1)",
    "2. ",
    "=",
    "===",
    ":",
    "://",
    "//",
    ":-:",
    "|-|",
    "https",
    "http://",
    "https://x.y",
    "www.x.y",
    "www.",
    "ftp://x",
    "a@x.y",
    "@x.y",
    "@",
    "mailto:",
    "&gt; ",
    "[x] ",
    "[ ] ",
    "[x]",
    "[^1]",
    "[^1]: ",
    "^1]",
    "[!info]",
    "[!info] ",
    "[!a]",
    "[a]: https://x.y/",
    "[a]: ",
    "]: ",
    "{#b}",
    "{#",
    "}",
    "[macro a]",
    "\"",
    "'",
    "\n",
    "    ",
    "\t",
    "&nbsp;",
    "%",
    "$",
    "^",
    "/",
    "?",
];

const URLS: &[&str] = &[
    "https://x.y/",
    "https://x.y/a_b*c",
    "https://x.y/(a)",
    "https://x.y/?a=1&amp;b=2",
    "https://x.y/?a&amp;amp;b",
    "https://x.y/%20",
    "https://x.y/가",
    "http://x",
    "mailto:a@x.y",
    "file:///a",
    "ftp://x.y/[a]",
    "https://x.y/\\*",
    "https://x.y/&lt;a&gt;",
    "https://x.y/|",
    "https://x.y/.",
    "https://x.y/a)",
    "https://x.y/`",
    "https://x.y/[`](b.svg)",
    "https://x.y/&quot;a'",
    "https://x.y/*_~*",
    "https://x.y/![](x.png)",
    "https://x.y/&lt;img/src='x.svg'&gt;",
    "HTTPS://X.Y/",
];

const ODD_URLS: &[&str] = &[
    "",
    "#a",
    "#",
    "a",
    "../a.png",
    "//x.y",
    "/a b",
    "javascript:a",
    "https://x.y/a b",
    "https://x.y/a\nb",
    "https://x.y/&lt;img src='x.svg'&gt;",
    "x:",
    ":",
    "C:\\a",
    "file:///a.svg",
    "ftp://x.y/a.svg",
    "data:image/svg+xml,%3Csvg/%3E",
    "attachment:a",
    "https://",
];

const NAMES: &[&str] = &[
    "a.png",
    "a b.png",
    "a.svg",
    "가 (1).svg",
    "100%25.svg",
    "a#b?.svg",
    "&amp;amp;.svg",
    "a\\b.svg",
    " a.svg",
    "a|b.svg",
    "&lt;a&gt;",
    "a]b.svg",
    "&quot;.svg",
    "*a*.svg",
    "a/b.svg",
    ".svg",
    "a@x.y",
];

const FORMATS: &[&str] = &["strong", "em", "del", "u", "sub", "sup", "small"];

impl Choices<'_, '_> {
    fn text(&mut self) -> Result<String> {
        let mut text = String::new();
        for _ in 0..=self.some(4)? {
            match self.upto(3)? {
                0 => text.push(self.letter()?),
                1 => text += &format!(" {}", self.letter()?),
                _ => text += self.of(TEXT)?,
            }
        }
        Ok(text)
    }

    /// Text that is not empty and has no more than one space in a row, as in an attribute.
    fn value(&mut self) -> Result<String> {
        let text = self.text()?.replace('"', "&quot;").replace("&nbsp;", " ");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        Ok(if text.is_empty() { "a".to_owned() } else { text })
    }

    fn page_blocks(&mut self, depth: u8, most: u8) -> Result<String> {
        let mut text = String::new();
        for _ in 0..=self.some(most)? {
            text += &self.page_block(depth)?;
        }
        Ok(text)
    }

    fn page_block(&mut self, depth: u8) -> Result<String> {
        let kind = self.upto(if depth > 3 { 6 } else { 13 })?;
        Ok(match kind {
            0..=2 => format!("<p>{}</p>", self.page_line(0)?),
            3 => {
                let level = self.of(&["h1", "h2", "h6"])?;
                format!("<{level}>{}</{level}>", self.page_line(0)?)
            }
            4 => {
                let language = self.of(&["text", "c", "c++"])?;
                let mut code = self
                    .text()?
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&amp;", "&");
                if self.rarely(3)? {
                    code += "\n\n  x";
                }
                format!(
                    "<ac:structured-macro ac:name=\"code\"><ac:parameter ac:name=\"language\">{language}</ac:parameter><ac:plain-text-body><![CDATA[{}]]></ac:plain-text-body></ac:structured-macro>",
                    code.replace("]]>", "]]]]><![CDATA[>").replace("&nbsp;", " ")
                )
            }
            5 => "<hr />".to_owned(),
            6 => self.page_table()?,
            7 | 8 => {
                let tag = self.of(&["ul", "ol"])?;
                let has_paragraphs = self.rarely(2)?;
                let mut items = String::new();
                for _ in 0..=self.some(3)? {
                    items += &format!("<li>{}</li>", self.page_item(depth, has_paragraphs)?);
                }
                format!("<{tag}>{items}</{tag}>")
            }
            9 => {
                let has_paragraphs = self.rarely(2)?;
                let mut tasks = String::new();
                for _ in 0..=self.some(2)? {
                    let status = self.of(&["incomplete", "complete"])?;
                    tasks += &format!(
                        "<ac:task><ac:task-id>1</ac:task-id><ac:task-status>{status}</ac:task-status><ac:task-body>{}</ac:task-body></ac:task>",
                        self.page_item(depth, has_paragraphs)?
                    );
                }
                format!("<ac:task-list>{tasks}</ac:task-list>")
            }
            10 | 11 => format!("<blockquote>{}</blockquote>", self.page_blocks(depth + 1, 3)?),
            _ => {
                let name = self.of(&["info", "tip", "note", "warning", "panel", "expand"])?;
                let title = if self.rarely(2)? {
                    format!("<ac:parameter ac:name=\"title\">{}</ac:parameter>", self.value()?)
                } else {
                    String::new()
                };
                let body = self.page_blocks(depth + 1, 3)?;
                format!(
                    "<ac:structured-macro ac:name=\"{name}\">{title}<ac:rich-text-body>{body}</ac:rich-text-body></ac:structured-macro>"
                )
            }
        })
    }

    fn page_item(&mut self, depth: u8, has_paragraphs: bool) -> Result<String> {
        let line = self.page_line(0)?;
        let mut item = if has_paragraphs { format!("<p>{line}</p>") } else { line };
        for _ in 0..self.some(2)? {
            item += &loop {
                let block = self.page_block(depth + 1)?;
                if has_paragraphs || !block.starts_with("<p>") {
                    break block;
                }
                if self.bytes.is_empty() {
                    break String::new();
                }
            };
        }
        Ok(item)
    }

    fn page_table(&mut self) -> Result<String> {
        let mut columns = Vec::new();
        for _ in 0..=self.upto(2)? {
            let style = self.of(&[
                "",
                " style=\"text-align: left;\"",
                " style=\"text-align: center;\"",
                " style=\"text-align: right;\"",
            ])?;
            columns.push(style);
        }
        let mut row = |tag: &str| {
            let mut row = String::from("<tr>");
            for style in &columns {
                let cell = if self.rarely(5)? { String::new() } else { self.page_line(1)? };
                row += &format!("<{tag}{style}>{cell}</{tag}>");
            }
            Ok(row + "</tr>")
        };
        // A row without text is no header.
        let header = format!("<thead>{}</thead>", row("th")?);
        let has_header = header.chars().any(crate::shown::is_letter);
        let mut rows = row("td")?;
        if !self.bytes.is_empty() {
            rows += &self.of(&["", "a"])?.replace('a', "");
        }
        Ok(format!("<table>{}<tbody>{rows}</tbody></table>", if has_header { &header } else { "" }))
    }

    /// Starts with a letter, so that no block is empty.
    fn page_line(&mut self, depth: u8) -> Result<String> {
        let mut line = if self.rarely(3)? { self.letter()?.to_string() } else { self.page_piece(depth, false)? };
        for _ in 0..self.some(4)? {
            line += &self.page_piece(depth, false)?;
        }
        if !line.chars().any(crate::shown::is_letter) {
            line.push(self.letter()?);
        }
        Ok(line)
    }

    fn page_piece(&mut self, depth: u8, in_link: bool) -> Result<String> {
        let kind = self.upto(if depth > 3 { 6 } else { 13 })?;
        Ok(match kind {
            0..=3 => self.text()?,
            4 => self.letter()?.to_string(),
            5 => "<br />".to_owned(),
            6 => format!("<code>{}</code>", self.value()?),
            7..=10 => {
                let tag = self.of(FORMATS)?;
                let mut line = String::new();
                for _ in 0..=self.some(2)? {
                    line += &self.page_piece(depth + 1, in_link)?;
                }
                format!("<{tag}>{line}</{tag}>")
            }
            11 if in_link => self.text()?,
            11 => {
                let url = self.of(URLS)?;
                let shown = if self.rarely(3)? {
                    url.to_owned()
                } else {
                    self.page_piece(depth + 1, true)? + &self.letter()?.to_string()
                };
                match self.upto(2)? {
                    0 | 1 => format!("<a href=\"{url}\">{shown}</a>"),
                    _ => format!(
                        "<ac:link><ri:attachment ri:filename=\"{}\" /><ac:link-body>{shown}</ac:link-body></ac:link>",
                        self.of(NAMES)?
                    ),
                }
            }
            12 => {
                let alt = if self.rarely(2)? { format!(" ac:alt=\"{}\"", self.value()?) } else { String::new() };
                let title = if self.rarely(3)? { format!(" ac:title=\"{}\"", self.value()?) } else { String::new() };
                let width = self.of(&["", " ac:width=\"300\""])?;
                let source = if self.rarely(2)? {
                    format!(
                        "<ri:url ri:value=\"{}\" />",
                        self.of(&["https://x.y/a.png", "http://x.y/(a)?b&amp;c", "https://x.y/|"])?
                    )
                } else {
                    format!("<ri:attachment ri:filename=\"{}\" />", self.of(NAMES)?)
                };
                format!("<ac:image{alt}{title}{width}>{source}</ac:image>")
            }
            _ => "\n".to_owned(),
        })
    }

    fn nodes(&mut self, depth: u8, most: u8) -> Result<String> {
        let mut text = self.node(depth)?;
        for _ in 0..self.some(most)? {
            text += &self.node(depth)?;
        }
        Ok(text)
    }

    fn node(&mut self, depth: u8) -> Result<String> {
        let kind = self.upto(if depth > 6 { 4 } else { 31 })?;
        Ok(match kind {
            0 | 1 => self.text()?,
            2 => self.letter()?.to_string(),
            3 => self
                .of(&["<br />", "<hr />", "<br/>", "<p></p>", "<p />", "<td/>", "<ul></ul>", "<!-- a -->", "<wbr/>"])?
                .to_owned(),
            4 => self.leaf()?,
            5..=8 => {
                let tag = self.of(&[
                    "strong",
                    "em",
                    "del",
                    "u",
                    "sub",
                    "sup",
                    "small",
                    "code",
                    "b",
                    "i",
                    "s",
                    "strike",
                    "ins",
                    "kbd",
                    "samp",
                    "tt",
                    "span",
                    "font",
                    "big",
                    "mark",
                    "abbr",
                    "q",
                    "span style=\"text-decoration: line-through;\"",
                    "span style=\"background-color:var(--ds-background-accent-yellow-subtlest,#FFF7D6);\"",
                    "span style=\"color: red; text-decoration: underline line-through\"",
                    "p style=\"text-decoration: underline;\"",
                    "del style=\"text-decoration: line-through;\"",
                ])?;
                let name = tag.split(' ').next().unwrap_or(tag);
                format!("<{tag}>{}</{name}>", self.nodes(depth + 1, 3)?)
            }
            9..=12 => format!("<p>{}</p>", self.nodes(depth + 1, 3)?),
            13 | 14 => {
                let tag = self.of(&[
                    "div",
                    "blockquote",
                    "center",
                    "h1",
                    "h2",
                    "h3",
                    "pre",
                    "ul",
                    "li",
                    "dl",
                    "dt",
                    "dd",
                    "table",
                    "td",
                    "tr",
                    "tbody",
                    "caption",
                    "section",
                    "ac:layout",
                    "ac:layout-section",
                    "ac:layout-cell",
                    "ac:rich-text-body",
                    "ac:task-body",
                    "ac:link-body",
                    "ac:new-thing",
                    "time",
                    "ac:inline-comment-marker",
                    "ac:placeholder",
                    "style",
                ])?;
                let attributes = self.of(&[
                    "",
                    " style=\"text-align: center;\"",
                    " style=\"color: red;\"",
                    " class=\"a\"",
                    " align=\"right\"",
                ])?;
                format!("<{tag}{attributes}>{}</{tag}>", self.nodes(depth + 1, 3)?)
            }
            15..=18 => {
                let tag = self.of(&["ul", "ol", "ol start=\"3\"", "ol start=\"99999999999\"", "ol start=\"0\""])?;
                let mut items = String::new();
                for _ in 0..=self.some(3)? {
                    items += &if self.rarely(8)? {
                        self.node(depth + 1)?
                    } else {
                        format!("<li>{}</li>", self.nodes(depth + 1, 2)?)
                    };
                }
                format!("<{tag}>{items}</{}>", &tag[..2])
            }
            19 | 20 => {
                let mut tasks = String::new();
                for _ in 0..=self.some(2)? {
                    let status = self.of(&["incomplete", "complete", " complete ", ""])?;
                    let body = self.nodes(depth + 1, 2)?;
                    tasks += &format!(
                        "<ac:task><ac:task-status>{status}</ac:task-status><ac:task-body>{body}</ac:task-body></ac:task>"
                    );
                }
                format!("<ac:task-list>{tasks}</ac:task-list>")
            }
            21 | 22 => self.any_table(depth)?,
            23 => {
                let url = self.of(&[URLS, ODD_URLS].concat())?;
                format!("<a href=\"{url}\">{}</a>", self.nodes(depth + 1, 2)?)
            }
            24 => {
                let anchor = self.of(&[
                    "",
                    " ac:anchor=\"a\"",
                    " ac:anchor=\"fn-1\"",
                    " ac:anchor=\"fnref-1\"",
                    " ac:anchor=\"\"",
                ])?;
                let body = match self.upto(3)? {
                    0 => String::new(),
                    1 => format!("<ac:plain-text-link-body><![CDATA[{}]]></ac:plain-text-link-body>", self.letter()?),
                    _ => format!("<ac:link-body>{}</ac:link-body>", self.nodes(depth + 1, 2)?),
                };
                format!("<ac:link{anchor}>{}{body}</ac:link>", self.resource()?)
            }
            25 => format!("<blockquote>{}</blockquote>", self.nodes(depth + 1, 3)?),
            26 => {
                let tag = self.of(&["h1", "h2", "h6"])?;
                format!("<{tag}>{}</{tag}>", self.nodes(depth + 1, 2)?)
            }
            27 => {
                let caption = format!("<ac:caption>{}</ac:caption>", self.nodes(depth + 1, 1)?);
                format!("<ac:image ac:alt=\"{}\">{}{caption}</ac:image>", self.value()?, self.resource()?)
            }
            28 => self.notes(depth)?,
            _ => self.macros(depth)?,
        })
    }

    fn leaf(&mut self) -> Result<String> {
        Ok(match self.upto(6)? {
            0 => format!("<ac:image ac:alt=\"{}\">{}</ac:image>", self.value()?, self.resource()?),
            1 => format!(
                "<img src=\"{}\" width=\"{}\"/>",
                self.of(&[URLS, ODD_URLS].concat())?,
                self.of(&["1", "50%", "0", "2.5px"])?
            ),
            2 => format!(
                "<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">{}</ac:parameter></ac:structured-macro>",
                self.of(&["a", "b", "fn-1", "fnref-1", "", "a}b", " a "])?
            ),
            3 => "<ac:emoticon ac:name=\"tick\" />".to_owned(),
            4 => "<time datetime=\"2026-12-25\" />".to_owned(),
            5 => format!("<![CDATA[{}<b>]]>", self.letter()?),
            _ => format!("<ac:link ac:anchor=\"{}\" />", self.of(&["a", "b", "a b", "", "fn-1", "a}b", "&lt;"])?),
        })
    }

    fn resource(&mut self) -> Result<String> {
        Ok(match self.upto(6)? {
            0 => String::new(),
            1 => format!("<ri:url ri:value=\"{}\" />", self.of(&[URLS, ODD_URLS].concat())?),
            2 | 3 => format!("<ri:attachment ri:filename=\"{}\" />", self.of(NAMES)?),
            4 => "<ri:page ri:content-title=\"a &amp; b/c\" />".to_owned(),
            5 => "<ri:attachment ri:filename=\"a.svg\"><ri:page ri:space-key=\"X\" ri:content-title=\"a\" /></ri:attachment>".to_owned(),
            _ => self
                .of(&[
                    "<ri:user ri:username=\"*a*\" />",
                    "<ri:user ri:username=\"a_b c\" />",
                    "<ri:user ri:userkey=\"2c\" />",
                    "<ri:space ri:space-key=\"X\" />",
                    "<ri:shortcut ri:key=\"a\" />",
                ])?
                .to_owned(),
        })
    }

    fn any_table(&mut self, depth: u8) -> Result<String> {
        let mut rows = String::new();
        for _ in 0..=self.some(3)? {
            let mut row = String::new();
            for _ in 0..=self.some(3)? {
                let tag = self.of(&["td", "th"])?;
                let attributes = self.of(&[
                    "",
                    "",
                    "",
                    " colspan=\"2\"",
                    " rowspan=\"2\"",
                    " rowspan=\"0\"",
                    " colspan=\"99999\"",
                    " rowspan=\"99999\"",
                    " style=\"text-align: right;\"",
                    " align=\"center\"",
                ])?;
                row += &format!("<{tag}{attributes}>{}</{tag}>", self.nodes(depth + 1, 2)?);
            }
            rows += &format!("<tr>{row}</tr>");
        }
        let (start, end) = self.of(&[
            ("<tbody>", "</tbody>"),
            ("<thead>", "</thead>"),
            ("", ""),
            ("<colgroup><col/></colgroup><tbody>", "</tbody>"),
        ])?;
        Ok(format!("<table>{start}{rows}{end}</table>"))
    }

    fn macros(&mut self, depth: u8) -> Result<String> {
        let name = self.of(&[
            "info",
            "code",
            "expand",
            "expand",
            "panel",
            "noformat",
            "status",
            "toc",
            "excerpt",
            "html",
            "anchor",
            "",
            "a]b",
            "view-file",
        ])?;
        let title = match self.upto(5)? {
            0 | 1 => String::new(),
            4 => format!(
                "<ac:parameter ac:name=\"a\">{}</ac:parameter><ac:parameter ac:name=\"b\">{}</ac:parameter>",
                self.of(&["", "1", "b, c", "b, c=d", "[b]", "b]", " b", "b ", "b|c", "\\", "`", "&lt;b&gt;", "*b*"])?,
                self.letter()?
            ),
            5 => format!("<ac:parameter ac:name=\"b\">{}</ac:parameter>", self.letter()?),
            2 => format!("<ac:parameter ac:name=\"title\">{}</ac:parameter>", self.text()?),
            _ => format!(
                "<ac:parameter ac:name=\"{}\">{}{}</ac:parameter>",
                self.of(&["", "title", "language", "a"])?,
                self.resource()?,
                self.nodes(depth + 1, 1)?
            ),
        };
        let body = match self.upto(3)? {
            0 | 1 => format!("<ac:rich-text-body>{}</ac:rich-text-body>", self.nodes(depth + 1, 3)?),
            2 => {
                let code = self.of(&["", "a\n\nb", "```", "\n\n", "|", "\\|"])?;
                format!("<ac:plain-text-body><![CDATA[{}{code}]]></ac:plain-text-body>", self.letter()?)
            }
            _ => String::new(),
        };
        // A macro has the body that it knows.
        let body = match name {
            "code" | "noformat" | "html" if body.starts_with("<ac:rich") => String::new(),
            "info" | "expand" | "panel" | "excerpt" if body.starts_with("<ac:plain") => String::new(),
            "status" | "toc" | "anchor" => String::new(),
            _ => body,
        };
        let title = if name == "anchor" { "<ac:parameter ac:name=\"\">b</ac:parameter>".to_owned() } else { title };
        Ok(format!("<ac:structured-macro ac:name=\"{name}\">{title}{body}</ac:structured-macro>"))
    }

    /// The footnotes of the writer, whole or in part.
    fn notes(&mut self, depth: u8) -> Result<String> {
        if depth > 0 || std::mem::replace(&mut self.has_notes, true) {
            return self.leaf();
        }
        let reference = "<ac:link ac:anchor=\"fn-1\"><ac:link-body><sup>[1]</sup></ac:link-body></ac:link>";
        let place = "<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">fnref-1</ac:parameter></ac:structured-macro>";
        let anchor = "<ac:structured-macro ac:name=\"anchor\"><ac:parameter ac:name=\"\">fn-1</ac:parameter></ac:structured-macro>";
        let back = "<ac:link ac:anchor=\"fnref-1\"><ac:link-body>↩</ac:link-body></ac:link>";
        let (place, back) = self.of(&[(place, back), (place, ""), ("", back)])?;
        let text = self.page_line(0)?;
        Ok(format!(
            "<p>{}{place}{reference}{}</p><hr /><ol><li><p>{anchor}{text} {back}</p></li></ol>",
            self.text()?,
            self.text()?
        ))
    }
}
