# 12. Attachments as files

Date: 2026-12-28

## Status

Accepted. Replaces what ADR 2 (point 8) and ADR 8 (point 3) say about the files that `read` makes.

## Context

`read page show --save` wrote the images that a page shows. All else that is attached to a page, such as a
PDF, was neither named nor within reach.

`read` is allowed for good, so a person does not look at its calls. Until now it made new Markdown files and
images only. An attachment can be anything, and whoever may write in the wiki chooses its name and content:

- A script, a `conftest.py` or a `package.json` runs, or is loaded, by programs that an agent may start unasked.
- Coding agents take a file such as `CLAUDE.md` for instructions when they work in its folder.

Confluence 9.2 answers a request for a file that is not there with 200 and a page in HTML. It returns 25
attachments with a page at most and says if there are more.

## Decision

1. **`read page attachments <PAGE>` lists what is attached to a page.** `read page show` names the first 25.
2. **`read page attachment <PAGE> <NAME> --save <FILE>` writes one of them to a new file, as it is.** The caller
   names the file, never the server.
3. **FILE must end as a document, a table, an archive or an image does.** The help lists the endings. For any
   other kind the caller adds `.bin`, as in `build.sh.bin`, which nothing runs or loads.
4. **The file has the size that the server gave in its list**, or nothing is saved. It can be larger than 64 MB.

## Consequences

- To save all attachments of a page takes a call for each.
- A new `requirements.txt` or `CMakeLists.txt` is possible, as `CLAUDE.md` is with the text of a page. The agent
  has to choose that name.
- A download that breaks off leaves no file, and one that is killed leaves a hidden one with the name
  `.atldc-` and a number.

## Alternatives rejected

- **A folder with all attachments.** The server would choose the names, so a page could bring a `CLAUDE.md` or a
  `conftest.py` along.
- **Any ending.** An agent that is allowed `read` only could be talked into placing a file that a later command
  runs.
- **The attachment on stdout.** It is often no text, and would fill the context of an agent.
