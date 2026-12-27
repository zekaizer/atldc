# 9. A Mermaid block becomes an image that keeps its source

Date: 2026-12-27

## Status

Accepted. Adds to ADR 7 and to what ADR 2 (point 8) says about `--save`.

## Context

Markdown shows a diagram as a code block in the language `mermaid`. Neither server draws one without an
extra app, so a page or an issue had the code. Both show an attached SVG.

An SVG alone would lose the text of the diagram: a page that is saved, changed and written again could no
longer change it.

Two renderers in Rust need no browser, no Node and no network. Both drew the 145 diagrams in the documents
of Mermaid 13.0.0, of which Mermaid itself draws 142:

| | merman 0.14.0 | mermaid-rs-renderer |
|---|---|---|
| Of those 142 | 142 | 141 |
| Other output on a computer without fonts | 0 | 138 |
| Labels of arrows | clear | some behind boxes |
| Size of a test program | about 27 MB | about 5 MB |

2.8 million diagrams with random changes gave merman no panic and none that took over 200 ms.

Other tools keep the text of a diagram in an SVG as well, each in a form for itself.

## Decision

1. **A code block in the language `mermaid` is attached as an SVG**, in a page, an issue and a comment. There
   is no option for it. `preview` names the image.
2. **merman draws it**, with all kinds of diagrams that it has.
3. **A block that merman cannot draw stays a code block**, and the output says which one and why, with the line
   if merman gives one.
4. **The SVG has the code block in its `<metadata>`**, in the form of [svg-source.md](../svg-source.md). The
   form is for every language, and a digest tells whether the image was changed later.
5. **`--save` writes an image that has a source as that code block**, in any language, if the image is alone in
   its paragraph. In a line of text or a table it stays an image. The output names these images. The blocks of one
   body have 1 MB in all, as a short page can show a large image many times; what goes beyond stays an image.
   `read` without `--save` does not load images, and shows them as links as before.
6. **`dc-markup` draws nothing itself.** Its caller gives it a function that makes an SVG of a code block, so
   another program can use another renderer or other languages. Putting a source into an SVG and getting it back
   are functions of their own.
7. **The release is built for size** (`opt-level = "s"`).

## Consequences

- The executable grows from 7.7 MB to 34.1 MB, compressed from 3.3 MB to 13.7 MB. Built for speed it would have
  44.1 MB and 18.1 MB.
- merman is ten months old, mostly the work of one person, and changes often. An update can draw a diagram
  in another way, which gives its file another name.
- Everybody who can load the image can read the source, with its comments.
- A saved PlantUML or Graphviz block goes back to the server as code, because atldc draws only Mermaid.
- Text in the SVG has the names of fonts, not the fonts. A viewer without them can show it wider than its box.
- A wide diagram can reach over the right edge of a Confluence page.

## Alternatives rejected

- **mermaid-rs-renderer.** The table above.
- **Mermaid itself.** It needs a browser, which atldc would have to find or bring along.
- **A web service that draws.** The text of an internal page would leave the network.
- **An XML comment for the source.** It cannot hold `--`, which is in most Mermaid diagrams.
- **An option for it.** Without the option an agent would write a diagram that nobody can see.
