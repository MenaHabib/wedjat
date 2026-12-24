# Wedjat: fast file search for Windows and Linux

**Find files by name and by what is inside them.** Wedjat searches the text of Word, Excel, PowerPoint and PDF files,
Outlook mail, ZIP archives, source code and even scanned pages, and shows every match in its place. It runs on your own
computer, sends nothing about you, your files or your searches anywhere, and is free and open source.

![Wedjat with search results on the left and the matching lines of a PDF file on the right](assets/readme/search.png)

- **Search inside documents:** Office, OpenDocument, PDF, RTF, EPUB and more, without opening them.
- **Search mail and archives:** Outlook PST, OST and MSG files, EML, MBOX, ZIP, 7z and TAR, with attachments.
- **Search scans and pictures** with text recognition (OCR), in English, Arabic and many other languages.
- **Search programs, databases and raw images** of disks and memory for text or exact bytes, with their places.
- **Ask precisely:** wildcards, regular expressions, AND, OR and NOT, words near each other, dates and sizes.
- **See the matches:** marked lines, whole files, and PDF pages as they really look.
- **Fast without an index,** and faster still with one, for folders that you search often.

![A PDF page in Wedjat with the found words marked](assets/readme/pdf-pages.png)

Wedjat is written in Rust. It is named after the wedjat, the ancient Egyptian Eye of Horus, whose name means "the whole
one".

> **Status: beta.** All features planned for version 1.0 work, apart from a few listed in
> [docs/ROADMAP.md](docs/ROADMAP.md). Windows and Linux come first; macOS follows.

## Download

Get Wedjat from the [releases page](https://github.com/MenaHabib/wedjat/releases): an installer or a ZIP file for Windows
10 and 11, and `.deb`, `.rpm` and `.tar.gz` packages for Linux. Each release says which file is for whom.

Windows shows a warning when you start the installer, because it has no paid signature: choose "More info", then "Run
anyway". See [Verifying downloads](#verifying-downloads) for checking that a file is really from this project.

## Features in detail

- **Speed first.** Parallel directory walking and multi-threaded content matching, with results streamed to the UI
  while the search runs.
- **Powerful criteria.** Wildcard, regular-expression (Perl-style and classic), Boolean (`AND`/`OR`/`NOT`, `NEAR`,
  `FUZZY`, `LINERANGE`, `REGEX`), whole-word, fuzzy and file-digest expressions; several locations with exclusions,
  folder filters and list files; fixed and relative dates; size and attribute filters.
- **Inside documents.** Office (current and legacy formats), OpenDocument, PDF, RTF, EPUB, MOBI, OneNote, EXIF,
  archives (ZIP/7Z/TAR/GZ/BZ2/XZ) and email (PST, MSG, EML, MBOX), with optional OCR and a text cache.
- **Review results fast.** Highlighted matches with surrounding lines, a file viewer with a second search, previews,
  an image gallery, per-column filters, favourites, search history and refining within results.
- **Share results.** Reports, printing, CSV/HTML/text/tab-separated/XML export, custom XSLT formats, and copying found
  files to a folder or ZIP.
- **Optional indexing** for instant repeat searches.
- **Windows and Linux** (macOS to follow), with a desktop app, console tools and a C API.

The full feature checklist is in [docs/FEATURES.md](docs/FEATURES.md).

## Desktop app

```bash
wedjat
```

Optionally pre-fill a search and start it: `wedjat --name "*.rs" --text "unsafe" --start ~/projects`.

## Command-line example

```bash
wedjat-cli ~/projects skip:target -n "*.rs" -t "unsafe AND NOT test" -C 1
```

Run `wedjat-cli --help` for every option.

## Indexes

An index makes repeat searches of the same folders faster. It picks the files worth reading, and the search then checks
them, so every result is a real match. Files that changed since the index was updated, and files whose words it does
not hold (binary and very large ones), can be missed. Wedjat says how many of the latter there are, and
`--index-check-all` searches them too.

```bash
wedjat-idx create docs ~/Documents
```

```bash
wedjat-cli --index docs ~/Documents -t "invoice AND paid"
```

```bash
wedjat-idx update docs
```

In the desktop app, use Tools → Indexes… to create and manage indexes, and Tools → Index search… for results as you
type. Run `wedjat-idx --help` for every command.

## Text recognition

Text recognition (OCR) in pictures and scanned PDFs uses the free [Tesseract](https://github.com/tesseract-ocr/tesseract)
program. It comes with Wedjat on Windows; on Linux and macOS, install it and Wedjat finds it. Turn it on under More
options → Text recognition, or with `--ocr` (see `wedjat-cli --list-ocr-langs`).

## More

- [docs/GUIDE.md](docs/GUIDE.md): the user guide.
- [docs/API.md](docs/API.md): the C API, the .NET wrapper, script filters and converter programs.
- [docs/ADMINISTRATION.md](docs/ADMINISTRATION.md): data folders, portable mode, policies and file manager menus.

## Building from source

Requires a recent stable Rust toolchain (see `rust-version` in `Cargo.toml`).

```bash
cargo build --release
```

```bash
cargo test --workspace
```

## Verifying downloads

Release files on GitHub Releases come with a `SHA256SUMS` file, signed with the Wedjat release key:

- Key: `Wedjat Release Signing (Mena Nabil Habib)` (Ed25519)
- Fingerprint: `CF08 1BC7 6573 C725 96D4  0EB9 7B4B 1E5C 8BA9 F599`
- Public key: `wedjat-release-public-key.asc` in each release, or [docs/release-signing-key.asc](docs/release-signing-key.asc)
  here

Import the key once, check that its fingerprint matches the one above, then verify the checksum file and your download:

```bash
gpg --import wedjat-release-public-key.asc
```

```bash
gpg --fingerprint CF081BC76573C72596D40EB97B4B1E5C8BA9F599
```

```bash
gpg --verify SHA256SUMS.asc SHA256SUMS
```

```bash
sha256sum --check --ignore-missing SHA256SUMS
```

On Windows, instead of the last command, compare the checksum of your download with its line in `SHA256SUMS`:

```powershell
Get-FileHash wedjat-*-setup.exe
```

## License

Wedjat is free and open-source software under the [GNU Affero General Public License v3.0 only](LICENSE)
(`AGPL-3.0-only`). You may use it for any purpose, also in a company, and change and share it. If you distribute Wedjat or
a changed version, or let people use a changed version over a network, you must make the complete corresponding source
code available to them under the same license.

Copyright (C) 2026 Mena Nabil Habib.

The name "Wedjat" and the project's logos are covered by [TRADEMARKS.md](TRADEMARKS.md), not by the software license.

## Contributing

Contributions are welcome, under the same license as the project. See [CONTRIBUTING.md](CONTRIBUTING.md).
