//! The images of pixels that both servers and all browsers show.

const ENDINGS: &[&str] = &["svg", "png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// Whether a file of this name can be one of the images that `Body` has.
pub fn has_image_ending(name: &str) -> bool {
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase());
    ending.is_some_and(|ending| ENDINGS.contains(&ending.as_str()))
}

/// What the file of an image is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Svg,
    Png,
    Jpeg,
    Gif,
    Webp,
    Bmp,
}

impl Format {
    /// Of the name of a file.
    pub fn ending(self) -> &'static str {
        match self {
            Format::Svg => "svg",
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Gif => "gif",
            Format::Webp => "webp",
            Format::Bmp => "bmp",
        }
    }

    pub fn media_type(self) -> &'static str {
        match self {
            Format::Svg => "image/svg+xml",
            Format::Png => "image/png",
            Format::Jpeg => "image/jpeg",
            Format::Gif => "image/gif",
            Format::Webp => "image/webp",
            Format::Bmp => "image/bmp",
        }
    }
}

/// The format of a file with this content, if it has pixels.
pub fn kind(content: &[u8]) -> Option<Format> {
    match content {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(Format::Png),
        [0xff, 0xd8, 0xff, ..] => Some(Format::Jpeg),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(Format::Gif),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(Format::Webp),
        // The size of the file, and four bytes that are always 0.
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => Some(Format::Bmp),
        _ => None,
    }
}

/// The width and the height in pixels that a browser shows a file of `kind` with. `None` is a file that does not say them.
pub fn size(content: &[u8]) -> Option<(f64, f64)> {
    let little = |at: usize| Some(u32::from(u16::from_le_bytes(bytes(content, at)?)));
    let (width, height) = match kind(content)? {
        Format::Png => (u32::from_be_bytes(bytes(content, 16)?), u32::from_be_bytes(bytes(content, 20)?)),
        Format::Gif => (little(6)?, little(8)?),
        // The oldest header has short numbers. In the others the height is below zero if the first line is the top one.
        Format::Bmp if little(14)? == 12 => (little(18)?, little(20)?),
        Format::Bmp => {
            let long = |at| Some(i32::from_le_bytes(bytes(content, at)?).unsigned_abs());
            (long(18)?, long(22)?)
        }
        Format::Webp => match &bytes(content, 12)? {
            // The upper two bits say how to scale the picture, which no browser does.
            b"VP8 " => (little(26)? & 0x3fff, little(28)? & 0x3fff),
            b"VP8L" => {
                let bits = u32::from_le_bytes(bytes(content, 21)?);
                ((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)
            }
            b"VP8X" => {
                let [a, b, c, d, e, f] = bytes(content, 24)?;
                (u32::from_le_bytes([a, b, c, 0]) + 1, u32::from_le_bytes([d, e, f, 0]) + 1)
            }
            _ => return None,
        },
        Format::Jpeg => jpeg_size(content)?,
        // Its size is in its text.
        Format::Svg => return None,
    };
    (width > 0 && height > 0).then_some((width.into(), height.into()))
}

fn bytes<const N: usize>(content: &[u8], at: usize) -> Option<[u8; N]> {
    content.get(at..)?.first_chunk().copied()
}

fn jpeg_size(content: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    let mut is_on_its_side = false;
    loop {
        let [0xff, marker] = bytes(content, at)? else { return None };
        // Any number of these can stand before a marker.
        if marker == 0xff {
            at += 1;
            continue;
        }
        let length = usize::from(u16::from_be_bytes(bytes(content, at + 2)?));
        let segment = content.get(at + 4..at + 2 + length)?;
        match marker {
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                let [height, width] = [1, 3].map(|at| bytes(segment, at).map(u16::from_be_bytes));
                let (width, height) = (width?.into(), height?.into());
                return Some(if is_on_its_side { (height, width) } else { (width, height) });
            }
            // The picture starts, and its size comes before it.
            0xda => return None,
            0xe1 => is_on_its_side |= segment.strip_prefix(b"Exif\0\0").and_then(orientation).is_some_and(|n| n >= 5),
            _ => {}
        }
        at += 2 + length;
    }
}

/// How a camera was held, from 1 to 8. A browser turns the picture by a quarter for those from 5.
fn orientation(tiff: &[u8]) -> Option<u16> {
    let is_big = tiff.starts_with(b"MM");
    let short = |at| bytes(tiff, at).map(if is_big { u16::from_be_bytes } else { u16::from_le_bytes });
    let long = |at| bytes(tiff, at).map(if is_big { u32::from_be_bytes } else { u32::from_le_bytes });
    let start = usize::try_from(long(4)?).ok()?;
    let mut entries = (0..usize::from(short(start)?)).map(|i| start + 2 + 12 * i);
    let entry = entries.find(|at| short(*at) == Some(0x0112))?;
    short(entry + 8).filter(|n| (1..=8).contains(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG of 40 to 30 pixels with these segments before the one with the size.
    fn jpeg(before: &[&[u8]]) -> Vec<u8> {
        let frame = b"\xff\xc0\0\x0b\x08\0\x1e\0\x28\x01\x01\x11\0";
        [&[&b"\xff\xd8"[..]], before, &[&frame[..], b"\xff\xda\0\x02"]].concat().concat()
    }

    /// A segment that says how to turn the picture, with the numbers in this order of bytes.
    fn exif(is_big: bool, tag: u16, orientation: u16) -> Vec<u8> {
        let short = |n: u16| if is_big { n.to_be_bytes() } else { n.to_le_bytes() };
        let long = |n: u32| if is_big { n.to_be_bytes() } else { n.to_le_bytes() };
        let start = if is_big { b"MM" } else { b"II" };
        let mut tiff = [&start[..], &short(42), &long(8), &short(2)].concat();
        for (tag, value) in [(0x0100, 7), (tag, orientation)] {
            tiff.extend([&short(tag)[..], &short(3), &long(1), &short(value), &[0, 0]].concat());
        }
        let length = 2 + 6 + tiff.len() as u16;
        [&b"\xff\xe1"[..], &length.to_be_bytes(), b"Exif\0\0", &tiff].concat()
    }

    #[test]
    fn each_kind_of_image_says_its_size() {
        let bmp = |header: &[u8]| [&b"BM\x36\0\0\0\0\0\0\0\x36\0\0\0"[..], header].concat();
        let webp = |chunk: &[u8]| [&b"RIFF\x64\0\0\0WEBP"[..], chunk].concat();
        for (name, content) in [
            ("PNG", b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x28\0\0\0\x1e\x08\x02".to_vec()),
            ("GIF", b"GIF89a\x28\0\x1e\0\0".to_vec()),
            ("BMP", bmp(b"\x28\0\0\0\x28\0\0\0\x1e\0\0\0")),
            ("BMP from the top down", bmp(b"\x28\0\0\0\x28\0\0\0\xe2\xff\xff\xff")),
            ("BMP of OS/2", bmp(b"\x0c\0\0\0\x28\0\x1e\0\x01\0\x18\0")),
            ("WebP with loss", webp(b"VP8 \x20\0\0\0\x10\0\0\x9d\x01\x2a\x28\x40\x1e\0")),
            ("WebP without loss", webp(b"VP8L\x20\0\0\0\x2f\x27\x40\x07\0")),
            ("WebP with more", webp(b"VP8X\x0a\0\0\0\0\0\0\0\x27\0\0\x1d\0\0")),
            ("JPEG", jpeg(&[])),
            ("JPEG with other segments", jpeg(&[b"\xff\xe0\0\x04ab", b"\xff\xff\xc4\0\x05abc"])),
            ("JPEG upside down", jpeg(&[&exif(true, 0x0112, 3)])),
            ("JPEG with another tag", jpeg(&[&exif(true, 0x0113, 6)])),
        ] {
            assert!(kind(&content).is_some(), "{name}");
            assert_eq!(size(&content), Some((40.0, 30.0)), "{name}");
        }
        for (is_big, orientation) in [(true, 5), (true, 6), (false, 6), (false, 8)] {
            let content = jpeg(&[b"\xff\xe1\0\x05abc", &exif(is_big, 0x0112, orientation)]);
            assert_eq!(size(&content), Some((30.0, 40.0)), "{is_big} {orientation}");
        }
    }

    #[test]
    fn a_broken_image_has_no_size() {
        let whole = [
            b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\x28\0\0\0\x1e".to_vec(),
            jpeg(&[&exif(false, 0x0112, 6)])[..45].to_vec(),
        ];
        for content in whole {
            for end in 0..content.len() {
                assert_eq!(size(&content[..end]), None, "{end}");
            }
        }
        for content in [
            &b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\0\0\0\0\x1e"[..],
            b"\xff\xd8\xff\xe0\0\0\xff\xc0\0\x0b\x08\0\x1e\0\x28",
            b"\xff\xd8\xff\xda\0\x02\xff\xc0\0\x0b\x08\0\x1e\0\x28",
            b"\xff\xd8\xff\xe0\0\x02ab\xff\xc0\0\x0b\x08\0\x1e\0\x28",
        ] {
            assert_eq!(size(content), None, "{content:?}");
        }
    }
}
