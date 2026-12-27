//! A body as a Markdown file, with the images it shows in files beside it. `--body-file` takes such a file.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::Path;

use dc_markup::{Converted, File, Files, has_image_ending, is_image};

use crate::http::Failure;

/// Refuses what `save` could not write, before a request. Only a new file that ends in .md is made: users allow
/// `atldc read` without a look at each call, so it must neither change a file nor make one that a program runs.
pub fn check(file: &Path) -> Result<(), Failure> {
    let is_markdown = file.extension().is_some_and(|extension| extension == "md");
    if !is_markdown || file.as_os_str().as_encoded_bytes().ends_with(b"/") {
        let message = format!("cannot save to {}; give the name of a Markdown file, such as page.md", file.display());
        return Err(Failure::refused(message));
    }
    // Also finds a link whose target does not exist.
    if file.symlink_metadata().is_ok() { Err(taken(file)) } else { Ok(()) }
}

/// Writes the body that `convert` makes to `file`, and says what was written. `what` is the name of the body, `download`
/// gives an attachment by its name, or `None` if it is too large.
///
/// `convert` asks the function that it gets for the file of each image. A failure leaves no file behind.
pub fn save(
    what: &str,
    file: &Path,
    download: impl Fn(&str) -> Result<Option<Vec<u8>>, Failure>,
    convert: impl Fn(Files<'_>) -> Result<Converted, String>,
) -> Result<String, Failure> {
    let convert = |image: Files<'_>| {
        convert(image).map_err(|e| failed(format!("cannot convert the body: {e}; --json has the original")))
    };
    let names = RefCell::new(BTreeSet::new());
    convert(&|name| {
        names.borrow_mut().insert(name.to_owned());
        None
    })?;
    let (mut images, mut left) = (BTreeMap::new(), Vec::new());
    for name in names.into_inner() {
        match image(&name, &download)? {
            Some(content) => drop(images.insert(name, content)),
            None => left.push(name.replace(char::is_control, " ")),
        }
    }
    let markdown = convert(&|name| images.get(name).map(|content| File { path: name.to_owned(), content }))?;
    let format = format(&markdown);
    images.retain(|name, _| markdown.files.contains(name));
    let blocks: Vec<_> = markdown.as_code.into_iter().collect();

    let folder = file.parent().unwrap_or(Path::new(""));
    let mut all: Vec<_> = images.into_iter().map(|(name, content)| (folder.join(name), content)).collect();
    let saved: Vec<_> = all.iter().map(|(path, _)| path.display().to_string()).collect();
    all.push((file.to_owned(), (markdown.text + "\n").into_bytes()));
    if !folder.as_os_str().is_empty() {
        fs::create_dir_all(folder).map_err(|e| failed(format!("cannot create {}: {e}", folder.display())))?;
    }
    let mut made = Vec::new();
    if let Err(failure) = all.iter().try_for_each(|(path, content)| place(path, content, &mut made)) {
        for path in made {
            fs::remove_file(path).map_err(|e| failed(format!("cannot remove {}: {e}", path.display())))?;
        }
        return Err(failure);
    }

    let mut out = format!("\n{what} ({format}): saved to {}\n", file.display());
    let not_saved = "Images not saved, as only attached SVG, PNG, JPEG, GIF, WebP and BMP files up to 64 MB with a valid \
                     file name can be";
    let as_blocks = "Images saved as the code blocks that they are drawn from";
    for (what, names) in [("Images", saved), (as_blocks, blocks), (not_saved, left)] {
        if !names.is_empty() {
            out += &format!("{what}: {}\n", names.join(", "));
        }
    }
    Ok(out)
}

/// What the text of a body is, and what it does not show.
pub fn format(body: &Converted) -> String {
    let mut out = "Markdown".to_owned();
    if body.text.as_bytes().windows(2).any(|pair| pair[0] == b'\\' && pair[1].is_ascii_punctuation()) {
        out += ", where \\ before a symbol outside code is an escape and not part of the text";
    }
    if !body.lost.is_empty() {
        out += &format!("; simplified: {}; --json has the original, but no write takes it", body.lost);
    }
    out
}

/// The attachment, if it can have a file of its own name and a write takes that file.
///
/// The name comes from the server: it must not lead to another folder, hide the file, or have a character that a URL or
/// a file system takes for something else.
fn image(name: &str, download: impl Fn(&str) -> Result<Option<Vec<u8>>, Failure>) -> Result<Option<Vec<u8>>, Failure> {
    let is_bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    if !has_image_ending(name) || name.starts_with('.') || name.contains(is_bad) || name.len() > 255 {
        return Ok(None);
    }
    match download(name) {
        // The login page of a proxy is no image.
        Ok(content) => Ok(content.filter(|content| is_image(content))),
        Err(failure) if failure.code == Failure::NOT_FOUND => Ok(None),
        Err(failure) => Err(failure.and(&format!("the image {name} is missing, so nothing was saved"))),
    }
}

/// Makes the file, unless it is there with this content. It appears with all its content at once, as another atldc may
/// save the same image at the same time.
fn place<'a>(path: &'a Path, content: &[u8], made: &mut Vec<&'a Path>) -> Result<(), Failure> {
    let mut number = 0;
    let (part, file) = loop {
        let part = path.with_file_name(format!(".atldc-{}-{number}", std::process::id()));
        match fs::File::create_new(&part) {
            // Of an atldc that was killed, or of one in another container.
            Err(e) if e.kind() == ErrorKind::AlreadyExists => number += 1,
            file => break (part, file),
        }
    };
    let written = file.and_then(|mut file| file.write_all(content));
    let written = written.and_then(|()| fs::hard_link(&part, path));
    let removed = fs::remove_file(&part);
    match written.and(removed) {
        Ok(()) => made.push(path),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            // A pipe would block the read.
            let is_file = path.metadata().is_ok_and(|found| found.is_file());
            if !is_file || fs::read(path).map_or(true, |found| found != content) {
                return Err(taken(path));
            }
        }
        Err(e) => return Err(failed(format!("cannot write {}: {e}", path.display()))),
    }
    Ok(())
}

fn taken(path: &Path) -> Failure {
    Failure::refused(format!("{} exists already; atldc overwrites no file", path.display()))
}

fn failed(message: String) -> Failure {
    Failure::new(Failure::OTHER, message)
}
