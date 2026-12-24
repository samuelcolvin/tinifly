//! The error type for one image. Its message is printed on that image's `failed` line.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    /// The chunks or segments cannot be parsed.
    #[error("invalid {format}: {problem}")]
    Malformed { format: &'static str, problem: &'static str },
    #[error("not a PNG or JPEG")]
    UnknownFormat,
    #[error("cannot decode PNG: {0}")]
    PngDecode(#[from] png::DecodingError),
    #[error("cannot reduce colours: {0}")]
    Quantize(#[from] imagequant::Error),
    #[error("cannot write PNG: {0}")]
    PngEncode(#[from] oxipng::PngError),
    /// A panic in an image library, which is how mozjpeg reports every error.
    #[error("{0}")]
    Panic(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
