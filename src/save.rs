//! A body as a Markdown file, with the images it shows in files beside it. `--body-file` takes such a file.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Write};
use std::ops::Deref;
use std::path::{Path, PathBuf};

use dc_markup::{Converted, File, Files, has_image_ending, is_image};

use crate::http::Failure;

/// The name of a file that `atldc read` may make. Only `check` and `check_original` give one: users allow `atldc read`
/// without a look at each call, so it must neither change a file nor make one that a program runs.
#[derive(Clone)]
pub struct NewFile(PathBuf);

impl Deref for NewFile {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

/// Refuses what `save` could not write, before a request. Only a new file that ends in .md is made.
pub fn check(file: &Path) -> Result<NewFile, Failure> {
    check_new(file, |ending| ending == "md", "give the name of a Markdown file, such as page.md")
}

/// Endings of files that no program runs or takes for its settings.
const HARMLESS: [&str; 16] =
    ["txt", "md", "log", "csv", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "zip", "gz", "tar", "7z", "bin"];

/// As `check`, for the file of an attachment. Anyone who can write in the wiki chooses what is in it.
pub fn check_original(file: &Path) -> Result<NewFile, Failure> {
    let is_harmless = |ending: &str| {
        HARMLESS.iter().any(|known| known.eq_ignore_ascii_case(ending)) || has_image_ending(&format!("a.{ending}"))
    };
    let advice = format!(
        "add .bin to the name, as a program could run or load such a file; other endings that are taken are those of \
         images and .{}",
        HARMLESS.join(", .")
    );
    check_new(file, is_harmless, &advice)
}

fn check_new(file: &Path, is_taken: impl Fn(&str) -> bool, advice: &str) -> Result<NewFile, Failure> {
    let has_ending = file.extension().and_then(|ending| ending.to_str()).is_some_and(is_taken);
    if !has_ending || file.as_os_str().as_encoded_bytes().ends_with(b"/") {
        return Err(Failure::refused(format!("cannot save to {}; {advice}", file.display())));
    }
    // Also finds a link whose target does not exist.
    if file.symlink_metadata().is_ok() { Err(taken(file)) } else { Ok(NewFile(file.to_owned())) }
}

/// Writes what `copy` gives to the function that it gets to the new `file`. A failure leaves no file behind.
pub fn original(
    file: &NewFile,
    copy: impl FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), Failure>) -> Result<(), Failure>,
) -> Result<(), Failure> {
    make_folder(file.parent().unwrap_or(Path::new("")))?;
    let write = |out: &mut fs::File| copy(&mut |piece| out.write_all(piece).map_err(|e| unwritten(file, &e)));
    if make(file, write)? { Ok(()) } else { Err(taken(file)) }
}

/// Gives the Markdown of a body. Asks the function that it gets for the file of each image.
type Convert<'a> = Box<dyn Fn(Files<'_>) -> Result<Converted, String> + 'a>;

/// A body to save.
pub struct Text<'a> {
    /// The name of the body.
    pub what: String,
    pub file: NewFile,
    pub convert: Convert<'a>,
}

impl Text<'_> {
    fn markdown(&self, image: Files<'_>) -> Result<Converted, Failure> {
        (self.convert)(image).map_err(|e| failed(format!("cannot convert the body: {e}; --json has the original")))
    }

    /// The names of the images that the body shows.
    fn images(&self) -> Result<BTreeSet<String>, Failure> {
        let names = RefCell::new(BTreeSet::new());
        self.markdown(&|name| {
            names.borrow_mut().insert(name.to_owned());
            None
        })?;
        Ok(names.into_inner())
    }
}

/// Writes the texts to their files, which are all in `folder`, and says what was written. `download` gives an attachment by
/// its name, or `None` if it is too large. A failure leaves no file behind.
pub fn save(
    folder: &Path,
    texts: &[Text<'_>],
    download: impl Fn(&str) -> Result<Option<Vec<u8>>, Failure>,
) -> Result<String, Failure> {
    let mut images = BTreeMap::new();
    let mut shown = Vec::new();
    for text in texts {
        let names = text.images()?;
        for name in &names {
            if !images.contains_key(name) {
                images.insert(name.clone(), image(name, &download)?);
            }
        }
        shown.push(names);
    }
    let content = |name: &str| images.get(name).and_then(Option::as_deref);

    let (mut out, mut used, mut files) = (String::new(), BTreeSet::new(), Vec::new());
    for (text, names) in texts.iter().zip(shown) {
        let markdown = text.markdown(&|name| Some(File { path: name.to_owned(), content: content(name)? }))?;
        out += &format!("\n{} ({}): saved to {}\n", text.what, format(&markdown), text.file.display());
        let saved: Vec<_> = markdown.files.iter().map(|name| folder.join(name).display().to_string()).collect();
        let blocks: Vec<_> = markdown.as_code.into_iter().collect();
        let left = names.iter().filter(|name| content(name).is_none());
        let left: Vec<_> = left.map(|name| name.replace(char::is_control, " ")).collect();
        let not_saved = "Images not saved, as only attached SVG, PNG, JPEG, GIF, WebP and BMP files up to 64 MB with a \
                         valid file name can be";
        let as_blocks = "Images saved as the code blocks that they are drawn from";
        for (what, names) in [("Images", saved), (as_blocks, blocks), (not_saved, left)] {
            if !names.is_empty() {
                out += &format!("{what}: {}\n", names.join(", "));
            }
        }
        used.extend(markdown.files);
        files.push((text.file.to_path_buf(), (markdown.text + "\n").into_bytes()));
    }
    let used = images.into_iter().filter(|(name, _)| used.contains(name));
    let mut all: Vec<_> = used.filter_map(|(name, content)| Some((folder.join(name), content?))).collect();
    all.extend(files);
    make_folder(folder)?;
    let mut made = Vec::new();
    if let Err(failure) = all.iter().try_for_each(|(path, content)| place(path, content, &mut made)) {
        for path in made {
            fs::remove_file(path).map_err(|e| failed(format!("cannot remove {}: {e}", path.display())))?;
        }
        return Err(failure);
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

fn make_folder(folder: &Path) -> Result<(), Failure> {
    if folder.as_os_str().is_empty() {
        return Ok(());
    }
    fs::create_dir_all(folder).map_err(|e| failed(format!("cannot create {}: {e}", folder.display())))
}

/// Makes the file, unless it is there with this content.
fn place<'a>(path: &'a Path, content: &[u8], made: &mut Vec<&'a Path>) -> Result<(), Failure> {
    if make(path, |file| file.write_all(content).map_err(|e| unwritten(path, &e)))? {
        made.push(path);
        return Ok(());
    }
    // A pipe would block the read.
    let is_file = path.metadata().is_ok_and(|found| found.is_file());
    let is_same = is_file && fs::read(path).is_ok_and(|found| found == content);
    if is_same { Ok(()) } else { Err(taken(path)) }
}

/// Makes the file with what `write` puts in it, and says if it did: not if there is one. It appears with all its content
/// at once, as another atldc may save the same image at the same time.
fn make(path: &Path, write: impl FnOnce(&mut fs::File) -> Result<(), Failure>) -> Result<bool, Failure> {
    let mut number = 0;
    let (part, file) = loop {
        let part = path.with_file_name(format!(".atldc-{}-{number}", std::process::id()));
        match fs::File::create_new(&part) {
            // Of an atldc that was killed, or of one in another container.
            Err(e) if e.kind() == ErrorKind::AlreadyExists => number += 1,
            file => break (part, file),
        }
    };
    let mut file = file.map_err(|e| unwritten(path, &e))?;
    let made = write(&mut file).and_then(|()| match fs::hard_link(&part, path) {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        linked => linked.map(|()| true).map_err(|e| unwritten(path, &e)),
    });
    let removed = fs::remove_file(&part).map_err(|e| unwritten(path, &e));
    made.and_then(|made| removed.map(|()| made))
}

fn unwritten(path: &Path, error: &std::io::Error) -> Failure {
    failed(format!("cannot write {}: {error}", path.display()))
}

fn taken(path: &Path) -> Failure {
    Failure::refused(format!("{} exists already; atldc overwrites no file", path.display()))
}

fn failed(message: String) -> Failure {
    Failure::new(Failure::OTHER, message)
}
