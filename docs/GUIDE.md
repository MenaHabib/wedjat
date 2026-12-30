# Wedjat user guide

Wedjat finds files by name, by what is inside them, and by date, size and other properties. This guide covers the
desktop app and the search expressions. The console tools explain themselves: `wedjat-cli --help` and
`wedjat-idx --help`.

## Installing

Download the file for your system from the project's Releases page, and check it as described in the
[README](https://github.com/MenaHabib/wedjat#verifying-downloads).

| System | File | Notes |
|---|---|---|
| Windows 10 and later | `wedjat-VERSION-windows-x64-setup.exe` | Installs for everyone, in Program Files, and asks for administrator rights. Without them it installs only for you. A copy that is already installed is replaced in its own folder; settings stay. Windows warns about the installer, because the program is not signed with a paid certificate: choose "More info", then "Run anyway" |
| Windows, without installing | `wedjat-VERSION-windows-x64.zip` | Unpack anywhere. For a USB drive, add an empty file named `wedjat-portable` next to the programs |
| macOS 12 and later | `wedjat-VERSION-macos-arm64.dmg` (Apple chips) or `-x64.dmg` (Intel) | Drag Wedjat to Applications. The first time, macOS refuses to open it: allow it under System Settings → Privacy & Security |
| Ubuntu, Debian | `wedjat_VERSION_amd64.deb` | `sudo apt install ./wedjat_VERSION_amd64.deb` |
| Fedora and others with RPM | `wedjat-VERSION.x86_64.rpm` | `sudo dnf install ./wedjat-VERSION.x86_64.rpm` |
| Other Linux systems | `wedjat-VERSION-linux-x86_64.tar.gz` | Unpack anywhere, then run `bin/wedjat` |

Wedjat recognises text in pictures and scans with Tesseract. On Windows it comes with Wedjat, for English, Arabic,
French, German and Spanish. For more languages, download their files from
[tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast) into the folder `tesseract\tessdata` next to Wedjat.
On Linux and macOS install it yourself: `sudo apt install tesseract-ocr` or `brew install tesseract`. Wedjat finds it
by itself, and prefers one that you installed.

## New versions

At the first start, Wedjat asks whether to look for new versions once a week. You can change that under Tools →
Settings → Updates, and look at any time with Help → Check for updates. This asks GitHub, where Wedjat's versions are
published. GitHub sees your internet address, as with every page you visit; Wedjat sends nothing about you, your files
or your searches.

When there is a new version, Wedjat says so above the tabs. Nothing is downloaded or installed until you click:

- **Windows, installed:** *Install and restart* downloads the installer, and checks that it is signed with Wedjat's
  release key. Then it closes Wedjat, installs the new version and opens it again with your tabs. A file that is not
  signed, or was changed, is refused.
- **Windows without installing, and Linux:** *Download page* opens the page with the files.

If you use a trial version (such as `1.1.0-beta.1`), you hear of new trial versions as well.

## A first search

1. **File name:** for example `*.pdf;*.docx`. Leave it empty for all files.
2. **Text in file:** for example `invoice AND paid`. Leave it empty to look at names only.
3. **In folders:** where to look. Press **…** to choose folders. The arrow beside it adds more, or
   shows them as a list; in the field, separate them with `;`.
4. Press **Search** (F5). Esc stops.

Results appear while the search runs. Select one to see its matching lines beside it. **More options** opens
everything else: dates, sizes, documents, archives, OCR and so on. If you prefer to be led, use Tools → Search
assistant.

## File names

| You type | It finds |
|---|---|
| `*.txt` | names ending in `.txt` (`*` is any text, `?` one character) |
| `invoice` | names with `invoice` anywhere |
| `*.csv;*.xls` | one or the other (`\|` works, too) |
| `*.csv&2026` | both: CSV files with `2026` in the name |
| `!*.tmp` | everything but that |
| `^report` or `final$` | names starting or ending so |
| `"a;b"` | the characters themselves |

The box beside the field changes how names are read: regular expression, Boolean, plain text, whole word or fuzzy.
**Aa** makes capitals matter.

## Text in files

Boolean expressions are the usual kind:

| You type | It finds lines with |
|---|---|
| `budget 2026` | both words |
| `budget OR forecast` | either |
| `budget NOT draft` | the first without the second |
| `"annual budget"` | exactly these words together |
| `(budget OR forecast) AND 2026` | parentheses group |
| `budg*`, `gr?y` | `*` is the rest of a word, `?` one character |
| `FUZZY recieve` | words written almost like this |
| `budget NEAR:50 approved` | both, at most 50 characters apart |
| `REGEX "\d{4}-\d{2}"` | a regular expression |
| `LINERANGE:1-10 title` | the word, in the first ten lines |

`AND`, `OR` and `NOT` are written in capitals. Expressions are checked line by line; "Boolean expressions span the whole
file" (More options → Text matching) checks the file as a whole. Other kinds of search are regular expressions (also
over several lines), plain text, whole words, fuzzy, exact bytes, and file digests (MD5, SHA-1, SHA-256, SHA-512).

## Programs and other binary files

Binary files, such as `.exe`, `.dll` and `.bin`, are searched like all others: type the text you look for. Wedjat finds it
as plain characters, as UTF-8, and as UTF-16, which Windows programs use for much of their text. The results show the readable text
around each match, with its place in the file in front (`0x1F0` is 496 bytes after the start). The viewer shows all
readable text of files up to 64 MB with its places.

To find exact bytes, change the box beside **Text in file** to **Hex bytes**:

| You type | It finds |
|---|---|
| `DE AD BE EF` | these four bytes (`deadbeef` and `0xDE 0xAD 0xBE 0xEF` work, too) |
| `4D 5A ?? 00` | `??` is any byte |

This works for raw disk and memory images as well; leave "Boolean expressions span the whole file" off for
those. Text that is compressed or encrypted inside a file cannot be found this way. Archives are unpacked first. To leave
binary files out, tick More options → Binary files → "Skip binary files".

## Folders

| You type | Meaning |
|---|---|
| `C:\Work;D:\Archive` | both folders |
| `~/Work;!~/Work/old` | the first, without the second |
| `~/code;skip:target` | without any folder named `target` |
| `~/code;folder:docs` | only below folders named `docs` |
| `<Documents>`, `<Desktop>`, `<Downloads>`, `<AllDrives>` | the usual folders of your system |
| `<Mail>` | the mailboxes that mail programs keep on this computer |
| `@list.txt` | locations from a file, one per line |
| `%USERPROFILE%\x`, `${HOME}/x` | environment variables |

Put a location with `;` in its name in quotes. Filters for every search, such as `skip:node_modules`, belong under
Tools → Settings → Every search.

## Dates

Under "More options" → Dates, each field opens a calendar with a time. Below it are choices such as "7 days ago"; they
are counted from the time of each search, which suits saved searches. In the column filters and the console tools,
write dates as `2026-12-21`, `21 Dec 2026`, `today -2 days`, `start of month` or `now -3 hours`.

A date means its first moment, so "before 21 Dec 2026" leaves that day out.

## Results

- **Sorting and filtering:** click a column's title to sort, right-click it to choose columns. "Filter columns" shows a
  field per column: words for text (`report NOT draft`), comparisons for numbers and dates (`> 1MB < 10MB`,
  `> today -1 week`).
- **Beside the results:** *Matches* lists the lines. *Viewer* shows the whole text with a second search. *Pages*
  shows a PDF as it looks, with the matches marked. *Gallery* shows the pictures among the results, *Overview* the
  numbers and any problems.
- **Going on from there:** "Search within" looks only in the results. ◀ and ▶ go through earlier searches without searching
  again. Select text with the mouse and press Ctrl+E to search for it in a new tab.
- **Taking results along:** File → Export (CSV, HTML, XML, text), File → Copy found files (to a folder or ZIP), File →
  Print, or right-click → Copy and paste in your file manager. On Windows and macOS you can also drag results into
  other programs, which get a copy. On Windows, right-click → Explorer menu shows the system's own menu.
- **Keeping searches:** ★ adds a search to your favourites. File → Save search, tab or workspace writes a file you can
  open later or pass on.

| Keys | |
|---|---|
| F5, Esc | search, stop |
| Ctrl+T, Ctrl+W | new tab, close tab |
| F3, Shift+F3 | next and previous match in the viewer |
| Alt+←, Alt+→ | earlier and later search |
| Ctrl+A, Ctrl+C | select all results, copy their paths |
| Ctrl+E | search for the selected text |
| Ctrl+D | add to favourites |

On a Mac, ⌘ takes the place of Ctrl.

## Documents, archives and mail

Wedjat reads Word, Excel, PowerPoint, OpenDocument, PDF, RTF, EPUB, MOBI and OneNote files, and the data inside pictures.
It looks into ZIP, 7Z, TAR, GZ, BZ2 and XZ archives, and into EML, MSG, MBOX and PST mail with the attachments. What is
found inside is listed like a file, and can be opened, viewed and copied.

Encrypted documents and archives cannot be read; the overview says so. For other file types, a converter program that
prints text can be named under More options → Documents.

## Text recognition

Turn on More options → Text recognition to search pictures and scanned PDFs. Choose the languages of your documents
there; a wrong language finds little. Recognised text is kept, so the next search over the same files is fast.

## Indexes

An index makes repeated searches of large folders fast. Create one under Tools → Indexes, then choose it under
More options → Index. Tools → Index search gives results while you type.

An index only knows what was there at its last update. Let Wedjat update it on a schedule or whenever files change, or
run `wedjat-idx update NAME` from your system's task scheduler.

## Something is missing from the results?

1. Look at *Overview*: files that could not be read are named there.
2. The text may be a picture: turn on text recognition.
3. With an index, update it, or turn on "Also search files without words in the index".
4. Without "whole file", all words of an expression must be on one line.
5. Look for filters: columns, dates, sizes, "Skip binary files", and those under Settings → Every search.
