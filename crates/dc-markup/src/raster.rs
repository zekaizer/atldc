//! The images of pixels that both servers and all browsers show.

const ENDINGS: &[&str] = &["svg", "png", "jpg", "jpeg", "gif", "webp", "bmp"];

/// Whether a file of this name can be one of the images that `Body` has.
pub fn has_image_ending(name: &str) -> bool {
    let ending = name.rsplit_once('.').map(|(_, ending)| ending.to_ascii_lowercase());
    ending.is_some_and(|ending| ENDINGS.contains(&ending.as_str()))
}

/// The ending and the media type for a file with this content.
pub fn kind(content: &[u8]) -> Option<(&'static str, &'static str)> {
    match content {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(("png", "image/png")),
        [0xff, 0xd8, 0xff, ..] => Some(("jpg", "image/jpeg")),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(("gif", "image/gif")),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(("webp", "image/webp")),
        // The size of the file, and four bytes that are always 0.
        [b'B', b'M', _, _, _, _, 0, 0, 0, 0, ..] => Some(("bmp", "image/bmp")),
        _ => None,
    }
}
