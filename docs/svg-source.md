# Source in an SVG

Version 1

An SVG that is drawn from text, such as Mermaid, PlantUML, Graphviz or D2, can keep that text. A program
that reads the SVG can then put the Markdown code block back in place of the image. It needs to know
neither the language nor the program that drew the image.

## Form

```xml
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 40"><metadata><source
 xmlns="https://github.com/zekaizer/atldc/svg-source/1"
 digest="sha256:d5e66429d9463a661501e673832f66d6662d81b2671b1c8eafd6b77d61b6c322"
 info="mermaid">flowchart LR
  A --&gt; B
</source></metadata><path d="M10 20h100" stroke="#000"/></svg>
```

This file, without a line feed at its end, stands for the code block

````markdown
```mermaid
flowchart LR
  A --> B
```
````

| Part | | |
|---|---|---|
| `info` | required | The info string of the code block. Its first word is the language |
| text | required | The content of the code block, where each line ends with a line feed |
| `digest` | optional | `sha256:` and the SHA-256 of the file without this `<metadata>` element |

`info` and the text are what CommonMark reads, after its escapes. The digest is in lower-case hex, and
covers each byte before the `<` of `<metadata` and each byte after the `>` of `</metadata>`.

The namespace is a name. Nothing is at that address, and no program may load it.

## Writing

1. The file is XML 1.0 in UTF-8.
2. The first child of the root is a `<metadata>` in the namespace of SVG that holds one `<source>` and
   nothing else. Other `<metadata>` elements of the file stay, except one with an older `<source>`, which
   goes.
3. `&`, `<` and `>` are escaped, in `info` also `"`, the tab and the line feed. CDATA does as well for the
   text.
4. A text or `info` with a character that XML 1.0 cannot hold gets no `<source>`. These are U+FFFE, U+FFFF
   and the control characters below U+0020 other than the tab and the line feed.
5. The digest comes last, from the file as it will be stored.

## Reading

1. The `<source>` counts only in a `<metadata>` that is a child of the root. Names are compared with their
   namespaces, whatever the prefixes.
2. The image has no source if there is none, if there are several, if `info` is missing or blank, if the
   `<source>` holds other elements, or if a character is in it that a writer may not put there.
3. If the digest is not that of the file, or not one that the reader can compute, the image has changed
   since it was drawn. The image then counts and not the source. A reader can say so.
4. Without a digest the source counts.
5. Unknown attributes, and other content of the `<metadata>`, have no meaning.
6. The code block gets `info` and the text as they are, with only the escapes and the length of the fence that
   Markdown needs. White space around `info` has no meaning. A reader does not check whether the text is valid
   in its language.

## Limits

- The digest finds an image that an editor or a server has changed. It does not cover the source, and it
  proves nothing about who wrote either: a source can say something else than the image shows.
- Whoever can load the image can read the source, with the comments in it.
- Programs that make an SVG smaller often remove `<metadata>`. What is left is an image without a source.
- This is for SVG files, not for an `<svg>` in HTML.

## Versions

The number at the end of the namespace changes when an older reader would get something wrong. An attribute
that older readers can ignore does not change it.
