# 10. The config can make code blocks macros of Confluence

Date: 2026-12-27

## Status

Accepted. Adds to ADR 5, and limits ADR 9: a page gets the macro and no image if the config names one for
`mermaid` (point 1), and a saved block of another language goes back as the macro that the config names for it.

## Context

Apps for Confluence draw a diagram from its source in a macro. A code block shows only the code, so a page
that atldc wrote had no PlantUML diagram, also on a server with an app for it. When it read a page of somebody
else, the source came out as a code block without a language, below the name of the macro.

- PlantUML for Confluence 2026.10 and 2026.107 define the macro `plantuml`, with the source as its plain text
  body. Version 2026.10 on Confluence 9.2 drew what atldc sent, in a page and in a comment.
- A Confluence 7.19 or 9.2 without the app accepts a page with this macro and shows a placeholder. When
  somebody then changes another line of the page in a browser, the macro keeps its name and loses the source.
  This was seen on 7.19. On 9.2 the conversion to the format of the editor and back does the same.
- For an empty macro that the server does not have, the conversion to HTML gives an image of the class
  `wysiwyg-unknown-macro`. It gives anything else for a macro that the server has.

## Decision

1. **`[servers.NAME.confluence_macros]` in the config names a macro for a language**, as in
   `plantuml = "plantuml"`. Only the code blocks of these languages change. Without the table all stays as it
   was.
2. **`write` sends such a code block as the macro**, with the source as its plain text body, in a page and in
   a comment on one. `preview` shows the same body.
3. **`read` shows the macro as a code block of the language**, with and without `--save`. The options of the
   macro have no place in Markdown and are in the `simplified` list, except `atlassian-macro-output-type`, which
   Confluence adds by itself when somebody edits the page. In a cell of a table, where Markdown has no code
   block, the macro is shown as before and is in that list.
4. **The list also names a `code` macro in one of these languages.** It is a code block in Markdown too, so
   written again it is the macro of the config.
5. **Two languages cannot have the same macro**, as `read` could not tell which it is, and none can have
   `code`, which shows the blocks of every language.
6. **`write` first asks the server for each macro in the body.** If one is missing it sends nothing, no image
   and no draft either, and ends with the exit code 2. ADR 18 asks for more where a macro has parameters.
7. **`dc-markup` gets the table from its caller** and knows neither an app nor the config.

## Consequences

- Each different macro in a body costs `write` at least one more request. `preview` asks the server nothing,
  so it does not say that a macro is missing.
- The server says that it has a macro of this name, not that it can draw the source. The app draws on the
  server: most kinds of PlantUML diagrams need Graphviz there, and without a font for it Korean text overlaps.
- What was read and is written again no longer has the options of its macros.
- An older atldc refuses a config with the table, as it refuses every key that it does not know.

## Alternatives rejected

- **Finding out which apps a server has.** The same command would have another result when an app comes or
  goes.
- **A code block when the macro is missing.** The page would look other than the config says, and somebody
  would have to write it again.
- **The same for Jira.** No PlantUML app was found for Jira Data Center. The one app that was found for
  Mermaid and Graphviz declares that Jira renders its body as wiki markup first, where the `[` of a diagram
  starts a link.
- **A template for any storage format in the config.** It could make a page that cannot be read back.
- **Options of the macro in the config.** The table can have them later without a change to the configs of
  today.
