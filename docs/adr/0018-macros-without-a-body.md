# 18. `[macro NAME: KEY=VALUE]` is a macro without a body

Date: 2026-12-28

## Status

Accepted. Changes ADR 5 (point 2), ADR 7 (point 4) and ADR 16 (point 6), and adds to ADR 10 (point 6).

## Context

`read` showed a table of contents as `[macro toc: maxLevel=3]` and a status as `[DONE]`, and named both as lost. Written
again, both were text. So nobody could make a page with either of them, change the colour of a status, or add a row
with one to a table.

Measured with the 400 pages of the public Confluence of Apache that were changed last:

- 213 have a macro without a body for which Markdown has no form: a table of contents on 151, Jira issues on 67, a
  status on 28, a list of the pages below on 8. That is 492 macros.
- 186 of the values have a comma, and none has a comma with a name and `=` behind it. One has brackets, in pairs.
- 10 of the macros have a parameter that is no text, such as a page, and 4 have one without a name.

Measured with Confluence 9.2:

- It takes a page with a macro, a parameter or a value that it does not know. The page then shows a placeholder, an
  error, or something else than what was meant.
- The macro browser of the editor describes a macro: its parameters, their types and values, and whether it has a body.
  This is `GET /plugins/macrobrowser/browse-macros-details.action?id=NAME`, which Atlassian does not document.
- The description calls parameters required that many pages do not have. It does not name four that the Jira macro
  writes itself. For the second name of a macro there is no description.
- Values are case sensitive for some macros: `toc` has no `type=Flat`.
- A text in the place of a page, a space, a user, an attachment or an address is an error 500.

## Decision

1. **`[macro NAME: KEY=VALUE, KEY=VALUE]` is this macro on a page and in a comment on one**, in a paragraph of its own
   and in a line, a list or a cell. It is what `read` showed before, so nobody has to learn two forms.
   In code, in the text of a link and as `\[macro …]` it is text. For Jira it is always text. Parentheses behind it are
   as in ADR 17 (point 1). `[macro toc maxLevel=3]`, without the colon, stays text and is named as simplified.
2. **A comma belongs to the value, unless a name and `=` follow it. A backslash always does**, so a value is what the
   server stores, as in `jqlQuery=text ~ "\"login fails\""`. There is no escape for other values, as no page needs one.
   Brackets in a value come in pairs, and it does not end with a backslash. In a table cell `\|` is a bar, as in all
   Markdown.
3. **`read` gives each macro without a body in this form, and it is no loss if the form gives the same macro.** A status
   is no exception, so its colour can be seen and changed. A parameter without a name, one that is no text and a value
   that would read in another way stay a loss, and so does a macro with a body.
   Text that only looks like the form gets a backslash.
4. **An update compares the parameters of a macro one by one.** One can be added, removed, renamed or changed. The
   others keep their storage format, also in a macro with a body and with values that the form cannot have. The order of
   the parameters says nothing. If the last value that the form cannot have is removed, the macro is no loss any more.
5. **`write` asks the macro browser for each macro that it adds, and for each one with a new value**, before it sends
   anything. It refuses a macro that the server does not have, one that needs a body, a parameter or a value that the
   description does not have, and a text in the place of a page, a space, a user, an attachment or an address. The
   refusal has all problems at once, with what the server knows and, for a macro with a body, the Markdown that makes it.
   What was there before is not asked for. `preview` does not ask, as in ADR 10.
6. **What the description calls required is not checked**, nor is whether a number is one.
7. **`contentbylabel` gets the version of its parameters.** Without one, Confluence takes it for the first version, which
   had other parameters, and shows an error. All other macros of Confluence 9.2 work without it.

## Consequences

- Text from another place can have `[macro …]` in it, and then becomes a macro. What `read` gives has a backslash
  there, but a file has none. The form has no body, so it brings no HTML and no script, and what a macro such as `jira`
  shows depends on what the one who looks at the page may see.
- Each different macro costs `write` one more request.
- A new parameter that works but is not in the description is refused, except for the four of the Jira macro. A change of
  one that the page has already is not.
- A server without this action of the macro browser is only asked whether it has the macro, as in ADR 10.
- A page with a macro with a body, such as `details`, cannot be sent as a new page as it was read: the line of the macro
  has to go first. `page copy` takes it as it is.
- The anchor of a heading has the values of its macros. A link to such a heading works if they are in the order in which
  Confluence stores them.

## Alternatives rejected

- **`[TOC]`**, as some Markdown tools have it. It is a form for one macro only, and says nothing of its parameters.
- **The table of ADR 10 in the config.** Its macros are code blocks, which have no place in a line or a cell, and each
  user would have to set it up.
- **A list of macros that atldc knows.** Apps add macros, and the server itself says better which it has.
- **`{toc}`**, the wiki markup. `/orders/{status}` has the same form and is text.
- **Sending what the server does not know, with a note.** The page is then changed already, and looks broken to all.
