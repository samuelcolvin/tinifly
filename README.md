# tinimage

Tinimage (pronounced "Tiny image") is a command line tool that makes PNG and JPEG files smaller, in place, on your own
machine.
It replaces [tinicly](https://github.com/samuelcolvin/tinicly), which sends each image to tinify.com and needs an
API key.

On 60 PNGs and 60 JPEGs from real projects it made the PNGs 68% smaller and the JPEGs 46% smaller in total.

## Usage

```bash
tinimage <path>          # minify one file, or every image under a directory
tinimage --check <path>  # change nothing, exit 1 if any image is not minified
```

```text
tinimage v0.1.0. Minifying images...
already minified: img/logo.png
     minified ok: img/photo.jpg (↓ 48%)
         skipped: img/odd.jpg (WebP data)
          failed: img/broken.png (invalid PNG: the file is truncated)

❌ 1 file already minified, 1 minified, 1 skipped, 1 failed
```

A directory is searched for `.png`, `.jpg` and `.jpeg` files, in any case.
Hidden files and files that `.gitignore` excludes are left out, and symlinks are not followed.
The first bytes of a file decide its format, not its extension.

Animated PNGs, CMYK JPEGs, JPEGs that are not 8 bit, and other formats are skipped.

| Exit code | When                                                                                              |
| --------- | ------------------------------------------------------------------------------------------------- |
| 0         | every image is minified, or was skipped during a directory search                                 |
| 1         | a file failed, a path is missing or unsupported, or `--check` found an image that is not minified |
| 2         | the arguments are wrong                                                                           |

## Compression is lossy

tinimage overwrites the original, so keep a copy, for example in git, if you need the full quality.

- **PNG:** reduced to a palette of at most 256 colours with [imagequant](https://github.com/ImageOptim/libimagequant),
  then optimized with [oxipng](https://github.com/oxipng/oxipng).
  An image that would look too different with 256 colours is only optimized, which loses nothing.
- **JPEG:** encoded again with [MozJPEG](https://github.com/mozilla/mozjpeg) at quality 75.
  The colour is stored at half the resolution, unless the image has fine coloured details that would blur.

## How tinimage recognises a minified image

tinimage writes a tag to the metadata of each image it minifies:

```text
tinimage:1 h=9f3ac2e1b04d77aa
```

`1` is the version of the tag format, and `h` is the XXH3-64 hash of the file without the tag.
In a PNG the tag is a `tEXt` chunk, and in a JPEG a `COM` segment.
If the file changes, the hash no longer matches and tinimage compresses the image again.

An image is left exactly as it is if any of these is true:

- it has a valid tag
- it is a PNG with a palette, which includes files from TinyPNG
- compressing it would save less than 5%

## Metadata

tinimage keeps the ICC profile and the EXIF orientation, and for a PNG also `sRGB`, `gAMA` and `cHRM`.
It drops all other metadata, including the GPS position, camera details, copyright and comments.

## Build

```bash
cargo install --path .
```

This builds MozJPEG, so it needs a C compiler, and on x86-64 also `nasm`.
`make help` lists the commands for development.

## Licence

GPL-3.0-or-later, because imagequant is. See [LICENSE](LICENSE).
