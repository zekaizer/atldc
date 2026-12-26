# 5. Page bodies are read as Markdown

Date: 2026-12-26

## Status

Accepted

## Context

Confluence stores a page as XHTML with elements of its own. An agent reads it well enough, but pays
for the markup: over the 16 pages of the test server with 1,500 or more characters of it, the stored
bodies have 78,515 characters and the same content in Markdown 23,948. The user of atldc chose
Markdown over the stored form.

A conversion can lose something without anyone noticing. Confluence draws some macros, such as a
table of contents, only on the server, and Markdown has no colours and no merged cells.

## Decision

1. **`read page show` prints the body as Markdown.** `--json` still has the body as stored.
2. **What the Markdown does not show is named above it, with its count**, for example
   `simplified: colour (2), macro toc`. A macro that atldc cannot draw stays in its place as
   `[macro NAME: PARAMETERS]`, followed by its body.
3. **Links to pages are URLs that `read page show` accepts.**
4. **Text is not escaped.** A name such as `a_b*` reads as it is on the page. The result is for
   reading, and is not meant to be sent back.
5. **A body that cannot be parsed is printed as stored**, with the reason.
6. **quick-xml parses the body.** It accepts the undeclared prefixes `ac:` and `ri:` and knows the
   HTML entities.

Jira descriptions and comments stay in wiki markup, which is short already.

## Consequences

- An agent that edits a page needs the stored body from `--json`, not the Markdown.
- Each new element of Confluence appears in the `simplified` list until atldc knows it.

## Alternatives rejected

- **The body as stored.** Nothing is lost, at about three times the length.
- **The view that Confluence renders.** It draws the macros, but it is longer than the stored form
  and no longer says what a macro was.
- **A general HTML-to-Markdown crate.** It would drop the `ac:` elements, and with them code blocks,
  links and images.
