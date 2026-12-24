# minifly: build plan

minifly is a command line tool that makes PNG and JPEG files smaller, in place, without a web service.
It replaces [tinicly](https://github.com/samuelcolvin/tinicly), which sends each image to tinify.com and so needs an API
key, has a monthly quota, and is slow on a poor connection.

This plan is for the agent building it. Decisions marked **settled** come from measurements or from Samuel; don't
reopen them without asking. Anything else is a starting point, so change it if the code shows a better way and say so
in your final summary.

## Limits on this work

- Work only in `~/code/minifly`. Create the git repository there and commit locally as you go, in small commits.
- Do not create a GitHub repository, push, or publish to PyPI, crates.io or Homebrew.
- Never run minifly on real files in place while testing. Copy images to a temporary directory first.
- Don't add options, formats or dependencies that this plan does not list. "Later" at the end lists what to leave out.

## Behaviour

```bash
minifly <path>          # minify one file, or every image under a directory
minifly --check <path>  # change nothing, exit 1 if any image is not minified
```

It should feel like tinicly (`tinicly/__main__.py` in the repository above is short, read it first).

- A directory is searched for `.png`, `.jpg` and `.jpeg`, in any case. Use the `ignore` crate so `.gitignore` is
  respected and hidden files are skipped, including outside a git repository (`require_git(false)`). Don't follow
  symlinks found in the search.
- The format comes from the file's first bytes, never its extension. We have a real `.jpg` that contains WebP.
- Images are processed in parallel with `rayon`.
- One failure never stops the other files.

Output is one line for each file, then a summary:

```text
already minified: img/logo.png
     minified ok: img/photo.jpg (↓ 48%)
         skipped: img/odd.jpg (WebP data)
          failed: img/broken.png (<reason>)

✅ 1 file already minified, 1 minified, 1 skipped, 1 failed
```

Use ❌ in the summary when the exit code is 1. With `--check`, print only the files that are not minified (and any
skipped or failed), then a summary that says to run `minifly <path>`.

| Exit code | When                                                                                                       |
| --------- | ---------------------------------------------------------------------------------------------------------- |
| 0         | everything is minified, or was skipped as unsupported during a directory search                            |
| 1         | a file failed, the path doesn't exist, a file named directly is unsupported, or `--check` found work to do |
| 2         | bad arguments (clap's default)                                                                             |

## When an image counts as minified

Check in this order, stopping at the first match. The first two need no decoding, so a second run is fast.

1. It has a valid minifly tag (below).
2. It is a PNG with a palette (IHDR colour type 3). This is tinicly's check, and it covers files TinyPNG has done.
   JPEG has no equivalent sign.
3. Compressing it in memory saves less than 5%. The file is left exactly as it is, with no tag added, so it doesn't show
   up as a change in git.

Otherwise it is not minified: write the result, or report it with `--check`. All of this is one function shared by both
modes, so `--check` always passes straight after a run.

## The tag (**settled**)

A text tag in the image's own metadata, not EXIF:

```text
minifly:1 h=9f3ac2e1b04d77aa
```

- `1` is the version of the tag format.
- `h` is XXH3-64 (`xxhash-rust`, feature `xxh3`, seed 0), as 16 lowercase hex digits, of the whole file with the
  tag's chunk or segment removed. If an editor changes the image but keeps the tag, the hash no longer matches and the
  tag is ignored. This matters: without it an edited image would be skipped for ever.
- PNG: a `tEXt` chunk with keyword `minifly` and text `1 h=...`, immediately before `IEND`. Remember the CRC.
- JPEG: a `COM` segment holding the full string, after the leading `APPn` segments. JFIF requires `APP0` to come first.
- Before writing a tag, remove any existing minifly tag, so there is never more than one.
- A tag with an unknown version, or that doesn't parse, is ignored.
- If the compression settings change in a later release, a valid old tag still means minified. Recompressing a JPEG
  loses quality each time, which is the main reason for the tag.

Parse chunks and segments by hand in one small module. Treat the bytes as hostile: every length is checked, and a
truncated file is an error, not a panic.

## Compression (**settled**)

### PNG

1. Decode with `png`, expanding to 8 bit RGBA (`EXPAND | ALPHA | STRIP_16`). That yields RGBA or grey+alpha; handle both.
2. Quantize with `imagequant`: quality 65 to 85, speed 3, gamma 0.0 (sRGB), dithering level 1.0.
3. If imagequant returns `QualityTooLow`, skip quantizing and only optimize losslessly.
4. Pass the palette and indices straight to `oxipng::RawImage` with `ColorType::Indexed`, preset 4. There is no need to
   encode a PNG in between. For the lossless route use `oxipng::optimize_from_memory`.
5. Keep the chunks that change how the image looks: `iCCP`, `sRGB`, `gAMA`, `cHRM`, and orientation from `eXIf`. Drop
   the rest.

Animated PNGs (an `acTL` chunk) are skipped as unsupported: quantizing would drop every frame but the first.

### JPEG

1. Decode and encode with `mozjpeg`, quality 75, otherwise its defaults (progressive, trellis, 4:2:0 colour).
2. Keep greyscale images greyscale.
3. CMYK, YCCK and 12 bit files are skipped as unsupported.
4. Keep the ICC profile and the EXIF orientation, and drop all other metadata, including GPS position. For orientation,
   write a minimal EXIF block holding only that one tag. Losing it would turn phone photos on their side.

Two traps in `mozjpeg` 0.10.13:

- Its errors are panics. Wrap each call in `std::panic::catch_unwind`, silence the default panic message, and never set
  `panic = "abort"` in a profile.
- `write_icc_profile` numbers its segments from 0, but the ICC specification numbers them from 1. Copy the original
  `APP2` ICC segments with `write_marker` instead.

### Writing

Write to a temporary file in the same directory, copy the original's permissions, then rename it over the original, so
an interrupted run never leaves half an image. If the path is a symlink named directly, resolve it first.

## Why these libraries

Measured on 2026-12-24 with images from Samuel's repositories. Quality is the median SSIMULACRA2 score, where 100 is
identical. TinyPNG's own output for the same inputs is the baseline.

| PNG, 50 images, 48.1 MB     | Size after | Quality |
| --------------------------- | ---------- | ------- |
| TinyPNG                     | 13.5 MB    | 80.2    |
| pngquant 65-85, then oxipng | 11.5 MB    | 78.8    |
| oxipng alone                | 36.6 MB    | 100     |

| JPEG, 64 images, 7.9 MB | Size after | Quality |
| ----------------------- | ---------- | ------- |
| TinyPNG                 | 4.0 MB     | 71.3    |
| MozJPEG quality 75      | 4.1 MB     | 76.9    |

The Rust quantizers, each followed by oxipng preset 4:

| Images         | Library     | Licence           | Size after | Median | Worst |
| -------------- | ----------- | ----------------- | ---------- | ------ | ----- |
| 31 transparent | imagequant  | GPL-3.0-or-later  | 7.93 MB    | 78.6   | 64.7  |
| 31 transparent | color_quant | MIT               | 8.08 MB    | 76.1   | 33.5  |
| 19 opaque      | imagequant  | GPL-3.0-or-later  | 3.69 MB    | 78.9   | 69.4  |
| 19 opaque      | quantette   | MIT or Apache-2.0 | 4.51 MB    | 85.6   | 72.8  |

quantette does well on opaque images but has no support for transparency, and most of our images are transparent
cut-outs. color_quant's worst case is visibly bad. So minifly uses imagequant, which makes it **GPL-3.0-or-later**.
Keep the call to imagequant in one function in its own module, so it can be replaced if the licence becomes a problem.

jpegli did slightly better than MozJPEG, but its permissively licensed Rust bindings are from April 2024 and the newer
ones are AGPL.

## Project setup

Edition 2024, one binary crate, `publish = false` (another project owns `minifly` on crates.io), version 0.1.0,
licence `GPL-3.0-or-later` with the full text in `LICENSE`.

Dependencies: `clap` (derive), `ignore`, `imagequant`, `mozjpeg`, `oxipng` (no default features; `parallel` and
`zopfli`), `png`, `rayon`, `rgb`, `tempfile`, `thiserror` or `anyhow`, `xxhash-rust`. Use current versions.
`mozjpeg` builds C code; on x86-64 it also needs `nasm`.

Use the lint settings from [nauth](https://github.com/samuelcolvin/nauth) (**settled**). They are copied here because that
repository is private; `gh` on this machine can read it if you want to see how it is laid out.

`Cargo.toml`:

```toml
[lints.rust]
unsafe_code = "forbid"

[lints.clippy]
pedantic = { level = "deny", priority = -1 }
# Deliberate exceptions to pedantic:
# - every public function in a binary crate's internals returning Result would need an "# Errors" section
missing_errors_doc = "allow"
missing_panics_doc = "allow"
# - #[must_use] on every getter adds noise without catching bugs here
must_use_candidate = "allow"
# - modules are named for what they hold
module_name_repetitions = "allow"
# - the CLI dispatcher is a long list of cases, clearer in one place
too_many_lines = "allow"
struct_excessive_bools = "allow"
# - doc comments are prose; backticking every name hurts reading
doc_markdown = "allow"
# - a match with two arms often reads better than if-let-else, when both arms do real work
single_match_else = "allow"
many_single_char_names = "allow"
unwrap_used = "deny"
dbg_macro = "deny"
print_stdout = "deny"
print_stderr = "deny"

[profile.release]
# speed matters more than size here, and mozjpeg's C code is compiled at this level too
opt-level = 3
lto = "fat"
codegen-units = 1
strip = "symbols"
```

`clippy.toml`:

```toml
allow-unwrap-in-tests = true
allow-print-in-tests = true
allow-expect-in-tests = true
```

`rustfmt.toml`:

```toml
max_width = 120
use_small_heuristics = "Max"
```

Don't add `#[allow]` to get past a lint without a comment saying why. Because `println!` is denied, print through one
small helper that writes to a locked stdout and treats a closed pipe as a normal exit.

Suggested layout:

| File                        | Holds                                                                     |
| --------------------------- | ------------------------------------------------------------------------- |
| `src/main.rs`               | arguments, exit code                                                      |
| `src/run.rs`                | file search, parallel run, output, atomic write                           |
| `src/minify.rs`             | the shared "is it minified, and if not what is the result" function       |
| `src/tag.rs`                | reading, writing and removing the tag; PNG chunk and JPEG segment parsing |
| `src/png.rs`, `src/jpeg.rs` | compression for each format                                               |
| `src/quantize.rs`           | the one call into imagequant                                              |

Also add:

- A `Makefile` in nauth's style: `install`, `format`, `lint` (`cargo fmt --check`, clippy on all targets with
  `-D warnings`, `cargo deny check`), `test` (`cargo nextest run`), `build-py`, `all` and `help`.
- `deny.toml` with an explicit list of licences.
- `pyproject.toml` for maturin with `bindings = "bin"`, so `uvx minifly` can work once it is published. Build the wheel
  locally (`uvx maturin build --release`) to prove it works. Don't publish it.
- `README.md`: what it does, usage, how the tag works, what metadata is dropped, the licence. Plain and short.
- `AGENTS.md`: commands, layout and rules, also short.

## Tests

Generate small images in code instead of committing large files. Every item here needs a test:

- **Tag:** round trip for both formats; found again after writing; ignored when a pixel byte, a metadata byte or the hash
  changes; only one tag after tagging twice; unknown version ignored; the tagged file still decodes to the same pixels.
- **Hostile input:** truncated and garbage files, a segment length running past the end, a PNG with no `IEND`. No panics.
- **Second run:** run twice and the second run changes no bytes; `--check` passes after a run and fails before it.
- **Skipping:** palette PNG, saving under 5% (file and modification time unchanged), WebP named `.jpg`, animated PNG,
  CMYK JPEG.
- **Fidelity:** transparency survives, including partly transparent pixels; greyscale stays greyscale; 16 bit PNG works;
  EXIF orientation survives while GPS is removed; an ICC profile spanning two segments survives with correct numbering.
- **Command line:** directory search, `.gitignore`, uppercase extensions, one broken file among good ones, each exit
  code, file permissions kept, no temporary files left behind after a failure.

Then try it on real images: copy a selection of PNGs and JPEGs from projects in `~/code` into a temporary directory, run
it, and check the results against the tables above. PNGs should shrink by roughly 70 to 77%. JPEG savings vary a lot with
how compressed the originals already are. Look at several of the results yourself, including one transparent image.

## Order of work

1. Repository, `Cargo.toml`, lints, `Makefile`, licence.
2. `tag.rs` with its tests. It is the part most likely to hide a bug, and it needs none of the image libraries.
3. PNG, then JPEG, then the shared function.
4. File search, output, `--check`, exit codes, atomic writes.
5. README, `AGENTS.md`, the Python wheel, the trial on real images.

## Done when

- `make all` passes with no warnings.
- Every test listed above exists and passes.
- A second run over the real images reports every file as already minified, and is much faster than the first.
- The wheel builds and the binary inside it runs.
- Everything is committed locally, and `git status` is clean.

Finish with a short summary: what works, the measured results on real images, anything that differs from this plan and
why, and anything you were unsure about.

## Later, not now

Options for quality, maximum file size or maximum dimensions; choosing JPEG quality for each image from a visual score;
other formats (WebP, AVIF, GIF); reading from stdin; a pre-commit hook; CI; publishing.
