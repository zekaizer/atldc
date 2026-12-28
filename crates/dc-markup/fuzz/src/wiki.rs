//! Wiki markup of Jira from bytes: blocks in each other, with pieces that fit nowhere.

use arbitrary::{Arbitrary, Result, Unstructured};

use crate::Choices;

pub struct Wiki(pub String);

impl std::fmt::Debug for Wiki {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl<'a> Arbitrary<'a> for Wiki {
    fn arbitrary(bytes: &mut Unstructured<'a>) -> Result<Self> {
        let mut choices = Choices::new(bytes);
        choices.wiki_blocks(0, 6).map(Wiki)
    }
}

const NOISE: &[&str] = &[
    "a",
    " ",
    "\n",
    "\n\n",
    "  ",
    "\t",
    "\r\n",
    "\\\\",
    " \\\\ ",
    "\\",
    "1",
    ".",
    ",",
    ";",
    ":",
    "*",
    "**",
    "_",
    "-",
    "--",
    " -- ",
    " --- ",
    "----",
    "+",
    "^",
    "~",
    "~~",
    "??",
    "{*}",
    "{_}",
    "{-}",
    "{^}",
    "{~}",
    "{??}",
    "{",
    "}",
    "{}",
    "{{",
    "}}",
    "{{}}",
    "[",
    "]",
    "[]",
    "[ ]",
    "[a]",
    "[^",
    "[~",
    "[macro a: b=",
    "[#",
    "](",
    "![",
    "[a](b.svg)",
    "![a](b.svg)",
    "[^1]",
    "[^1]: ",
    "[a]: b.svg",
    "|",
    "||",
    "\\|",
    "!",
    "!!",
    "h1. ",
    "h7. ",
    "bq. ",
    "* ",
    "# ",
    "- ",
    "*# ",
    "1. ",
    "01. ",
    "> ",
    "=",
    "===",
    "`",
    "``",
    "```\n",
    "~~~\n",
    "<",
    ">",
    "<b>",
    "</b>",
    "<!--",
    "-->",
    "<img src=\"b.svg\">",
    "<img src='d.svg'>",
    "![](d.svg)",
    "<foo a=\"> ",
    "<foo a='>",
    "\">",
    "a\\]:b",
    "<svg>",
    "<attachment:none.txt>",
    "svg:0:0:",
    "&",
    "&amp;",
    "&lt;",
    "&#42;",
    "&#91;",
    "&#123;",
    "&#10;",
    "&#0;",
    "&#27;",
    "&nbsp;",
    "&nosuch;",
    "\u{1b}",
    "\0",
    "\u{feff}",
    "\u{301}",
    "\u{200b}",
    "\u{a0}",
    "\u{3000}",
    "\u{2028}",
    "😀",
    "(x)",
    "(/)",
    "(*)",
    "(*r)",
    "(off)",
    ":)",
    ":D",
    "f(x)",
    "☐ ",
    "☑ ",
    "https://x.y/",
    "https://x.y/a_b_c",
    "ftp://x.y",
    "file:///a",
    "mailto:a@x.y",
    "http://",
    "www.x.y",
    "a@x.y",
    "ABC-1",
    "{#a}",
    "{$a}",
    "{a}",
    "{a:b}",
    "{a:b=c}",
    "{quote}",
    "{panel}",
    "{panel:title=",
    "{color}",
    "{color:red}",
    "{code}",
    "{code:java}",
    "{noformat}",
    "{QUOTE}",
    "{anchor:a}",
    "{anchor:",
    "!a.png!",
    "!b.svg|",
    "\\{",
    "\\[",
    "\\*",
    "\\!",
];

const TARGETS: &[&str] = &[
    "https://x.y/",
    "https://x.y/(a)",
    "http://x.y/?a=1&b=2",
    "https://x.y/a b",
    "https://x.y/`",
    "https://x.y/[`](b.svg)",
    "https://x.y/\"a'",
    "https://x.y/*_~*",
    "https://x.y/![](d.png)",
    "https://x.y/<img src='d.svg'>",
    "HTTPS://X.Y",
    "mailto:a@x.y",
    "file:///a",
    "ftp://x.y",
    "javascript:a",
    "#a",
    "#b c",
    "#",
    "^a.png",
    "^c d.pdf",
    "^none.txt",
    "^../b.svg",
    "../b.png",
    "~user",
    "~a_b c",
    "ABC-1",
    "",
    "https://x.y/&#10;a",
    "https://x.y/{a}",
];

impl Choices<'_, '_> {
    fn wiki_blocks(&mut self, depth: u8, most: u8) -> Result<String> {
        let mut text = self.wiki_block(depth)?;
        for _ in 0..self.some(most)? {
            text += self.of(&["\n\n", "\n\n", "\n", "\n", "", "\n \n", "\n\\\\\n"])?;
            text += &self.wiki_block(depth)?;
        }
        Ok(text)
    }

    fn wiki_block(&mut self, depth: u8) -> Result<String> {
        let kind = self.upto(if depth > 4 { 9 } else { 17 })?;
        Ok(match kind {
            0 | 1 => self.wiki_line(0)?,
            2 => self.wiki_noise()?,
            3 => format!("{}{}", self.of(&["h1. ", "h2. ", "h6.", " h3. "])?, self.wiki_line(0)?),
            4 => format!("bq. {}", self.wiki_line(0)?),
            5 => self.of(&["----", "-----", " ----", "---"])?.to_owned(),
            6..=8 => self.wiki_list(depth)?,
            9 => self.wiki_table(depth)?,
            10 | 11 => {
                let (start, end) = self.of(&[
                    ("{quote}", "{quote}"),
                    ("{panel}", "{panel}"),
                    ("{panel:title=a|bgColor=#deebff}", "{panel}"),
                    ("{panel:borderColor=red|a=b}", "{panel}"),
                    ("{color:red}", "{color}"),
                    ("{color}", "{color}"),
                    ("{a:b=c}", "{a}"),
                    ("{a}", "{a}"),
                    ("{quote}", ""),
                    ("{panel}", ""),
                    ("{Quote}", "{QUOTE}"),
                ])?;
                let gap = self.of(&["\n", "\n", "", "\n\n"])?;
                format!("{start}{gap}{}{gap}{end}", self.wiki_blocks(depth + 1, 3)?)
            }
            12 => format!("{{panel:title={}}}\n{}\n{{panel}}", self.wiki_line(2)?, self.wiki_blocks(depth + 1, 2)?),
            13 | 14 => {
                let options =
                    self.of(&["", ":java", ":c++|title=a", ":title=a b|borderStyle=solid", ":a`b", ":none", ":"])?;
                format!("{{code{options}}}\n{}\n{{code}}", self.wiki_noise()?)
            }
            15 => format!("{{noformat}}{}{{noformat}}", self.wiki_noise()?),
            16 => format!("{{anchor:{}}}{}", self.of(&["a", "b c", "Zheading1", "가"])?, self.wiki_line(1)?),
            _ => {
                let note = self.of(&["1", "2"])?;
                let title = self.of(&["", "", "", "|a"])?;
                format!("{{^}}[{note}|#fn{note}{title}]{{^}}\n\n----\n# {{anchor:fn{note}}}{}", self.wiki_line(1)?)
            }
        })
    }

    fn wiki_list(&mut self, depth: u8) -> Result<String> {
        let mut items = Vec::new();
        for _ in 0..=self.some(5)? {
            let marks =
                self.of(&["*", "*", "#", "-", "**", "*#", "##", "#*", "***", "*-", "**********", "*****#*****"])?;
            let sign = self.of(&["", "", "", "☐ ", "☑ ", "{anchor:a}"])?;
            let body = match self.upto(5)? {
                0..=3 => self.wiki_line(0)?,
                5 if depth < 100 => self.wiki_blocks(depth + 1, 2)?,
                _ => String::new(),
            };
            items.push(format!("{marks} {sign}{body}"));
        }
        Ok(items.join("\n"))
    }

    fn wiki_table(&mut self, depth: u8) -> Result<String> {
        let mut rows = Vec::new();
        let columns = 1 + self.upto(2)?;
        for i in 0..=self.some(3)? {
            let bar = if i == 0 { self.of(&["||", "|"])? } else { self.of(&["|", "|", "|", "||"])? };
            let mut row = bar.to_owned();
            for _ in 0..self.of(&[columns, columns, columns, columns + 1, 1])? {
                row += &match self.upto(7)? {
                    0..=4 => self.wiki_line(1)?,
                    5 => self.of(&["", " "])?.to_owned(),
                    6 => format!("{}\\\\", self.letter()?),
                    _ if depth < 4 => self.wiki_blocks(depth + 1, 1)?,
                    _ => String::new(),
                };
                row += self.of(&[bar, bar, bar, " | ", "||"])?;
            }
            rows.push(row);
        }
        Ok(rows.join("\n"))
    }

    fn wiki_noise(&mut self) -> Result<String> {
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

    fn wiki_line(&mut self, depth: u8) -> Result<String> {
        let mut text = self.wiki_piece(depth)?;
        for _ in 0..self.some(if depth == 0 { 6 } else { 3 })? {
            text += &self.wiki_piece(depth)?;
        }
        Ok(text)
    }

    fn wiki_piece(&mut self, depth: u8) -> Result<String> {
        let kind = self.upto(if depth > 3 { 7 } else { 15 })?;
        Ok(match kind {
            0 | 1 => self.letter()?.to_string(),
            2 => format!(" {} ", self.letter()?),
            3 => " ".to_owned(),
            4 => format!("a{}b", self.letter()?),
            5 | 6 => self.of(NOISE)?.to_owned(),
            7 => format!("{{{{{}{}}}}}", self.of(&["", "a", "|", "\\", "`", "*", " ", "{"])?, self.letter()?),
            8..=10 => {
                let mark = self.of(&["*", "_", "-", "+", "^", "~", "??", "{*}", "{_}", "{-}", "{^}", "{~}"])?;
                format!("{mark}{}{mark}", self.wiki_line(depth + 1)?)
            }
            11 | 12 => {
                let target = self.of(TARGETS)?;
                let title = match self.upto(5)? {
                    0..=3 => String::new(),
                    4 => format!("|{}", self.letter()?),
                    _ => self
                        .of(&["|smart-link", "|\"t\"", "|", "|![](d.svg)", "|<img src='d.svg'>", "|\"> ![](d.svg)"])?
                        .to_owned(),
                };
                match self.upto(4)? {
                    0 if title.is_empty() => format!("[{target}]"),
                    1 => {
                        let text = self.of(&["*{anchor:w}*", "{{a\\]:b}}", "^see \\[1\\]: b", "[^1]", "`a"])?;
                        format!("[{text}|{target}{title}]")
                    }
                    _ => format!("[{}|{target}{title}]", self.wiki_line(depth + 1)?),
                }
            }
            13 => {
                let name =
                    self.of(&["a.png", "b.svg", "c d.png", "https://x.y/a.png", "file:///a.png", "../b.svg", "e"])?;
                let options = self.of(&[
                    "",
                    "|thumbnail",
                    "|width=9",
                    "|width=9,height=3,alt=b",
                    "|align=left",
                    "|width\n# b",
                    "|alt=![](d.svg)",
                    "|title=<img src='d.svg'>",
                    "|",
                ])?;
                match self.upto(2)? {
                    0 => format!("!{name}|alt={}!", self.letter()?),
                    _ => format!("!{name}{options}!"),
                }
            }
            14 => format!("{{color:red}}{}{{color}}", self.wiki_line(depth + 1)?),
            _ => format!("{{a:{}=b}}{}{{a}}", self.letter()?, self.wiki_line(depth + 1)?),
        })
    }
}
