# 2. Permission grade first, and a named server

Date: 2026-12-26

## Status

Accepted

## Context

Agents run atldc under permission rules that match the start of a command line, such as Claude
Code's `Bash(atldc read:*)`. A rule cannot reliably see an option further along.

There are several Jira and Confluence servers. The same page id exists on each of them, as a
different page, so a call that leaves the server open can read or change the wrong one.

Agents have to get a call right from the help alone. The shapes below were compared on 2026-12-26 by
giving claude-haiku-5-5 the help text and one task per call, and grading its first command:

| Shape | Correct |
|---|---|
| `atldc read issue show`, writes shown with `--dry-run` | 120 of 120 |
| `atldc jira issue show`, writes shown with `--dry-run` | 100 of 100 |
| `preview` as a grade, help says it "takes the same commands as write" | 88 of 100 |
| `preview` as a grade, help lists every command | 120 of 120 |
| Server as `--server lab` | 69 of 70 |
| Server as `lab:123456` | 70 of 70 |

When the request did not say which server, the model picked one in 6 of 20 calls with `--server`, and
in 18 of 20 with `lab:123456`. Leaving it out can be refused; a wrong guess cannot be told from a
right one.

A page that is to be changed and written again has to become a file, with its images. Three ways to
get it were compared in the same manner:

| Shape | First command correct | Text changed and written as a new page |
|---|---|---|
| `--save <FILE.md>` writes the text and the images beside it | 24 of 24 | 10 of 10 |
| `--images <DIR>` writes the images only | 24 of 24 | 1 of 10 |
| A command of its own for the images | 23 of 24 | not tried |

## Decision

1. **`atldc <read|preview|write> <issue|page> <COMMAND>`.** The first word is the permission grade.
   `read` and `preview` never change a server. `issue` is Jira and `page` is Confluence.
2. **`preview` takes every command `write` takes** and shows what would be sent.
3. **Options come only after the last word**, so nothing stands before the grade. There are no
   aliases or abbreviations.
4. **A server is a name for a Jira, a Confluence, or both.** A call names it with `--server`, or by
   giving the URL of an issue or page.
5. **atldc refuses instead of choosing.** It sends nothing if the server is open and several have the
   product, if a URL is on no registered server, or if a URL and `--server` disagree. The refusal
   lists the servers. There is no default server.
6. **A server can be marked `read_only`.** atldc then refuses every `write` to it.
7. **The help lists every command in full.** A test compares it with the parser.
8. **`read` can write a new file, and only that.** `--save <FILE.md>` puts the body of a page or the
   description of an issue, and its SVG images, into files that `--body-file` takes. `read` is
   allowed for good, so it overwrites nothing, makes only `.md` and `.svg` files, and takes no path
   from the server.

## Consequences

- Three rules cover the tool: allow `read` and `preview`, ask for `write`. A new command needs none.
- Each command carries one word more than `atldc issue show`.
- The model still sent a write to a guessed server now and then. The approval of `write` and
  `read_only` are what stops it.
- `--save` can still make a Markdown file that an agent later reads as its instructions, such as
  `CLAUDE.md`, with text that others wrote. The agent chooses the name, not the server.
- `read_only` is a guard against mistakes. An agent that can edit the config can remove it.
- The comparison covers one model and at most twelve tasks with the whole help in view. Nearly every
  shape was at the top of the scale, so it shows no order between them for harder conditions.

## Alternatives rejected

- **Product or object first** (`atldc jira issue show`, `atldc issue show`). Reads and writes share a
  prefix, so a rule such as `Bash(atldc issue:*)` allows writes.
- **`--dry-run`.** It shares its prefix with the real write, so a preview would ask for approval too.
- **`SERVER:ID`.** It invites a guess when the server is not known.
- **A default server.** A forgotten server would become a silent read or write in the wrong place.
- **The server in an environment variable.** `VAR=x atldc ...` no longer matches a rule on `atldc`.
