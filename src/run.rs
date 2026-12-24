//! Finds the images, minifies them in parallel, writes the results and prints what happened to each.

use std::ffi::OsStr;
use std::fmt::Arguments;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use rayon::prelude::*;

use crate::error::Result;
use crate::minify::{Outcome, minify};

const SUCCESS: &str = "✅";
const FAILURE: &str = "❌";

/// What happened to one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    AlreadyMinified,
    /// The file was minified, or with `--check`, would have been.
    Minified,
    Skipped,
    Failed,
}

/// Minifies or checks `path`, which is a file or a directory. Returns whether the exit code should be 0.
pub fn run(path: &Path, check: bool) -> bool {
    let is_dir = match fs::metadata(path) {
        Ok(metadata) => metadata.is_dir(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            print(format_args!("{FAILURE} {} does not exist", path.display()));
            return false;
        }
        Err(error) => {
            print(format_args!("{FAILURE} cannot read {}: {error}", path.display()));
            return false;
        }
    };

    let action = if check { "Checking images are minified" } else { "Minifying images" };
    print(format_args!("minifly v{}. {action}...", env!("CARGO_PKG_VERSION")));

    let statuses: Vec<Status> = if is_dir {
        let (files, search_errors) = find_images(path);
        for error in &search_errors {
            print_file("failed", error);
        }
        let processed = files.par_iter().map(|file| process(file, check));
        processed.chain(rayon::iter::repeat_n(Status::Failed, search_errors.len())).collect()
    } else {
        vec![process(path, check)]
    };

    let count = |status| statuses.iter().filter(|s| **s == status).count();
    let (already, minified) = (count(Status::AlreadyMinified), count(Status::Minified));
    let (skipped, failed) = (count(Status::Skipped), count(Status::Failed));
    let success = failed == 0 && (skipped == 0 || is_dir) && (minified == 0 || !check);

    let icon = if success { SUCCESS } else { FAILURE };
    let files = if already == 1 { "file" } else { "files" };
    let minified_count = match (check, minified) {
        (true, 0) => "no files to minify".to_owned(),
        (true, _) => format!("{minified} not minified"),
        (false, _) => format!("{minified} minified"),
    };
    let skipped = if skipped == 0 { String::new() } else { format!(", {skipped} skipped") };
    let failed = if failed == 0 { String::new() } else { format!(", {failed} failed") };
    print(format_args!("\n{icon} {already} {files} already minified, {minified_count}{skipped}{failed}"));
    if check && minified > 0 {
        print(format_args!("  Run `minifly {}` to minify them", path.display()));
    }
    success
}

/// Finds the files under `directory` that have an image's extension, and the errors from directories that cannot be read.
fn find_images(directory: &Path) -> (Vec<PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    for entry in WalkBuilder::new(directory).require_git(false).build() {
        match entry {
            // a symlink is not a file here, because the search does not follow it
            Ok(entry) if entry.file_type().is_some_and(|kind| kind.is_file()) && has_image_extension(entry.path()) => {
                files.push(entry.into_path());
            }
            Ok(_) => {}
            Err(error) => errors.push(error.to_string()),
        }
    }
    (files, errors)
}

fn has_image_extension(path: &Path) -> bool {
    let extension = path.extension().and_then(OsStr::to_str).unwrap_or_default();
    ["png", "jpg", "jpeg"].iter().any(|known| extension.eq_ignore_ascii_case(known))
}

/// Minifies or checks one file and prints its line. An error is printed too, so that it does not stop the other files.
fn process(path: &Path, check: bool) -> Status {
    let name = path.display();
    match minify_file(path, check) {
        Ok((Outcome::AlreadyMinified, _)) => {
            if !check {
                print_file("already minified", &name.to_string());
            }
            Status::AlreadyMinified
        }
        Ok((Outcome::Minified(_), _)) if check => {
            print_file("not minified", &name.to_string());
            Status::Minified
        }
        Ok((Outcome::Minified(result), original_size)) => {
            // minify returns a result only if it is smaller; adding half of the divisor rounds to the nearest percent
            let saved = ((original_size - result.len()) * 100 + original_size / 2) / original_size;
            print_file("minified ok", &format!("{name} (↓ {saved}%)"));
            Status::Minified
        }
        Ok((Outcome::Unsupported(what), _)) => {
            print_file("skipped", &format!("{name} ({what})"));
            Status::Skipped
        }
        Err(error) => {
            print_file("failed", &format!("{name} ({error})"));
            Status::Failed
        }
    }
}

/// Returns the outcome and the original size, after writing the result unless `check` is set.
fn minify_file(path: &Path, check: bool) -> Result<(Outcome, usize)> {
    let original = fs::read(path)?;
    let outcome = minify(&original)?;
    if let Outcome::Minified(result) = &outcome
        && !check
    {
        replace(path, result)?;
    }
    Ok((outcome, original.len()))
}

/// Writes a temporary file next to `path` and renames it to `path`, so an interrupted run never leaves half an image.
fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    // renaming over a symlink would replace the link and leave the image it points to as it was
    let path = path.canonicalize()?;
    let directory = path.parent().unwrap_or(Path::new("/"));
    let mut file = tempfile::Builder::new().prefix(".minifly-").tempfile_in(directory)?;
    file.write_all(contents)?;
    file.as_file().set_permissions(fs::metadata(&path)?.permissions())?;
    file.as_file().sync_all()?;
    file.persist(&path)?;
    Ok(())
}

/// Prints a file's line, with the label aligned to the longest label, `already minified`.
fn print_file(label: &str, text: &str) {
    print(format_args!("{label:>16}: {text}"));
}

/// Writes a line to stdout. An error is ignored: with `minifly images | head`, the pipe closes before the last line, and
/// the remaining files still have to be minified.
fn print(line: Arguments) {
    let _ = writeln!(io::stdout().lock(), "{line}");
}
