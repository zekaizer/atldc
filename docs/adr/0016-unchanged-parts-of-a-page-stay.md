# 16. Unchanged parts of a page stay

Date: 2026-12-28

## Status

Accepted. Replaces point 3 of ADR 11 for pages and their comments, and what ADR 11 says against keeping the parts that
Markdown cannot hold.

## Context

`page update` wrote the whole body from the Markdown again. A body with anything that Markdown cannot hold was refused,
and `--allow-loss` removed all of it, also from parts that nobody had changed.

Measured with the 400 pages of the public Confluence of Apache that were changed last: 285 have something like that.
Most often it is a macro such as the table of contents, a colour, a Jira macro or a status. So atldc could not correct
one word in seven of ten pages.

When a body is replaced, atldc has the old body, and the hash proves that the caller has read it. It can make the same
Markdown again and compare it with the new one.

## Decision

1. **A part whose Markdown is the same keeps its storage format, byte for byte.** Only what has changed is converted.
   This holds for `page update` and `page update-comment`.
2. **The parts are blocks, items of lists, rows and cells of tables, and the words of a line.** Quotes, callouts and
   macros with a body are compared inside too. A word changes in its place if it is in one text of the storage format,
   and a date in its `<time>`. Any other change of a line converts the line. So does a new line in a list in a cell, as it
   would become a part of the item before it. A link of the old body that says the same in a converted line keeps its
   storage format. Confluence changes a link by the title of a page when the page gets another name, but not a URL.
3. **The parts are compared by what the Markdown says, not by how it is written.** The end of the lines, empty lines, or
   `__a__` for `**a**` are no change. The text of `read page show` and a file of `--save` count as the same, and an image
   beside such a file is the attachment as long as its content is the same. A mention is compared by its user, so the
   name and the key of a user are the same (ADR 17).
4. **The longest common sequence decides which parts are the same.** Between two of these, a changed part takes the place
   of an old one of the same kind. Of all pairs that keep the order, atldc takes those that have the most words in common.
   An old part with something that Markdown cannot hold needs at least one, so that a new text does not get the comment or
   the colour of another one. A part that is the same as an old one at another place of the same list, table or body is
   moved.
5. **What Markdown does not show stays**: the cells of a layout, empty paragraphs, the attributes of a list. A new part
   goes behind the one before it, into the same element.
6. **`[macro NAME: …]` stands for the macro.** Without the line of a macro with a body, the macro is gone and its body
   stays. A change between the brackets changes the parameters (ADR 18). A macro with a body whose line has something
   else in it is lost.
7. **Whatever Markdown cannot hold and the result has not any more is named.** atldc finds it by a comparison of the old
   body with the result. It is a loss, and the update is refused, unless it was in a part that is gone together with its
   text. The answer names that as `removed with its text`. The text is still there if at least half of it, by each two
   words that are next to each other, is new somewhere else in the Markdown. If a new part between the same
   neighbours has no word of an old one, or as many of the one that is gone as of the one it takes the place of, it is
   open what became of the old one, so that is a loss too. `--allow-loss` allows the losses. A macro that Markdown holds
   in full (ADR 18) is no loss, wherever its line goes, and one whose line is gone is not named.
8. **The result is read again.** If it does not say what the new Markdown says, atldc converts the whole text, and all
   that is lost counts.
9. **A link stays when its heading or its anchor goes**, as the paragraph with the link has not changed. The answer names
   such links. atldc does not make them go to a heading with another name.

## Consequences

- With the same 400 pages, one word more at up to 12 places of each is refused for 10 of 4222 changes. With a conversion
  of the whole text it would be 2188. All 10 are in code without a macro that has colours or a link.
- The last change of 347 of the pages, made as a change of the Markdown, is refused for 21. With a conversion of
  the whole text it would be 193. All 21 would lose something. For 17 it is a colour, the mark of an inline comment, the
  layout of an image or a list in a table cell.
- The comparison costs up to 0.15 seconds of the processor for the largest of these pages.
- The history of a page shows what the caller has changed, and no other differences.
- Colours and comments stay with the words around a change. A new word gets the colour of the word before it.
- An update of a saved text can download images to compare them. An image of atldc has a hash in its name and needs none.
- `issue update` stays as in ADR 11. Wiki markup holds little that Markdown cannot, and its texts have no such elements.

## Alternatives rejected

- **Only whole blocks.** One word in a line with a comment would lose the comment, and one in a table all colours of the
  table.
- **Marks in the Markdown for the parts that it cannot hold.** Every reader would pay for them, and an agent can break
  them.
- **Pairs in their order only.** If a paragraph is taken out and the next one changes, the next one would get its comment.
- **A limit for how much a pair must have in common.** Which part keeps its comment would depend on a number that nobody
  sees.
- **Commands for single changes, such as replacing a text.** They would need a second way to name a place, and the
  loss would stay the same for a line that has to be converted.
