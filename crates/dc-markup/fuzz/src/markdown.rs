//! Markdown from bytes: blocks in each other, with pieces that fit nowhere.

use arbitrary::{Arbitrary, Result, Unstructured};

use crate::Choices;

pub struct Markdown(pub String);

impl std::fmt::Debug for Markdown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'a> Arbitrary<'a> for Markdown {
    fn arbitrary(bytes: &mut Unstructured<'a>) -> Result<Self> {
        let mut choices = Choices::new(bytes);
        choices.blocks(0, 6).map(Markdown)
    }
}

const NOISE: &[&str] = &[
    "a",
    " ",
    "\n",
    "\n\n",
    "  ",
    "    ",
    "\t",
    "  \n",
    "\\\n",
    "\r\n",
    "1",
    ".",
    ",",
    "-",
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
    "![",
    "![[",
    "]]",
    "[^",
    "[^1]",
    "[^1]: ",
    "[~",
    "[~a]",
    "[~a_b c]",
    "[~a [b]]",
    "[~a&b]",
    "[macro toc a=",
    "[~a](b (c) d)",
    "[~a](b)",
    "[~a](#a",
    "[~a](https://x.y/",
    "[macro toc]( <",
    "[a [~a]](https://x.y/)",
    "]: ",
    ":",
    "!",
    "|",
    "\n|-|\n",
    "\n|:-:|--:|\n",
    "\\|",
    "\\",
    "\\\\",
    "&",
    "&amp;",
    "&lt;",
    "&#42;",
    "&#8;",
    "&#0;",
    "&#10;",
    "&nbsp;",
    "&nosuch;",
    "\u{1b}",
    "\0",
    "\u{feff}",
    "\u{301}",
    "\u{200b}",
    "\u{3000}",
    "😀",
    "“",
    "<",
    ">",
    "/>",
    "\">",
    "\"",
    "'",
    "=",
    "# ",
    "#",
    "- ",
    "+ ",
    "1. ",
    "01. ",
    "2) ",
    "- [ ] ",
    "- [x] ",
    "> ",
    ">",
    "---",
    "===",
    "***\n",
    "> [!info] ",
    "> [!expand]- ",
    "[!note]",
    "> [!other|x]+ ",
    "https://x.y/",
    "http://",
    "www.x.y",
    "a@x.y",
    "mailto:a@x.y",
    "<https://x.y/>",
    "<a@x.y>",
    "<x:y>",
    "(#",
    "{#",
    "}",
    "{#a}",
    "[a](#a)",
    "[macro toc]",
    "[macro ",
    "[macro a: b=1]",
    "[macro a: b=1, c=d e]",
    "[macro a: b=[c], d, e=*f*|g]",
    "[macro a: b=\\\"c\\[d\\]\\\\.e\\|f]",
    "[macro a: b=c\\]",
    "[a [macro b]](https://x.y/)",
    "<b>",
    "</b>",
    "<i>",
    "</i>",
    "<code>",
    "</code>",
    "<sub>",
    "</sub>",
    "<kbd>",
    "<div>",
    "</div>",
    "<p>",
    "</p>",
    "<details>",
    "</details>",
    "<summary>",
    "</summary>",
    "<br>",
    "<br/>",
    "<hr>",
    "<table>",
    "<td>",
    "</td>",
    "<!--",
    "-->",
    "<!-->",
    "<!",
    "<?",
    "?>",
    "<![CDATA[",
    "]]>",
    "<script>",
    "</script>",
    "<style>",
    "</style>",
    "<img src=\"",
    "<img src='a.svg'>",
    "<img>",
    "<a href=\"",
    "<a name=x>",
    "</a>",
    "<svg>",
    "</svg>",
    "<svg/>",
    "<svg:0:>",
    "svg:0:0:",
    "svg&#58;0:0:",
    "<svg width='3'/>",
    "<svg",
    "<title>",
    "</title>",
    "<g>",
    "</g>",
    "![](a.svg)",
    "![](broken.svg)",
    "![](none.png)",
    "data:image/svg+xml,%3Csvg/%3E",
    "attachment:a.png",
    "attachment:",
    "|3",
    "|3x4",
    "%20",
    "[a]: https://x.y/\n",
    "[a]: b\n",
    "[a]",
    "[a][]",
];

const URLS: &[&str] = &[
    "https://x.y/",
    "https://x.y/(a)",
    "<https://x.y/a b>",
    "http://x.y/?a=1&b=2",
    "mailto:a@x.y",
    "#a",
    "#",
    "",
    "a.md",
    "javascript:a",
    "attachment:a.png",
    "<attachment:a b.svg>",
    "a.svg",
    "b/a.png",
    "none.svg",
    "broken.svg",
    "C:\\a.png",
    "data:image/svg+xml,%3Csvg/%3E",
    "data:image/svg+xml;base64,PHN2Zy8+",
    "data:image/png;base64,AA",
    "https://x.y/a.svg",
    "ftp://x.y",
    "file:///a",
    "HTTPS://X.Y",
    "<svg:0:0:>",
];

const SVG: &[&str] = &[
    "<g>",
    "</g>",
    "<g/>",
    "\n",
    "\n\n",
    "    ",
    "\t",
    "> ",
    "- ",
    "`",
    "|",
    "\\|",
    "\\",
    "<!--",
    "-->",
    "<![CDATA[",
    "]]>",
    "&amp;",
    "&nbsp;",
    "&",
    "&a;",
    "<title>",
    "</title>",
    "<title/>",
    "<style>",
    "</style>",
    "@import",
    "url(a)",
    "<svg>",
    "</svg>",
    "<svg/>",
    "<a xlink:href='b'/>",
    "<a xmlns:xlink='c' xlink:href='#d'/>",
    "<b:c/>",
    "<foreignObject>",
    "</foreignObject>",
    "<div>",
    "</div>",
    "<?a?>",
    "<?xml?>",
    "<!DOCTYPE svg [<!ENTITY a 'b'>]>",
    "\u{feff}",
    "\u{1b}",
    "<",
    ">",
    "'",
    "\"",
    "=",
    "*",
    "[",
    "](",
    "\n|-|\n",
];

impl Choices<'_, '_> {
    fn blocks(&mut self, depth: u8, most: u8) -> Result<String> {
        let mut text = self.block(depth)?;
        for _ in 0..self.some(most)? {
            text += self.of(&["\n\n", "\n\n", "\n\n", "\n", "", "\n\n\n"])?;
            text += &self.block(depth)?;
        }
        Ok(text)
    }

    fn block(&mut self, depth: u8) -> Result<String> {
        let kind = self.upto(if depth > 4 { 9 } else { 19 })?;
        Ok(match kind {
            0 | 1 => self.line(0)?,
            2 => self.noise()?,
            3 => format!("{} {}", self.of(&["#", "##", "######"])?, self.line(0)?),
            4 => format!("{}\n{}", self.line(0)?, self.of(&["===", "---", "="])?),
            5 => self.of(&["---", "***", "- - -", "___"])?.to_owned(),
            6 => {
                let fence = self.of(&["```", "~~~", "````"])?;
                let language = self.of(&["", "c", "c, x=1", "c x", "a`b", "a\\b", "&amp;", "{.c}", " "])?;
                format!("{fence}{language}\n{}\n{fence}", self.noise()?)
            }
            7 => indented(&self.noise()?, "    ", "    "),
            8 => format!("[{}]: {}{}", self.label()?, self.of(URLS)?, self.of(&["", " \"t\"", " 't'", " (t)", " t"])?),
            9 => self.svg()?,
            10..=12 => self.list(depth)?,
            13 => indented(&self.blocks(depth + 1, 3)?, "> ", self.of(&["> ", ">", ""])?),
            14 | 15 => {
                let kind = self.of(&[
                    "info",
                    "tip",
                    "note",
                    "warning",
                    "panel",
                    "expand",
                    "important",
                    "CAUTION",
                    "other",
                    "",
                    "a b",
                    "info|x",
                    "info] [",
                ])?;
                let title = if self.rarely(2)? { self.line(1)? } else { String::new() };
                let body = format!(
                    "[!{kind}]{}{title}\n{}",
                    self.of(&[" ", "", "- ", "+ ", "-"])?,
                    self.blocks(depth + 1, 3)?
                );
                indented(&body, "> ", "> ")
            }
            16 => self.table()?,
            17 => {
                let start = format!("[^{}]: ", self.of(&["1", "a", "b"])?);
                indented(&self.blocks(depth + 1, 2)?, &start, "    ")
            }
            18 => {
                let (start, end) = self.of(&[
                    ("<details><summary>", "</summary>"),
                    ("<details>\n<summary>", "</summary>\n"),
                    ("<details open>", ""),
                    ("<details>", ""),
                ])?;
                let gap = self.of(&["\n\n", "\n", ""])?;
                format!("{start}{}{end}{gap}{}{gap}</details>", self.line(1)?, self.blocks(depth + 1, 2)?)
            }
            _ => {
                let (start, end) = self.of(&[
                    ("<div>", "</div>"),
                    ("<b>", "</b>"),
                    ("<!--", "-->"),
                    ("<table><tr><td>", "</td></tr></table>"),
                    ("<pre>", "</pre>"),
                    ("<script>", "</script>"),
                    ("<h1 class=\"a\">", "</h1>"),
                    ("<ul><li>", "</li></ul>"),
                    ("<code>", "</code>"),
                ])?;
                let gap = self.of(&["\n\n", "\n", ""])?;
                format!("{start}{gap}{}{gap}{end}", self.blocks(depth + 1, 2)?)
            }
        })
    }

    fn list(&mut self, depth: u8) -> Result<String> {
        let sign = self.of(&["-", "*", "+", "1.", "1)", "3."])?;
        let gap = self.of(&["\n", "\n\n"])?;
        let mut items = Vec::new();
        for _ in 0..=self.some(3)? {
            let start = format!("{sign} {}", self.of(&["", "", "", "[ ] ", "[x] ", "[X]", "    "])?);
            let body = if self.rarely(6)? { String::new() } else { self.blocks(depth + 1, 2)? };
            items.push(indented(&body, &start, &" ".repeat(sign.len() + 1)));
        }
        Ok(items.join(gap))
    }

    fn table(&mut self) -> Result<String> {
        let columns = 1 + self.upto(2)?;
        let mut lines = vec![self.row(columns)?];
        let mut line = String::from("|");
        for _ in 0..columns {
            line += self.of(&["---|", ":--|", ":-:|", "--:|", "-|"])?;
        }
        lines.push(line);
        for _ in 0..self.some(3)? {
            let columns = self.of(&[columns, columns, columns, columns + 1, 1])?;
            lines.push(self.row(columns)?);
        }
        Ok(lines.join("\n"))
    }

    fn row(&mut self, columns: u8) -> Result<String> {
        let mut line = self.of(&["| ", "|", ""])?.to_owned();
        for i in 0..columns {
            let cell = match self.upto(7)? {
                0..=3 => self.line(1)?.replace('\n', " "),
                4 => String::new(),
                5 => self.svg()?,
                6 => format!("{}\\", self.letter()?),
                _ => format!("{}\\\\", self.letter()?),
            };
            line += &cell;
            if i + 1 < columns {
                line += self.of(&[" | ", "|"])?;
            }
        }
        Ok(line + self.of(&[" |", "|", "", " | "])?)
    }

    fn noise(&mut self) -> Result<String> {
        let mut text = String::new();
        for _ in 0..=self.some(9)? {
            if self.rarely(4)? {
                text.push(self.letter()?);
            } else {
                text += self.of(NOISE)?;
            }
        }
        Ok(text)
    }

    fn label(&mut self) -> Result<&'static str> {
        self.of(&["a", "b", "^1", "x y", "A", "!info", "INFO", " ", "", "a]b", "a\\]b"])
    }

    fn line(&mut self, depth: u8) -> Result<String> {
        let mut text = self.piece(depth)?;
        for _ in 0..self.some(if depth == 0 { 6 } else { 3 })? {
            text += &self.piece(depth)?;
        }
        Ok(text)
    }

    fn piece(&mut self, depth: u8) -> Result<String> {
        let kind = self.upto(if depth > 3 { 9 } else { 19 })?;
        Ok(match kind {
            0 | 1 => self.letter()?.to_string(),
            2 => format!(" {} ", self.letter()?),
            3 => " ".to_owned(),
            4 => format!("a{}b", self.letter()?),
            5 | 6 => self.of(NOISE)?.to_owned(),
            7 => format!("[^{}]", self.of(&["1", "a", "b", "c"])?),
            8 => {
                let ticks = self.of(&["`", "``", "` "])?;
                format!("{ticks}{}{}{ticks}", self.of(&["", "a", "|", "\\", "<b>", "&amp;", "`"])?, self.letter()?)
            }
            9 => self.of(&["\n", "  \n", "<br>\n", "\\\n"])?.to_owned(),
            10 | 11 => {
                let mark = self.of(&["*", "**", "_", "__", "~~", "~", "***"])?;
                format!("{mark}{}{mark}", self.line(depth + 1)?)
            }
            12 | 13 => {
                let (start, end) = self.of(&[
                    ("<b>", "</b>"),
                    ("<i>", "</i>"),
                    ("<u>", "</u>"),
                    ("<del>", "</del>"),
                    ("<sub>", "</sub>"),
                    ("<sup>", "</sup>"),
                    ("<small>", "</small>"),
                    ("<mark>", "</mark>"),
                    ("<code>", "</code>"),
                    ("<kbd>", "</kbd>"),
                    ("<span style=\"a\">", "</span>"),
                    ("<a href=\"https://x.y/\">", "</a>"),
                    ("<div>", "</div>"),
                    ("<B>", "</b>"),
                    ("<strong class='a'>", "</strong>"),
                    ("<T>", "</T>"),
                    ("<!-- ", " -->"),
                ])?;
                format!("{start}{}{end}", self.line(depth + 1)?)
            }
            14 | 15 => format!(
                "[{}]({}{})",
                self.line(depth + 1)?,
                self.of(URLS)?,
                self.of(&["", " \"t\"", " 't'", " (t)", " \"a\nb\""])?
            ),
            16 => {
                let size = self.of(&["", "|3", "|3x4", "|", "3"])?;
                format!("![{}{size}]({}{})", self.line(depth + 1)?, self.of(URLS)?, self.of(&["", " \"t\""])?)
            }
            17 => {
                let extra = self.of(&[
                    "",
                    " alt=\"b\"",
                    " alt='b|3' title=\"&lt;t&gt;\"",
                    " width=\"9\"",
                    " width=9px height=3",
                    " a",
                ])?;
                format!("<img src=\"{}\"{extra}>", self.of(URLS)?)
            }
            18 => format!("[{}][{}]", self.line(depth + 1)?, self.label()?),
            _ => self.svg()?,
        })
    }

    fn svg(&mut self) -> Result<String> {
        let start = self.of(&[
            "<svg>",
            "<svg width='3'>",
            "<svg viewBox=\"0 0 9 9\">",
            "<svg xmlns=\"http://www.w3.org/2000/svg\">",
            "<svg a='>'\nb='\"'>",
            "<svg xmlns:a='b' a:c='d'>",
            "<svg\n>",
        ])?;
        let mut text = start.to_owned();
        for _ in 0..self.some(4)? {
            match self.upto(3)? {
                0 => text += self.of(SVG)?,
                1 => text += &format!("<text>{}</text>", self.letter()?),
                2 => text += &format!("<title>{}</title>", self.letter()?),
                _ => text += &format!("<g>{}\n</g>", self.of(SVG)?),
            }
        }
        Ok(text + self.of(&["</svg>", "</svg>", "</svg>", ""])?)
    }
}

fn indented(text: &str, start: &str, rest: &str) -> String {
    let mut lines = text.split('\n');
    let first = format!("{start}{}", lines.next().unwrap_or_default());
    lines.fold(first, |text, line| text + "\n" + if line.is_empty() { rest.trim_end() } else { rest } + line)
}
