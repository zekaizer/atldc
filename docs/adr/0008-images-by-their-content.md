# 8. PNG, JPEG, GIF, WebP and BMP pass like SVG

Date: 2026-12-27

## Status

Accepted. Replaces what ADR 2 (point 8) and ADR 7 (point 5) say about the kinds of images.

## Context

Only SVG images went to a server and came back from it. The Markdown that people have beside their
code shows screenshots too, most of them PNG.

Each kind was attached to an issue and a page and shown there without and with a width, on
2026-12-27:

| Kind | Jira 9.12 | Confluence 9.2 |
|---|---|---|
| SVG, PNG, JPEG, GIF, WebP, BMP | image | image |
| TIFF, ICO | image | image |
| AVIF | "Unable to embed resource" | image |

Confluence 7.19 showed the six kinds of the first row as well. Confluence goes by the media type of
the upload, not by the name: a WebP file that was sent as `application/octet-stream` was not shown.
The servers pass a TIFF on as it is, and of the common browsers only Safari draws one.

## Decision

1. **A write attaches SVG, PNG, JPEG, GIF, WebP and BMP**, which both servers and all browsers show.
   The forms are those of SVG: a relative path to a file that ends in `.svg`, `.png`, `.jpg`,
   `.jpeg`, `.gif`, `.webp` or `.bmp`, and a `data:` address.
2. **The first bytes of a file say what it is, not its name.** The upload gets the media type and the
   ending that belong to the content. A file of no such kind is not sent, and is named in the
   `simplified` list. An SVG or a PNG from a file that ends in `.drawio.svg` or `.drawio.png` keeps
   the `.drawio` before its ending, as draw.io and its extensions know a file with a diagram inside
   by it. Files with the same content are one attachment, with the name of the first in the body.
3. **`--save` writes the attached images of these kinds beside the text**, so `read` makes files with
   these endings and `.md`, and no other. The content must be an image that a write takes, as a
   proxy can answer with its login page. An image of more than 64 MB is left out and named.
4. **A preview as JSON has the text of an SVG, but only the size of any other image.**
5. **An image of pixels goes to the server as it is.** atldc neither scales nor converts it, and
   without a width in the Markdown it has none on the server.
6. **An upload or a download of an attachment can take as long as it moves.** It ends when nothing
   arrives for a minute. All other requests still have a minute in all.

## Consequences

- `--save` downloads every image of a page, which can take much longer than its text.
- What an image file has beside the picture, such as the place where a photo was taken, goes along.
- A TIFF, ICO or AVIF stays out of a write, and `--save` names it as not saved.

## Alternatives rejected

- **The name decides.** A JPEG that is named `.png` would get the wrong media type.
- **Every file that a server shows.** A reader without Safari would see a broken image for a TIFF.
