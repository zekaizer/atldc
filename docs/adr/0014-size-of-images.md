# 14. The size of images

Date: 2026-12-28

## Status

Accepted. Replaces the second half of ADR 8 (point 5).

## Context

A server shows an image as large as its file says. A screenshot of a phone has 1170 × 2532 pixels and fills three
screens, and a long diagram gets wider than the page. The Markdown can give a width (`![|600](a.png)`), but most of
it is written for viewers that fit an image into the page by themselves.

Measured with Confluence 9.2 and a window of 1680 pixels, the text of a page is 1295 pixels wide and about 850 are
visible at once. Confluence fits an image into a narrower page only if the image has no width. It removes a style
from an image or does not use it, so there is no way to say "1000 pixels, but no more than the page".

"Copy image" in Chromium gives an SVG in the size that its file says, whatever its size on the page and the scale of
the screen. In an office document or a chat, a diagram copied like that looks coarse.

## Decision

1. **An attached image without a width in the Markdown gets one that fits in 1000 × 800 pixels.** That holds for
   diagrams, SVG files and images of pixels.
2. **The height makes no image narrower than 400 pixels.** Otherwise a long flowchart or the screenshot of a whole
   page would become a strip. Such an image can be higher than 800 pixels.
3. **No image becomes larger than it is.** An image of pixels that fits gets no width. An SVG gets its own, because
   a server shows it in a size of its own choice otherwise.
4. **A width in the Markdown counts as it is**, also one above the limits.
5. **The limits are part of the theme** (ADR 13), as `[images]` in `markup.toml`.
6. **The size comes from the first bytes of the file**, with the turn that a camera has put into a JPEG. An image
   that is a link to another place has no known size, and gets no width.
7. **The width that a write gives a diagram is not lost when `--save` makes a code block of it.** Neither is the
   width of the diagram itself, which earlier versions wrote. For an image, `--save` puts the width into the
   Markdown.
8. **The file of a diagram has twice the size that the diagram is made for**, whatever its width on the page. Its
   text has 14 pixels, like that of a page, so a copy has 28, also of a diagram that is shown small. An SVG with a
   source whose width and height are twice those of its `viewBox` is therefore taken as made for the size of the
   `viewBox`. A diagram that has another size than its `viewBox` stays as it is.
9. **Files of the user are not scaled**, SVG files included.

## Consequences

- In a window below about 1400 pixels, an image that is 1000 pixels wide reaches over the right edge of a Confluence
  page. Without a width, an image of pixels did not.
- The text in a large diagram can be too small to read on the page. A sequence of 40 messages between five parts is
  475 pixels wide, with text of 6 pixels. In Confluence, a click opens a view of the image that can zoom.
- A text that is already on a server changes only when it is written again.
- A diagram gets a file with another name than from an earlier version. The old file stays attached until
  `delete-unused-images`.
- Whoever opens the file of a diagram by itself sees it at twice the size.
- Chromium on Linux copied images of up to 21072 × 15004 and 1000 × 40000 pixels, and none of 600 × 70000. A chain of
  some 700 boxes gets that long.

## Alternatives rejected

- **Only a limit for the width.** The screenshot of a phone would keep its three screens.
- **A limit for the width on the page that keeps the text readable.** Diagrams with many boxes would stay several
  screens high, and for most images the size of the text is not known.
- **A PNG beside or instead of the SVG.** It would lose the source and the sharp lines at any size.
- **The crate `imagesize`.** It ignores the turn of a JPEG, and reads a wrong height from a BMP that starts with its
  top line.
