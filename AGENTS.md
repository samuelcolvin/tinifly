# Agent instructions

minifly is a command line tool that makes PNG and JPEG files smaller in place.
[`README.md`](README.md) is the user documentation; update it in the same change as the behaviour it describes.
[`plan.md`](plan.md) is the original build plan, with the measurements behind the choice of libraries.
Its compression settings are out of date: `src/quantize.rs` and `src/jpeg.rs` have the current ones.

## Commands

```bash
make format    # cargo fmt
make lint      # cargo fmt --check, clippy with -D warnings, cargo deny
make test      # cargo nextest run
make all       # lint and test
make format-md # mdformat; `make lint-md` checks without writing
make build-py  # the PyPI wheel, into ./dist
uvx prek run --all-files  # every hook, as the lint job in CI runs them

cargo nextest run tag::         # the unit tests of one module
cargo nextest run --test cli    # the tests that run the binary
```

## Layout

- `src/main.rs`: arguments and exit code
- `src/run.rs`: file search, parallel run, output, atomic write
- `src/minify.rs`: decides whether an image is minified, and compresses it if not; a run and `--check` share it
- `src/tag.rs`: the tag, and the PNG chunk and JPEG segment parsers
- `src/png.rs`, `src/jpeg.rs`: compression for each format
- `src/quantize.rs`: the only call into imagequant
- `src/exif.rs`: reads the EXIF orientation and writes a block with nothing else
- `src/test_images.rs`: generates images for the unit tests and `tests/cli.rs`

## Rules

- Never run minifly on real files in place while testing. Copy them to a temporary directory first.
- Don't change the tag format, or what the hash covers, without a new tag version.
  An image whose tag is no longer recognised is compressed again, and a JPEG loses quality each time.
- Before changing a constant in `src/quantize.rs` or `src/jpeg.rs`, compare the file size with TinyPNG's at the same
  SSIMULACRA2 score, on many images, and look at the results. The score does not notice all banding in gradients.
- `--check` must pass straight after a run, so both use `minify::minify`.
- Image files are untrusted: check every length, and return an error instead of panicking.
- mozjpeg reports errors by panicking. Call it only from inside `minify::minify`, which catches panics, and never set
  `panic = "abort"`.
- Ask before adding an option, a format or a dependency.
- `println!` and `unwrap` are denied outside tests. Print with `print` in `src/run.rs`.
- An `#[allow]` needs a comment that says why.
- Generate images for tests in code. Don't commit image files.

## CI

`.github/workflows/ci.yml` is the only workflow.
It lints, tests on Linux and macOS, tests the `rust-version` in `Cargo.toml`, and builds the source distribution.
On a push to `main`, or a pull request with the `Full Build` label, it also builds the wheels and runs the binary in each.
The `check` job passes when `lint`, `test` and `build-sdist` pass.

Pushing a tag that matches the version in `Cargo.toml` runs `release-pypi` and then `release-crates`.
Both use trusted publishing through the GitHub environments of the same names, so the repository holds no token.
The package is `minifly` on PyPI and `minifly-images` on crates.io, where another project owns `minifly`.

mozjpeg's SIMD code for x86-64 needs `nasm`, so each x86-64 job installs it.
Actions are pinned to a commit hash with the version in a comment.
