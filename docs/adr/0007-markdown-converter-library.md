# 7. Bodies are written in Markdown, and a library converts them

Date: 2026-12-26

## Status

Accepted

## Context

Confluence takes a body as XHTML with elements of its own, Jira as wiki markup. A language model
writes Markdown most reliably, and both servers accept a slightly wrong body without an error: they
drop what they do not know, or show an error in the page. The user of atldc chose Markdown for what
is written, and asked for a conversion that other programs can use.

Cargo gives a user of a package all dependencies of that package, so a library target inside `atldc`
would bring the HTTP client and the command line along.

comrak 1.4.0 and pulldown-cmark 0.13.6 were compared on the same inputs. Next to Korean text,
`**설정(config)**은` is bold for comrak only, because of its option for CJK text; pulldown-cmark
leaves the asterisks in the text. comrak reads `> [!info] Title` as a callout. It adds 18 crates and
about 460 KB more to a binary than the other.

## Decision

1. **The workspace has a library crate, `dc-markup`**, that turns text into text. It has no network,
   no files, no environment and no clock, and the same input always gives the same output.
2. **comrak parses the Markdown into a model that the crate keeps to itself**, and each text format
   has a writer for that model. One file knows comrak, because its interface still changes often.
3. **Every function returns what was lost**, by kind and count, beside the text.
4. **Text cannot become markup.** All text goes through the escaping of the target format. A macro
   or a tag of the server that is written in the Markdown shows as text, because the text may come
   from a page that someone else wrote. The one exception is a macro without a body (ADR 18).
5. **An SVG in the Markdown becomes a file to attach.** Neither server draws `<svg>` in a body, but
   both show an attached SVG as an image. The crate returns the files beside the text, and the caller
   attaches them. The forms are those that the previews of VS Code and Obsidian show: `<svg>` in the
   text, a `data:` address, and a relative path to an `.svg` file, which the caller reads. The name of
   a file has a hash of its content, because a second file of one name would replace the first in
   every text that shows it.
6. **A line break inside a paragraph stays a line break.** In 36 bodies that a small model wrote,
   the only four such breaks were all meant.

## Consequences

- An agent cannot use a macro with a body that Markdown has no form for.
- What Markdown has no form for is gone from a body that is read and written back. ADR 5 says how
  the reader learns of it.
- An update of comrak needs the test cases of the crate to pass, not just a build.

## Alternatives rejected

- **The formats of the servers as input.** One wrong character is an error 400 in Confluence, and
  shows as stray characters in Jira.
- **The conversion of the server.** Confluence and Jira Data Center have none for Markdown in their
  REST interface.
- **A public model.** Nothing outside the crate uses it, and it would have to stay as it is.
