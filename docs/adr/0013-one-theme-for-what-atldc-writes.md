# 13. One theme for what atldc writes

Date: 2026-12-28

## Status

Accepted

## Context

A body is written with the look that the server gives each element. That is good for headings, tables, lists and
code blocks. Inline code is only monospaced on both servers, so it is hard to see in a sentence. The colours of
callouts and of diagrams were in the code, in two places.

What each server lets a body say about its look differs:

- Confluence keeps the `style` attribute of an element. It turns a colour like `#f1f2f4` into `rgb(…)`. A fixed
  colour stays as it is in the dark theme of Confluence 9, where the text over it can no longer be read.
- Jira has no background for a part of a line. Of 28 forms tried on Jira 9.12, only a colour for the text and an
  underline work there. `{panel}`, `{code}` and `{noformat}` are blocks.

## Decision

1. **All colours and shapes that atldc chooses are in one folder, `themes/default`**, which is built into the
   program: `markup.toml` for texts, `mermaid.json` for diagrams.
2. **The converters take the theme as an argument** and have no look of their own. What the theme leaves out looks
   as the server shows it by itself.
3. **The default theme changes little.** It has a value only where the look of the server hides what the Markdown
   says. Headings, tables, lists, quotes and code blocks have none.
4. **Which macro of Confluence a callout becomes is not part of a theme.** It is the macro with the colour that the
   callout has on GitHub.
5. **What the theme adds is not reported as lost when a body is read.** Any other colour still is.
6. **A name or a value in a theme that atldc does not know is an error.**

## Consequences

- Themes from outside need a setting that names a folder, and no change in the converters. There is no such setting
  yet.
- The look is stored in the body when it is written. Another theme changes no text until that is written again, and
  the colours of the earlier theme then count as lost once.
- Confluence 7.19 and 8.5 show the same look, but the grey of inline code hardly shows in the header of a table.
- Someone who edits a page in Confluence sees plain elements with a style, and no macro.

## Alternatives rejected

- **The style sheet of the server.** Only an administrator can change it, and it would change all texts.
- **A macro or a label for inline code**, such as `status`. It moves a long name to the next line as a whole, and
  it does not come back as code.
- **Settings for single colours in `servers.toml`.** They would be there for each server, and diagrams cannot be
  described like that.
