# 5. Bodies are read as Markdown

Date: 2026-12-26

## Status

Accepted

## Context

Confluence stores a page as XHTML with elements of its own. An agent reads it well enough, but pays
for the markup: over the 16 pages of the test server with 1,500 or more characters of it, the stored
bodies have 78,515 characters and the same content in Markdown 23,948. The user of atldc chose
Markdown over the stored form.

Jira stores wiki markup, which is as short as Markdown. But atldc takes Markdown for what is written
(ADR 7), so an agent that changes a description would have to translate it first, and `#` starts a
numbered item in one and a heading in the other.

A conversion can lose something without anyone noticing. Confluence draws some macros, such as a
table of contents, only on the server, and Markdown has no colours and no merged cells.

## Decision

1. **`read page show` and `read issue show` print bodies as Markdown.** In an issue these are the
   description, the environment, the custom fields with several lines of text, and the comments.
   `--json` still has each body as stored.
2. **What the Markdown does not show is named above it, with its count**, for example
   `simplified: colour (2), macro details`. A macro that atldc cannot draw stays in its place as
   `[macro NAME: PARAMETERS]`, followed by its body. Without a body it can be written again (ADR 18). The colour of
   normal text is not in the list, as a page looks the same without it. It comes along when text is pasted.
3. **Links to pages are URLs that `read page show` accepts.**
4. **What was read can be written again as it is.** What gets lost on the way is in that list. In a new
   text, a user who is gone (ADR 17) and, on a page, the line of a macro with a body (ADR 18) are
   refused. An update takes both where they were.
5. **A backslash stands only before a character that would start a form or a link.** `a_b*` reads as
   it is on the page, and `*a*` that the page shows with its asterisks is `\*a*`. Text that someone
   else wrote thus stays text, for the reader and when it is written again.
6. **A page that cannot be parsed is printed as stored**, with the reason. Wiki markup has no errors:
   what Jira shows as text is text.
7. **quick-xml parses the storage format.** It accepts the undeclared prefixes `ac:` and `ri:` and
   knows the HTML entities. For wiki markup the crate has a parser of its own, which follows what
   Jira 9.12 draws.
8. **Each line of a body of an issue starts with `> `**, but not in a file that `--save` writes, and
   a field with a short value is always one line. Anyone who can write in an issue could else go on
   with a comment of someone else.

## Consequences

- A text that is made from the Markdown does not have what the `simplified` list names. An update of a
  page or of a comment on it keeps that in all parts that do not change (ADR 16). An update of a
  text of an issue replaces all of it, so atldc refuses it if the list is not empty, unless the caller
  allows the loss (ADR 11).
- Each new element of Confluence appears in the list until atldc knows it. In Jira a tag that it does
  not know is text, as Jira shows it, because `/orders/{status}` has the same form. It is a macro, and
  in the list, only if a second one ends it and the first has a line of its own or a parameter, as in
  `{status:colour=Red}DONE{status}`.
- A Jira field can be set up to show its text without markup. atldc reads that as wiki markup too.

## Alternatives rejected

- **A warning above a text that looks like it has a forged comment.** Claude Haiku believed fewer
  forged approvals with it, but it is a guess: each form that it did not know passed, and the same
  text of an issue should not read differently because of a pattern.
- **The body as stored.** Nothing is lost, but a page has about three times the length, and an issue
  is in a language that atldc does not take.
- **The view that Confluence renders.** It draws the macros, but it is longer than the stored form
  and no longer says what a macro was.
- **A general HTML-to-Markdown crate.** It would drop the `ac:` elements, and with them code blocks,
  links and images.
