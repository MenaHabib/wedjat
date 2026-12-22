# Feature checklist

Wedjat's planned feature set for version 1.0. An item is ticked when it is implemented, tested and verified on
Windows, macOS and Linux (or on the platforms noted).

## Search window

- [ ] Simple mode (name, text, locations) and full mode (all criteria and options)
- [ ] Index mode with search-as-you-type
- [ ] Several searches open side by side in tabs
- [ ] Recent values remembered for every criteria field
- [x] Guided search assistant and a regular-expression builder

## File names

- [ ] Expression types: wildcard, regular expression, Boolean, Boolean of regular expressions, plain text,
      whole word, fuzzy
- [ ] Wildcards: `*`, `?`, `^`/`$` anchors, `;` or `|` for alternatives, `&` for conjunctions, `!` for negation,
      quotes to protect special characters
- [ ] Match case on or off; report non-matching names instead
- [ ] Presets: folders only, files only, documents, music, pictures, videos
- [ ] Match against the full path instead of the name
- [ ] Read patterns from a list file (`@file`)

## Content

- [ ] Boolean expressions: `AND`, `OR`, `NOT`, implicit AND, quoted phrases, parentheses
- [ ] `FUZZY term` for approximate spelling, with close / medium / loose tolerance
- [ ] `NEAR` and `NEAR:n` proximity
- [ ] `REGEX "…"` terms inside Boolean expressions
- [ ] `LINERANGE:a-b` and `LINERANGE:n+` to restrict part of an expression to some lines
- [ ] `@file` term lists
- [ ] `*` and `?` inside terms
- [ ] Line-by-line or whole-file evaluation
- [ ] Typographic quotes in pasted expressions treated as plain quotes
- [ ] Other types: Boolean of regular expressions, whole word, fuzzy, plain text
- [ ] Regular expressions in Perl-style or classic syntax; accented letters inside character ranges
- [ ] Multi-line regular expressions with a limit on how many lines a match may span
- [ ] File digests: MD5, SHA-1, SHA-256, SHA-512, from a list or a list file
- [ ] Optionally match the file name or path as well as the content

## Locations

- [ ] Several folders and files, separated by `;`
- [ ] Regular expressions for individual folder levels
- [ ] `!path` exclusions
- [ ] `folder:NAME` (only below matching folders) and `skip:NAME` (prune matching folders)
- [ ] `@file` location lists
- [ ] Standard folders such as `<Documents>`, `<Desktop>`, `<AllDrives>` on every OS
- [ ] Environment variables (`%VAR%`, `${VAR}`)
- [ ] Global filters applied to every search, each switchable
- [ ] Editor for long location lists; load and save them
- [ ] Network shares and UNC paths; subfolders on or off

## Dates, sizes and attributes

- [ ] Modified, created and accessed dates, each with an earliest and latest value
- [ ] Fixed dates and relative ones (`today -2 days`, `start of month`, `end of week`, `now -3 hours`),
      evaluated when the search starts
- [ ] Minimum and maximum size
- [ ] Attributes that must be set or must be absent: archive, compressed, encrypted, indexed, folder, hidden,
      offline, read-only, system, sparse (Windows), with the closest equivalents on macOS and Linux

## Engine

- [ ] Multi-threaded; configurable thread count and process priority
- [ ] Scheduling: pipelined (default), inline, or sorted by name, size, modification date or folder depth
- [ ] Counting every match can be switched off for speed
- [ ] Memory limit that trims results on very large searches
- [ ] Limits on lines kept per file and characters shown per line
- [ ] Line endings: CR LF, LF, and optionally a lone CR
- [ ] Symbolic links followed or not; long paths
- [ ] Optionally skip binary files
- [ ] Text encodings: byte-order marks (UTF-8, UTF-16 LE/BE), XML declarations, UTF-8 detection, per-extension default

## File formats

- [ ] Word, Excel and PowerPoint (current and legacy formats)
- [ ] OpenDocument
- [ ] PDF, including non-Latin text
- [ ] RTF; HTML and XML (markup searchable, or text only)
- [ ] EPUB, MOBI, OneNote
- [ ] Image metadata (EXIF)
- [ ] Raw search inside zip-based documents when the document reader is off
- [ ] Fallback to the raw bytes when the converted text has no match
- [ ] Choice of reader per format
- [ ] Readers isolated in a separate process so a bad file cannot crash the app
- [ ] Converted-text cache: compressed, refreshed when a file changes, size limit per document, expiry

## Archives and email

- [x] ZIP/JAR, 7Z, TAR, GZ, BZ2, XZ browsed like folders; choice of active archive types; archives inside archives
- [x] Open, view and save a copy of found items inside archives and mail files
- [ ] Drag found items out of archives
- [x] PST mail stores (mail, contacts, calendar) without the mail client installed
- [ ] Attachments of PST messages
- [x] MSG, EML and MBOX mailboxes (MBOX also recognised by its `.msf` summary file)
- [ ] Finding mailboxes through mail-client profile folders
- [x] Attachments as child items; options for naming, a separate body-text item and stripping HTML

## OCR

- [x] Text recognition in pictures (PNG, JPEG, TIFF, BMP, GIF, WebP, PNM, JPEG 2000) and scanned PDFs, with a choice
      of languages, using the Tesseract program (installed separately for now; found automatically)
- [x] Scanned PDF pages made of JPEG, JPEG 2000, compressed or uncompressed pixels, or fax (CCITT) images
- [ ] Scanned PDF pages stored as JBIG2 images
- [x] Recognition cache; skip PDFs that already contain text
- [x] Works for pictures inside archives and mail, and in indexes
- [ ] Ship Tesseract with the installers

## Results

- [ ] Result table with sortable, configurable columns, including owner, name length, path length, folder depth,
      product and file version, last author, and created/accessed dates
- [ ] Per-column filters as you type: Boolean text, numeric ranges with size units, date ranges including relative dates
- [ ] Folders listed before files
- [ ] Native context menus; drag and drop and copy/paste of results
- [ ] Detail pane beside or below the results, or hidden
- [ ] Overview: counts and sizes found, searched, checked and pending, timings, errors and warnings
- [ ] Matches: highlighted matching lines, expandable surrounding lines, line numbers, open at a line
- [ ] Viewer: the whole file with matches highlighted, a second search, an overview bar, word wrap,
      next/previous match, separate highlighting for each search, font and tab size
- [x] Syntax colouring for source code
- [ ] Image gallery
- [ ] Document preview with highlighted matches
- [x] A colour per search term (bold is not offered: the toolkit has no bold monospace face)
- [x] Refine: run a new search within all results or only the selected ones (archive and mail entries included)
- [x] Start a new search from a matched word, a matching line or the viewer's find text
- [ ] Start a new search from any text selected with the mouse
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
- [x] Copy found files to a folder or a ZIP: flat or with folder structure; overwrite, number or skip duplicates;
      keep file times and the read-only flag; optionally copy the archive or mail file of entries found inside
- [ ] Keep hidden, system and archive attributes on copies (Windows)
- [x] Reports: found files, matching lines (grouped or tabular), term statistics overall and per file (counted from
      the matched text); selectable columns and headers
- [x] Printing with preview, through the system browser

## Indexing

- [x] Several named indexes (locations, file types, archives, email and attachments, names-only indexes; files that
      cannot be read as text are indexed by name). Case-sensitive searches work with any index: the index finds
      candidates and the exact match, case included, is checked on the files
- [x] Searches with an index give the same results as without it (candidates are checked by the search engine)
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
- [ ] File-manager integration on macOS (Finder; comes with the application bundle)
- [ ] Optional replacement of the system search on Windows
- [x] Sound and desktop notification when the first file is found and when a search ends
- [x] Open a file at a line in an external editor, with presets for common editors
- [x] Scripting hooks for custom name and line matching (sandboxed Lua 5.4)
- [x] Extensibility: external converter programs, C API, C# wrapper
- [x] Administrator policies: allowed and blocked search paths; turning off scripts, converters and indexing
- [x] Configurable data folders (`WEDJAT_HOME`) and a portable mode
- [x] History settings: values kept per field, clearing on exit, reopening the last search
- [x] Phone and media-device (MTP) search on Windows (not yet tried with a real device)
- [ ] Network drives and UNC paths
