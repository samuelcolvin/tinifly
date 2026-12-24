//! Runs the `tinimage` binary on images in temporary directories.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use tempfile::TempDir;

// see the comment on the same module in src/main.rs
#[path = "../src/test_images.rs"]
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, dead_code)]
mod test_images;

use test_images as images;

const WEBP: &[u8] = b"RIFF\x24\0\0\0WEBPVP8 ";

/// Runs tinimage in `directory` and returns its exit code and stdout, after checking that stderr is empty.
fn tinimage(directory: &Path, args: &[&str]) -> (i32, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_tinimage")).args(args).current_dir(directory).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stderr), "");
    (output.status.code().unwrap(), String::from_utf8(output.stdout).unwrap())
}

/// Creates a temporary directory with these files, whose names may include directories.
fn directory(files: &[(&str, &[u8])]) -> TempDir {
    let directory = tempfile::tempdir().unwrap();
    for (name, contents) in files {
        let path = directory.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }
    directory
}

fn png() -> Vec<u8> {
    images::photo_png(60, 40)
}

fn jpeg() -> Vec<u8> {
    images::photo_jpeg(120, 90, 98)
}

fn file_count(directory: &Path) -> usize {
    fs::read_dir(directory).unwrap().count()
}

#[test]
fn second_run_changes_nothing_and_check_agrees() {
    let dir = directory(&[("a.png", &png()), ("sub/b.jpg", &jpeg())]);
    let read = || (fs::read(dir.path().join("a.png")).unwrap(), fs::read(dir.path().join("sub/b.jpg")).unwrap());

    let (code, output) = tinimage(dir.path(), &["--check", "."]);
    assert_eq!(code, 1);
    assert!(output.contains("    not minified: ./a.png\n"), "{output}");
    assert!(output.contains("    not minified: ./sub/b.jpg\n"), "{output}");
    assert!(
        output.ends_with("\n❌ 0 files already minified, 2 not minified\n  Run `tinimage .` to minify them\n"),
        "{output}"
    );
    assert_eq!(read(), (png(), jpeg()));

    let (code, output) = tinimage(dir.path(), &["."]);
    assert_eq!(code, 0);
    assert!(output.contains("     minified ok: ./a.png (↓ "), "{output}");
    assert!(output.ends_with("\n✅ 0 files already minified, 2 minified\n"), "{output}");
    let after = read();
    assert!(after.0.len() < png().len() && after.1.len() < jpeg().len());
    assert_eq!((file_count(dir.path()), file_count(&dir.path().join("sub"))), (2, 1));

    let (code, output) = tinimage(dir.path(), &["--check", "."]);
    assert_eq!(
        (code, output.as_str()),
        (0, "tinimage v0.1.0. Checking images are minified...\n\n✅ 2 files already minified, no files to minify\n")
    );

    let (code, output) = tinimage(dir.path(), &["."]);
    assert_eq!(code, 0);
    assert!(output.contains("already minified: ./a.png\n"), "{output}");
    assert!(output.ends_with("\n✅ 2 files already minified, 0 minified\n"), "{output}");
    assert_eq!(read(), after);
}

#[test]
fn search_finds_every_extension_and_skips_hidden_ignored_and_linked_files() {
    let (png, jpeg) = (png(), jpeg());
    let dir = directory(&[
        ("a.PNG", &png),
        ("deep/er/b.JpG", &jpeg),
        ("c.jpeg", &jpeg),
        // the contents decide the format
        ("png-inside.jpg", &png),
        ("notes.txt", &png),
        (".hidden/d.png", &png),
        (".e.png", &png),
        ("ignored/f.png", &png),
        ("g-ignored.png", &png),
        (".gitignore", b"/ignored/\n*-ignored.png\n"),
    ]);
    let outside = directory(&[("h.png", &png)]);
    symlink(outside.path(), dir.path().join("linked")).unwrap();
    symlink(outside.path().join("h.png"), dir.path().join("link.png")).unwrap();

    let (code, output) = tinimage(dir.path(), &["."]);
    assert_eq!(code, 0);
    assert!(output.ends_with("\n✅ 0 files already minified, 4 minified\n"), "{output}");
    for name in ["a.PNG", "deep/er/b.JpG", "c.jpeg", "png-inside.jpg"] {
        assert!(output.contains(&format!("minified ok: ./{name} (")), "{name}: {output}");
    }
    for name in ["notes.txt", ".hidden/d.png", ".e.png", "ignored/f.png", "g-ignored.png", "link.png"] {
        assert_eq!(fs::read(dir.path().join(name)).unwrap(), png, "{name}");
    }
}

#[test]
fn a_broken_file_does_not_stop_the_others() {
    let dir = directory(&[
        ("broken.png", &png()[..500]),
        ("broken.jpg", &jpeg()[..500]),
        ("garbage.png", b"garbage"),
        ("good.png", &png()),
        ("odd.jpg", WEBP),
        ("palette.png", &images::palette_png(20, 20)),
    ]);
    let (code, output) = tinimage(dir.path(), &["."]);
    assert_eq!(code, 1);
    for line in [
        "          failed: ./broken.png (invalid PNG: the file is truncated)\n",
        "          failed: ./broken.jpg (invalid JPEG: the file is truncated)\n",
        "          failed: ./garbage.png (not a PNG or JPEG)\n",
        "         skipped: ./odd.jpg (WebP data)\n",
        "already minified: ./palette.png\n",
    ] {
        assert!(output.contains(line), "{line}{output}");
    }
    assert!(output.ends_with("\n❌ 1 file already minified, 1 minified, 1 skipped, 3 failed\n"), "{output}");
    assert_eq!(file_count(dir.path()), 6, "a temporary file was left behind");
    assert_eq!(fs::read(dir.path().join("broken.png")).unwrap(), png()[..500]);
}

#[test]
fn unsupported_files_only_fail_when_named_directly() {
    let animated = images::animated_png(60, 60);
    let cmyk = images::cmyk_jpeg(60, 60);
    let dir = directory(&[("odd.jpg", WEBP), ("animated.png", &animated), ("cmyk.jpg", &cmyk)]);
    for args in [["."].as_slice(), &["--check", "."]] {
        let (code, output) = tinimage(dir.path(), args);
        assert_eq!(code, 0);
        assert!(output.contains("\n✅ 0 files already minified, "), "{output}");
        assert!(output.ends_with(", 3 skipped\n"), "{output}");
    }
    for (name, contents, reason) in
        [("odd.jpg", WEBP, "WebP data"), ("animated.png", &animated, "animated PNG"), ("cmyk.jpg", &cmyk, "CMYK JPEG")]
    {
        let (code, output) = tinimage(dir.path(), &[name]);
        assert_eq!(code, 1);
        assert_eq!(
            output,
            format!(
                "tinimage v0.1.0. Minifying images...\n         skipped: {name} ({reason})\n\n❌ 0 files already minified, 0 minified, 1 skipped\n"
            )
        );
        assert_eq!(fs::read(dir.path().join(name)).unwrap(), contents);
    }
}

#[test]
fn missing_paths_and_bad_arguments() {
    let dir = directory(&[]);
    assert_eq!(tinimage(dir.path(), &["missing.png"]), (1, "❌ missing.png does not exist\n".to_owned()));
    assert_eq!(
        tinimage(dir.path(), &["."]),
        (0, "tinimage v0.1.0. Minifying images...\n\n✅ 0 files already minified, 0 minified\n".to_owned())
    );
    for args in [[].as_slice(), &["--unknown", "."]] {
        let output = Command::new(env!("CARGO_BIN_EXE_tinimage")).args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
    }
}

#[test]
fn a_file_that_would_save_under_5_percent_is_not_touched() {
    let contents = images::photo_jpeg(120, 90, 70);
    let dir = directory(&[("a.jpg", &contents)]);
    let path = dir.path().join("a.jpg");
    let modified = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options().write(true).open(&path).unwrap().set_modified(modified).unwrap();
    let (code, output) = tinimage(dir.path(), &["a.jpg"]);
    assert_eq!(
        (code, output.as_str()),
        (
            0,
            "tinimage v0.1.0. Minifying images...\nalready minified: a.jpg\n\n✅ 1 file already minified, 0 minified\n"
        )
    );
    assert_eq!(fs::read(&path).unwrap(), contents);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), modified);
}

#[test]
fn permissions_are_kept() {
    let dir = directory(&[("a.png", &png()), ("b.png", &png())]);
    for (name, mode) in [("a.png", 0o604), ("b.png", 0o755)] {
        let path = dir.path().join(name);
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(tinimage(dir.path(), &[name]).0, 0);
        assert!(fs::read(&path).unwrap() != png());
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, mode);
    }
}

#[test]
fn a_symlink_named_directly_stays_a_symlink() {
    let dir = directory(&[("images/a.png", &png())]);
    symlink("images/a.png", dir.path().join("link.png")).unwrap();
    symlink("images", dir.path().join("linked")).unwrap();
    assert_eq!(tinimage(dir.path(), &["link.png"]).0, 0);
    assert!(fs::symlink_metadata(dir.path().join("link.png")).unwrap().is_symlink());
    assert!(fs::read(dir.path().join("images/a.png")).unwrap().len() < png().len());
    let (code, output) = tinimage(dir.path(), &["linked"]);
    assert_eq!(code, 0);
    assert!(output.ends_with("\n✅ 1 file already minified, 0 minified\n"), "{output}");
}

#[test]
fn a_directory_that_cannot_be_written_is_a_failure() {
    let dir = directory(&[("images/a.png", &png())]);
    let images = dir.path().join("images");
    fs::set_permissions(&images, fs::Permissions::from_mode(0o555)).unwrap();
    let (code, output) = tinimage(dir.path(), &["images"]);
    fs::set_permissions(&images, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(code, 1);
    assert!(output.contains("          failed: images/a.png ("), "{output}");
    assert_eq!(fs::read(images.join("a.png")).unwrap(), png());
    assert_eq!(file_count(&images), 1);
}

#[test]
fn a_closed_pipe_does_not_stop_the_run() {
    let files: Vec<(String, Vec<u8>)> = (0..20).map(|i| (format!("{i}.png"), png())).collect();
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, png)| (name.as_str(), png.as_slice())).collect();
    let dir = directory(&files);
    let mut child = Command::new(env!("CARGO_BIN_EXE_tinimage"))
        .arg(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let output = child.wait_with_output().unwrap();
    assert_eq!((output.status.code(), output.stderr.as_slice()), (Some(0), b"".as_slice()));
    assert!(files.iter().all(|(name, png)| fs::read(dir.path().join(name)).unwrap().len() < png.len()));
}
