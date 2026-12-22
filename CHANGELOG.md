# Changes

## 1.0.0-beta.1

The first version for trying out, for Windows and Linux. Please report what goes wrong in the
[issues](https://github.com/MenaHabib/wedjat/issues).

- **Searching** by name, content, date, size and attributes: wildcards, regular expressions, AND/OR/NOT, words near each
  other, similar words and file digests, in several folders at once.
- **Inside documents:** Office, OpenDocument, PDF, RTF, EPUB, MOBI, OneNote and picture details; ZIP, 7z, TAR and other
  archives; mail in Outlook (PST, OST, MSG), EML and MBOX files, with attachments.
- **Text in pictures and scanned PDFs** with Tesseract. It comes along on Windows, for English, Arabic, French, German and
  Spanish, and is switched on under More options → Text recognition.
- **Results** with the matches marked, a viewer, PDF pages as they look, filters for each column, and dragging files into
  other programs.
- **Indexes** for fast repeated searches, saved searches, favourites, exports, reports and printing.
- **For the console and other programs:** `wedjat-cli`, `wedjat-idx`, a C API and a .NET wrapper.

What to know about this version:

- It was tested automatically on Windows and Linux, but only little by hand on real Windows computers.
- Network drives, phones and Windows on ARM have not been tried.
- There is no version for macOS yet.
- Dragging files out of the window works on Windows only. On Linux, copy them instead.

The [user guide](https://github.com/MenaHabib/wedjat/blob/main/docs/GUIDE.md) explains how to use Wedjat.
