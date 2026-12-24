# Feature checklist

Wedjat's planned feature set for version 1.0. A ticked item is built and was tried on Linux. **Windows** programs were
tried with Wine only: installing and removing, the app, searches, documents, mail, indexes, policies and converters.
On real Windows and on macOS the automatic tests pass, but
**the app itself has not been tried there yet.** That is part of the release work (see [ROADMAP.md](ROADMAP.md)), like
the open items here.

## Search window

- [x] Simple mode (name, text, locations) and full mode (all criteria and options)
- [x] Index mode with search-as-you-type
- [x] Several searches open side by side in tabs
- [x] Recent values remembered for every criteria field
- [x] Guided search assistant and a regular-expression builder
- [x] Wedjat's own icon, a pixel-art Eye of Horus, in the app, on its window and as the application icon

## File names

- [x] Expression types: wildcard, regular expression, Boolean, Boolean of regular expressions, plain text,
      whole word, fuzzy
- [x] Wildcards: `*`, `?`, `^`/`$` anchors, `;` or `|` for alternatives, `&` for conjunctions, `!` for negation,
      quotes to protect special characters
- [x] Match case on or off; report non-matching names instead
- [x] Presets: folders only, files only, documents, music, pictures, videos
- [x] Match against the full path instead of the name
- [x] Read patterns from a list file (`@file`)

## Content

- [x] Boolean expressions: `AND`, `OR`, `NOT`, implicit AND, quoted phrases, parentheses
- [x] `FUZZY term` for approximate spelling, with close / medium / loose tolerance
- [x] `NEAR` and `NEAR:n` proximity
- [x] `REGEX "…"` terms inside Boolean expressions
- [x] `LINERANGE:a-b` and `LINERANGE:n+` to restrict part of an expression to some lines
- [x] `@file` term lists
- [x] `*` and `?` inside terms
- [x] Line-by-line or whole-file evaluation
- [x] Typographic quotes in pasted expressions treated as plain quotes
- [x] Other types: Boolean of regular expressions, whole word, fuzzy, plain text
- [x] Regular expressions in Perl-style syntax (look-around, back-references) or classic syntax (without them, and
      never slow)
- [x] Optionally accented letters inside regular-expression character ranges (`[a-z]` finding `é`)
- [x] Multi-line regular expressions with a limit on how many lines a match may span
- [x] File digests: MD5, SHA-1, SHA-256, SHA-512, from a list or a list file
- [x] Exact bytes in hexadecimal, with `??` for any byte
- [x] Optionally match the file name or path as well as the content

## Locations

- [x] Several folders and files, separated by `;`
- [x] Regular expressions for individual folder levels
- [x] `!path` exclusions
- [x] `folder:NAME` (only below matching folders) and `skip:NAME` (prune matching folders)
- [x] `@file` location lists
- [x] Standard folders such as `<Documents>`, `<Desktop>`, `<AllDrives>` on every OS; `<Mail>` for the mailboxes of mail
      programs
- [x] Environment variables (`%VAR%`, `${VAR}`)
- [x] Location filters that apply to every search, each switchable
- [x] Subfolders on or off
- [x] Editor for long location lists; load and save them
- [ ] Network shares and UNC paths (built, not tried)

## Dates, sizes and attributes

- [x] Modified, created and accessed dates, each with an earliest and latest value
- [x] Fixed dates and relative ones (`today -2 days`, `start of month`, `end of week`, `now -3 hours`),
      evaluated when the search starts
- [x] Minimum and maximum size
- [x] Attributes that must be set or must be absent: archive, compressed, encrypted, indexed, folder, hidden,
      offline, read-only, system, sparse (Windows), with the closest equivalents on macOS and Linux

## Engine

- [x] Multi-threaded; configurable thread count
- [x] Lower priority for searches, so that other programs stay fast (Windows and Linux)
- [x] Scheduling: pipelined (default), inline, or sorted by name, size, modification date or folder depth
- [x] Counting every match can be switched off for speed
- [x] Memory limit for matching lines on very large searches: beyond it files are still found, without their lines
- [x] Limits on lines kept per file and characters shown per line
- [x] Line endings: CR LF, LF, and optionally a lone CR
- [x] Symbolic links followed or not
- [ ] Paths longer than 260 characters on Windows (built, not tried)
- [x] Binary files searched for text, including UTF-8 and UTF-16 text between other data, or skipped
- [x] Matches in binary files with their places in the file; in the viewer, all readable text or a listing of the bytes
- [x] Text encodings: byte-order marks (UTF-8, UTF-16 LE/BE), XML declarations, UTF-8 detection, per-extension default

## File formats

- [x] Word, Excel and PowerPoint (current and legacy formats)
- [x] OpenDocument
- [x] PDF, with words and lines put together from the letters' places; Arabic and Hebrew in reading order
- [x] RTF; HTML and XML (markup searchable, or text only)
- [x] EPUB, MOBI, OneNote
- [x] Image metadata (EXIF)
- [x] Raw search inside zip-based documents when the document reader is off
- [x] Fallback to the raw bytes when the converted text has no match
- [x] Choice of reader per format
- [x] Readers isolated in a separate process so a bad file cannot crash the app
- [x] Converted-text cache: compressed, refreshed when a file changes, size limit per document, expiry

## Archives and email

- [x] ZIP/JAR, 7Z, TAR, GZ, BZ2, XZ browsed like folders; choice of active archive types; archives inside archives
- [x] Open, view and save a copy of found items inside archives and mail files
- [x] Drag found items out of archives (Windows, macOS; built but not tried on macOS)
- [x] PST mail stores (mail, contacts, calendar) without the mail client installed, with attachments, attached
      messages and the attachments of those
- [x] Outlook offline copies (OST), also in the newer format of Outlook 2013 and later
- [x] MSG, EML and MBOX mailboxes (MBOX also recognised by its `.msf` summary file)
- [x] Finding mailboxes in the folders of mail programs (`<Mail>` as the location)
- [x] Attachments as child items; options for naming, a separate body-text item and stripping HTML

## OCR

- [x] Text recognition in pictures (PNG, JPEG, TIFF, BMP, GIF, WebP, PNM, JPEG 2000) and scanned PDFs, with a choice
      of languages, using the Tesseract program (installed separately for now; found automatically)
- [x] Scanned PDF pages with any kind of picture, JBIG2 included: pages are drawn as they look, then recognised
- [x] Recognition cache; skip PDFs that already contain text
- [x] Works for pictures inside archives and mail, and in indexes
- [x] Tesseract comes with the Windows version, with five languages (on Windows for ARM it needs Windows 11). The Linux
      packages recommend the system's own

## Results

- [x] Result table with sortable columns: name, folder, matches, size, modified, type, created, accessed
- [x] Choosing which columns are shown; also name length, path length, folder depth, owner, and who saved a document
      last. On Windows, product and file version (not tried on real Windows)
- [x] Per-column filters as you type: Boolean text, numeric ranges with size units, date ranges including relative dates
- [x] Folders listed before files
- [x] Context menu: open, open in editor, show in folder, view, copy path or name
- [x] Copying the files themselves, for pasting in a file manager; entries of archives and mail, too
- [x] The system's own context menu (Windows)
- [x] Dragging files out of the window, also from several folders at once (Windows, macOS; built but not tried on macOS).
      On Linux, Copy does the same
- [x] Detail pane beside or below the results, or hidden
- [x] Overview: counts and sizes found, searched, checked and pending, timings, errors and warnings
- [x] Matches: highlighted matching lines, expandable surrounding lines, line numbers, open at a line
- [x] Viewer: the whole file with matches highlighted, a second search, an overview bar, word wrap,
      next/previous match, separate highlighting for each search
- [x] Letter size and tab width of the viewer
- [x] Syntax colouring for source code
- [x] Image gallery
- [x] PDF pages as they look, with the matches marked
- [ ] Such a preview for other documents (they are shown as text)
- [x] A colour per search term (bold is not offered: the toolkit has no bold monospace face)
- [x] Refine: run a new search within all results or only the selected ones (archive and mail entries included)
- [x] Start a new search from a matched word, a matching line or the viewer's find text
- [x] Start a new search from any text selected with the mouse (Ctrl+E)
- [x] Back and forward through earlier searches without searching again
- [x] Favourite searches with descriptions, tags and a filter
- [x] Light and dark themes, with a choice of accent colour
- [x] Single-window mode: further launches open as tabs in the running window

## Saving, exporting and reports

- [x] Save and load search criteria (optionally with settings)
- [x] Save and load a search tab with its results and history, or all tabs at once
- [x] Export to the clipboard or a file: CSV, HTML, tab-separated (grouped or as a table), text, XML
- [x] Output encodings: ASCII, UTF-8 with or without BOM, UTF-16 LE/BE
- [x] Custom export formats through XSLT, with example templates (pure-Rust processor; `xsl:include` and
      `xsl:import` are not resolved)
- [x] Copy found files to a folder or a ZIP (an existing ZIP keeps its files, and new ones are added): flat or with folder structure; overwrite, number or skip duplicates;
      keep file times and the read-only flag; optionally copy the archive or mail file of entries found inside
- [x] Keep hidden, system and archive attributes on copies (Windows; not tried yet)
- [x] Reports: found files, matching lines (grouped or tabular), term statistics overall and per file (counted from
      the matched text); selectable columns and headers
- [x] Printing with preview, through the system browser

## Indexing

- [x] Several named indexes (locations, file types, archives, email and attachments, names-only indexes; files that
      cannot be read as text are indexed by name). Case-sensitive searches work with any index: the index finds
      candidates and the exact match, case included, is checked on the files
- [x] Files found with an index are checked by the search engine, so every result is a real match. An index can still
      leave files out: files changed or added since the last update, files outside its locations or types, and files
      whose words it does not hold (over its size limit, or not readable as text). The last are counted in a message,
      and the option to check all files searches them too
- [x] Groups of indexes
- [x] Incremental updates: only new and changed files are read; unchanged archives are not reopened
- [x] Scheduled updates and live monitoring while Wedjat is open; `wedjat-idx update` for the system's task scheduler
- [x] Indexes shared over the network: references are searched read-only, with path mapping; one computer updates
      (not yet tried on a real network share)
- [x] Indexes window (list, last update, statistics, update, rebuild, edit, delete)
- [x] Search as you type from an index, ranked by relevance
- [x] Index console tool: create, update, rebuild, list, add existing, remove, delete, search, watch

## Integration and administration

- [x] Command-line tool for scripted searches with every criterion, option and output format
- [x] File-manager integration on Windows (Explorer) and Linux (Files, Dolphin, Nemo): "Search with Wedjat" for
      folders and drives, and file associations for saved searches, tabs and workspaces
- [ ] File-manager integration on macOS (a quick action for folders in Finder, and opening saved searches,
      tabs and workspaces; built, not tried)
- [x] Keys that open Wedjat from any program on Windows (Ctrl+Alt+F, optional). Taking the place of the system's own
      search is not offered: Windows 10 and 11 have no supported way to do it
- [x] Sound and desktop notification when the first file is found and when a search ends
- [x] Open a file at a line in an external editor, with presets for common editors
- [x] Scripting hooks for custom name and line matching (Lua 5.4 without access to files, programs or the network)
- [x] Saved searches, tabs and workspaces ask before they use programs or scripts they contain
- [x] New versions: looked for once a week if the user agrees, or by hand; on Windows installed with one click, after
      checking the signature with Wedjat's release key
- [x] Extensibility: external converter programs, C API, C# wrapper
- [x] Administrator policies: allowed and blocked search paths; turning off scripts, converters, indexing and updates
- [x] Configurable data folders (`WEDJAT_HOME`) and a portable mode
- [x] History settings: values kept per field, clearing on exit, reopening the last search
- [x] Phone and media-device (MTP) search on Windows (not yet tried with a real device)
- [ ] Trying everything on real network drives
