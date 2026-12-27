# Wedjat roadmap

## Decisions

| Topic | Decision |
|---|---|
| Platforms | Windows 10+, macOS 12+, current Ubuntu LTS |
| GUI | egui (eframe + egui_extras virtualized tables) |
| License | AGPL-3.0-only; contributions under the same license |
| Scope | The full feature set in [FEATURES.md](FEATURES.md), indexing included |
| Distribution | GitHub Releases, artifacts GPG-signed with the maintainer's key: a Windows installer (NSIS) and ZIP, macOS disk images, `.deb`, `.rpm` and `.tar.gz`. No paid code-signing certificates, so Windows and macOS warn at the first start |
| Languages | English only for 1.0. The texts are not prepared for translation yet; that comes with more languages |
| Telemetry | None. If the user agrees, the app looks for new versions on GitHub once a week, and sends nothing else |
| Archives | ZIP/JAR, 7Z, TAR, GZ, BZ2, XZ. RAR is not in official builds (the unrar library's license is non-free) |
| PDF | `hayro`, a PDF renderer in Rust, for text, scanned pages and page pictures; no separate library to ship. It replaced the plan for pdfium after a comparison over 299 PDFs with text: it found 95 % of the words that a reference converter finds (the reader before it 74 %) and crashed on none of 1,133 files |
| Scripting | Lua 5.4 (mlua), without functions that load code, catch errors or reach outside, and with Wedjat's own pattern matching so that a time limit always works. Picked by benchmark in M9: Lua 5.4, LuaJIT and Luau were within 2x of each other for filter calls; Lua 5.4 builds reliably on every target |
| API | `wedjat-core` Rust crate, a stable C ABI with a C# wrapper, external converter plug-ins; Python bindings after 1.0 |

## Workspace layout

```
crates/
  wedjat-core      criteria model, orchestrator, batched result channel, statistics, cancellation
  wedjat-expr      wildcard, Boolean, location and relative date parsers
  wedjat-walk      parallel traversal, filters, symlink policy, long paths, virtual folders
  wedjat-match     content matching (classic and Perl-style regex), fuzzy, encodings, hashing
  wedjat-extract   document, archive and email extractors, isolated in a separate process
  wedjat-cache     compressed text cache
  wedjat-pdf       PDF text with places, pictures of PDF pages
  wedjat-ocr       Tesseract OCR (optional component)
  wedjat-index     tantivy indexes, groups, scheduler, monitor, shared stores
  wedjat-report    exporters, XSLT, reports, copying found files
  wedjat-container archives and mail as folders
  wedjat-script    Lua hooks
  wedjat-ffi       C ABI (+ bindings/dotnet)
  wedjat-mtp       phones and media devices (Windows)
  wedjat-update    finding, downloading and verifying new versions
apps/
  wedjat           GUI, with its settings, history, favourites and saved tabs
  wedjat-cli       console tool
  wedjat-idx       index console tool
  wedjat-reader    helper that reads documents in a separate process
```

## Milestones

A tick means that the milestone's main work is built. What is still open is named with it, and unticked in
[FEATURES.md](FEATURES.md). Everything was tried on Linux, and the Windows programs with Wine and on real Windows. The
automatic tests pass on Windows and Linux.

- [x] **M0 Foundation:** licensing (AGPL, trademarks), contribution and security policies, CI on
  Windows/macOS/Linux (for every change; macOS by hand), dependency license gate, signed release
  workflow, workspace skeleton.
- [x] **M1 Engine + CLI:** traversal; every file-name and content expression type and operator; location syntax; date,
  size and attribute filters; encodings; scheduling methods; threading; statistics; the command-line tool.
- [x] **M2 GUI core:** search bar with name, text and locations; options drawer; search tabs; result table with
  sorting, per-column filters and file-type icons; detail pane (matches, viewer, overview) shown on selection; file
  viewer with a second search and an overview bar; history; light and dark themes; GPU rendering with an OpenGL
  fallback.
- [x] **M3 Documents:** Word, Excel and PowerPoint (current and 97–2003 formats), OpenDocument, PDF, RTF, HTML
  (text only, optional), EPUB, MOBI, OneNote, image metadata; raw-data fallback; readers isolated in a helper
  process (optional, with a time limit); compressed text cache; formats switchable one by one; documents shown as
  text with highlights in the viewer; image gallery; PDF pages as
  they look. Still open: the same for other documents.
- [x] **M4 Archives + email:** archives as virtual folders, copying out of archives, PST/MSG/EML/MBOX with attachments.
- [x] **M5 Productivity:** favourites, back/forward through searches, refining within results, saved tabs,
  assistants, term colours, syntax colouring, themes, a new search from selected text.
- [x] **M6 Output:** export formats and encodings, XSLT, the reports, printing and preview, copying found files.
- [x] **M7 Indexing:** indexes and groups, scheduler and monitor, shared indexes, an indexes window, index search
  interface, `wedjat-idx`. Still open: trying shared indexes on a real network share.
- [x] **M8 OCR:** Tesseract component, languages, OCR cache, skipping PDFs that already have text.
- [x] **M9 Integration:** shell integration on each OS, alerts, external editors, Lua hooks, policies, single instance,
  portable mode, C ABI + C# wrapper, converter plug-ins, Windows portable-device (MTP) search.
  Still open: trying MTP with a real device, and the Finder integration on a Mac.
- [x] **Review:** data loss, security, wrong results and window freezes found in a review of M1–M9, corrected.
- [x] **M10 Release 1.0** (Windows and Linux)
  - [x] One full run of the automatic tests on Windows, macOS and Linux (2026-12-22)
  - [x] Trying the installer, an update, searches, network folders and long paths on real Windows. The release workflow
    does this for every release (`packaging/windows/try.ps1`), before the draft is made
  - [x] What is still open in [FEATURES.md](FEATURES.md) is left for later versions
  - [x] Installers and packages (`packaging/`), with the licences of all libraries
  - [x] Trial of the release workflow for Windows and Linux, Intel/AMD and ARM (2026-12-22, nothing published)
  - [x] The first beta, 1.0.0-beta.1, for Windows and Linux (2026-12-23). For the next version: set it with
    `packaging/version.py`, write its part in `CHANGELOG.md`, run the release workflow with "publish", read the draft
    and publish it
  - [x] [User guide](GUIDE.md)
  - [x] **Icon: the Eye of Horus in pixel art,** drawn by hand in three sizes (`apps/wedjat/src/icon.rs`) and only
    ever enlarged in whole steps. In the app the eye stands alone in the accent colour; the application icon is gold on
    a night-blue tile (Windows programs, Linux menus, macOS); the running app's window has a gold tile. After a change
    of the drawings, `cargo run -p wedjat --example icon_files` writes the files in `assets/icon` again.
- [ ] **After 1.0:** macOS (the disk images have never been built, and nothing was tried on a Mac; the release workflow has
  a switch for it); trying phones, shared indexes on a network and Windows on ARM; previews of Word and Excel files as
  they look; Python bindings; more UI languages.

## Verification approach

- Unit and golden-fixture tests for every expression operator and every file format.
- Integration tests for every command-line switch.
- `cargo deny check` and CI green on all three operating systems before a release.
- Performance benchmarks on a large source tree.
- A GUI smoke test at each milestone; the feature checklist ticked off in M10.
