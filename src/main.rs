//! The `minifly` command: its arguments and exit code.

mod error;
mod exif;
mod jpeg;
mod minify;
mod png;
mod quantize;
mod run;
mod tag;
// numeric casts in the image generators cannot overflow for the sizes the tests use, and tests/cli.rs uses other
// functions of this file than the unit tests do
#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss, dead_code)]
mod test_images;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

/// Make PNG and JPEG files smaller, in place
#[derive(Parser)]
#[command(name = "minifly", version)]
struct Args {
    /// An image, or a directory to search for images
    path: PathBuf,
    /// Change nothing, and exit with 1 if any image is not minified
    #[arg(long)]
    check: bool,
}

fn main() -> ExitCode {
    let args = Args::parse();
    // minify::minify reports a panic in an image library as that file's error, so don't print it as well
    std::panic::set_hook(Box::new(|_| {}));
    // A worker waiting for part of an image to compress can start on another file, on the same stack.
    // The default of 2 MB could run out in a large directory. An error means the pool is already running.
    let _ = rayon::ThreadPoolBuilder::new().stack_size(16 * 1024 * 1024).build_global();
    if run::run(&args.path, args.check) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
