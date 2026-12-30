# Changes

## 1.0.2

- **Windows installer:** improved handling of an existing installation.

## 1.0.1

- **Windows installer:** Wedjat is now installed for everyone on the computer, in Program Files, and the installer asks
  for administrator rights. Without them it installs only for you, as before. A copy that is already installed is
  removed first, also one installed only for you; settings, searches and indexes stay. Updating with the button in
  Wedjat keeps it where it is: to move a copy that is only yours to Program Files, run the new installer yourself.
- **Details pane:** moving it beside or below the results no longer hides the results.

## 1.0.0

The first stable version of Wedjat, for Windows and Linux. It finds files by name and by what is inside them: documents,
mail, archives, pictures with text, programs and raw data.

Changes since 1.0.0-beta.3:

- **Regular expressions:** `^` and `$` now stand for the start and end of each line. Before, they only worked at the start
  and end of the whole file, so that such searches missed matches.
- **Memory:** searches that match nearly everything in a large file no longer use up the computer's memory.
- **Long lists of words** (`--text-lists` in the console) are much faster: a list of 20,000 words takes seconds.
- Searches over several lines no longer fail on some matches at the end of a line, and `$` works with Windows line ends.

What to know about this version:

- On Windows it was tried on test computers: installing, updating, searching, network folders, long paths. If something
  goes wrong on yours, please report it in the [issues](https://github.com/MenaHabib/wedjat/issues).
- Searching phones is experimental, and Windows on ARM is little tested.
- On Linux, and on Windows without installing, Wedjat opens the download page for new versions.
- Dragging files out of the window works on Windows only. On Linux, copy them instead.
- There is no version for macOS yet.

The [user guide](https://github.com/MenaHabib/wedjat/blob/main/docs/GUIDE.md) explains how to use Wedjat.

## 1.0.0-beta.3

Please report what goes wrong in the [issues](https://github.com/MenaHabib/wedjat/issues).

- **New versions:** Wedjat can look for new versions once a week, and asks at the first start whether it should. On
  Windows, one click installs them, after checking that they are signed with Wedjat's release key. Your tabs come back
  afterwards. Help → Check for updates looks at any time. This version still has to be installed by hand.
- Administrators can turn this off with the policy `DisableUpdates`.

What to know about this version:

- It was tested automatically on Windows and Linux, but only little by hand on real Windows computers.
- On Linux, and on Windows without installing, Wedjat opens the download page instead.
- Network drives, phones and Windows on ARM have not been tried.
- There is no version for macOS yet.

The [user guide](https://github.com/MenaHabib/wedjat/blob/main/docs/GUIDE.md) explains how to use Wedjat.

## 1.0.0-beta.2

This version searches binary files thoroughly: programs, databases, and raw disk and memory images. Please report what
goes wrong in the [issues](https://github.com/MenaHabib/wedjat/issues).

- **More text in binary files:** text in UTF-16, which Windows programs use for much of their text, and Arabic, Chinese
  and other text in UTF-8 are now found there. Before, only text in plain Latin letters was found.
- **Exact bytes:** the new type "Hex bytes" beside the text field finds bytes such as `DE AD ?? EF` in any file, where
  `??` is any byte (`--text-type hex` in the console).
- **Places:** matches in binary files are shown with their place in the file, such as `0x1F0`, and with the readable text
  around them, in place of line numbers and unreadable characters.
- **Viewer:** it shows the readable text of a binary file, or a listing of its bytes, with their places.
- "Skip binary files" is now under More options → Binary files.

What to know about this version:

- It was tested automatically on Windows and Linux, but only little by hand on real Windows computers.
- Searching many programs for text takes longer than before, because more is searched.
- Text that is compressed or encrypted inside a file is not found, except in archives and documents that Wedjat reads.
- Network drives, phones and Windows on ARM have not been tried.
- There is no version for macOS yet.

The [user guide](https://github.com/MenaHabib/wedjat/blob/main/docs/GUIDE.md) explains how to use Wedjat.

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
