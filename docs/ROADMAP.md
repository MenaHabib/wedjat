# Wedjat roadmap

## Decisions

| Topic | Decision |
|---|---|
| Platforms | Windows 10+, macOS 12+, current Ubuntu LTS |
| GUI | egui (eframe + egui_extras virtualized tables) |
| License | AGPL-3.0-only; contributions under the same license |
| Scope | The full feature set in [FEATURES.md](FEATURES.md), indexing included |
| Distribution | GitHub Releases, artifacts GPG-signed with the maintainer's key |
| Languages | English first; UI strings kept translatable (Fluent) |
| Telemetry | None |
| Archives | ZIP/JAR, 7Z, TAR, GZ, BZ2, XZ. RAR is not in official builds (the unrar library's license is non-free) |
| PDF | Pure-Rust reader now; a bundled pdfium reader planned for page-accurate text |
| Scripting | Lua 5.4 (mlua), sandboxed. Picked by benchmark in M9: Lua 5.4, LuaJIT and Luau were within 2x of each other for filter calls; Lua 5.4 builds reliably on every target |
| API | `wedjat-core` Rust crate, a stable C ABI with a C# wrapper, external converter plug-ins; Python bindings after 1.0 |

## Workspace layout (target)

```
crates/
  wedjat-core      criteria model, orchestrator, batched result channel, statistics, cancellation
  wedjat-expr      wildcard, Boolean, location and relative date parsers
  wedjat-walk      parallel traversal, filters, symlink policy, long paths, virtual folders
  wedjat-match     content matching (classic and Perl-style regex), fuzzy, encodings, hashing
  wedjat-extract   document, archive and email extractors, isolated in a separate process
  wedjat-cache     compressed text cache
  wedjat-ocr       Tesseract OCR (optional component)
  wedjat-index     tantivy indexes, groups, scheduler, monitor, shared stores
  wedjat-report    exporters, XSLT, reports, copying found files
  wedjat-config    settings, history, favourites, saved tabs, policies
  wedjat-script    Lua hooks
  wedjat-ffi       C ABI (+ bindings/dotnet)
apps/
  wedjat           GUI
  wedjat-cli       console tool
  wedjat-idx       index console tool
```

## Milestones

- [x] **M0 Foundation:** licensing (AGPL, trademarks), contribution and security policies, CI on
  Windows/macOS/Linux (started by hand, to save Actions minutes), dependency license gate, signed release
  workflow, workspace skeleton.
- [x] **M1 Engine + CLI:** traversal; every file-name and content expression type and operator; location syntax; date,
  size and attribute filters; encodings; scheduling methods; threading; statistics; the command-line tool. Moved to M9: memory-use limit, process
  priority, accented letters inside regular-expression character ranges.
- [x] **M2 GUI core:** search bar with name, text and locations; options drawer; search tabs; result table with
  sorting, per-column filters and file-type icons; detail pane (matches, viewer, overview) shown on selection; file
  viewer with a second search and an overview bar; history; light and dark themes; GPU rendering with an OpenGL
  fallback. Checked on Linux; Windows and macOS builds still to be checked.
- [x] **M3 Documents:** Word, Excel and PowerPoint (current and 97–2003 formats), OpenDocument, PDF, RTF, HTML
  (text only, optional), EPUB, MOBI, OneNote, image metadata; raw-data fallback; readers isolated in a helper
  process (optional, with a time limit); compressed text cache; formats switchable one by one; documents shown as
  text with highlights in the viewer; image gallery. Still to come: a page-accurate PDF reader based on pdfium, and
  previews that keep the original document layout.
- [x] **M4 Archives + email:** archives as virtual folders, copying out of archives, PST/MSG/EML/MBOX with attachments.
  Still open: dragging items out of archives, PST attachments, mail-client profile discovery.
- [x] **M5 Productivity:** favourites, back/forward through searches, refining within results, saved tabs,
  assistants, term colours, syntax colouring, themes. Still open: a new search from text selected with the mouse.
- [x] **M6 Output:** export formats and encodings, XSLT, the reports, printing and preview, copying found files.
  Still open: keeping Windows hidden/system/archive attributes on copies.
- [x] **M7 Indexing:** indexes and groups, scheduler and monitor, shared indexes, an indexes window, index search
  interface, `wedjat-idx`. Still open: trying shared indexes on a real network share.
- [x] **M8 OCR:** Tesseract component, languages, OCR cache, skipping PDFs that already have text.
  Still open: JBIG2 page images; shipping Tesseract with the installers (M10).
- [x] **M9 Integration:** shell integration on each OS, alerts, external editors, Lua hooks, policies, single instance,
  portable mode, C ABI + C# wrapper, converter plug-ins, Windows portable-device (MTP) search.
  Still open: Finder integration (with the macOS bundle in M10); replacing the Windows system search; trying MTP
  with a real device. Moved to M10: memory-use limit, process priority, accented letters inside regular-expression
  character ranges.
- [ ] **M10 Release 1.0:** installers, documentation, feature audit against [FEATURES.md](FEATURES.md).
- [ ] **After 1.0:** Python bindings; more UI languages.

## Verification approach

- Unit and golden-fixture tests for every expression operator and every file format.
- Integration tests for every command-line switch.
- `cargo deny check` and CI green on all three operating systems.
- Performance benchmarks on a large source tree.
- A GUI smoke test at each milestone; the feature checklist ticked off in M10.
