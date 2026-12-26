# 6. Long issues and pages are printed in parts

Date: 2026-12-26

## Status

Accepted

## Context

A page can have a million characters, and an issue any number of comments. Printed whole, one of them
can fill the context of an agent.

Cutting has a cost too. Asked for one section of a page, claude-haiku-5-5 piped the first call into
`grep` or a similar filter in 11 of 16 trials. If the output is cut, such a search finds nothing
although the section exists, and the pipe hides the line that says so.

Ways to read on were compared by showing the model a cut page and grading its next command:

| Option | Correct |
|---|---|
| `--part 2` | 24 of 24 |
| `--from 181`, a line number | 24 of 24 |
| `--section TITLE` | 9 of 24, mostly for want of quotes around a title with a space |

After a `grep` that found nothing, the model asked for the whole page in 10 of 10 trials when stderr
said that the text was cut, and in 1 of 10 when it did not.

The finished command was then tried in the same way. Reading on was correct in 24 of 24 trials. After
the empty `grep`, 6 of 8 asked for the whole page and 2 for part 1, which lists the sections.

## Decision

1. **`read issue show` and `read page show` print at most 20,000 characters of text**, cut at a
   paragraph where one ends in the second half of the part. The head of a page, and the title and
   URL of an issue, are printed with every part.
2. **`--part N` prints another part and `--part all` prints everything.**
3. **A part says so in its first and last line.** The last line also lists the sections of the
   text with the part each begins in.
4. **Without `--part`, stderr says that the text is cut.**
5. **`--json` is never cut**, as half a JSON document is of no use. It refuses `--part`.

## Consequences

- A page that changes between two calls can shift its parts. The head shows the version each time.
- A code block or a table longer than a part continues in the next one without its first lines.
- Each part is a new request to the server.

## Alternatives rejected

- **`--from LINE`.** A line has no greatest length, so it does not bound the output.
- **`--section TITLE`.** The model often got it wrong, and titles can repeat.
- **No cut.** It leaves the limit to whatever runs atldc.
