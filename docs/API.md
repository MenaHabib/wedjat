# Using Wedjat from other programs

## Command line

`wedjat-cli` runs searches and writes results as text, CSV, tab-separated, XML or HTML (`wedjat-cli --help`).

- Exit status: 0 = something found, 1 = nothing found, 2 = error (also when a found file could not be copied).
- `--modified-before DATE` and the other `before` options leave that day out: a date means its first moment.
- In CSV and tab-separated output, a cell that a spreadsheet would run as a formula (starting with `=`, `+`, `-` or
  `@`) gets an apostrophe in front.
- Text in XML that XML does not allow (control characters) is replaced by `U+FFFD`.

## C API

The `wedjat` library (`wedjat.dll`, `libwedjat.so`, `libwedjat.dylib`) has a small C interface, declared in
[`bindings/c/wedjat.h`](../bindings/c/wedjat.h). A search takes the same options as `wedjat-cli`, given as a JSON
array of strings; results come back as JSON.

```c
char *error = NULL;
char *json = wedjat_search_run("[\"--text\", \"invoice AND paid\", \"C:\\\\Docs\"]", &error);
/* ... use json ... */
wedjat_string_free(json);
```

`wedjat_search_start`, `wedjat_search_next`, `wedjat_search_cancel` and `wedjat_search_free` stream results while
the search runs. One search may be used from several threads, for example to cancel it while another thread waits for
results; call `wedjat_search_free` last, when no other call is running. An internal error is reported as an error, not a crash.

The `number` of a line counts from 1. In binary files, it is the place of the match in the file, in bytes from 0, and
`place` holds it in hexadecimal, such as `0x1F0`.

## .NET

[`bindings/dotnet/Wedjat`](../bindings/dotnet/Wedjat) wraps the C API for .NET 8 and later:

```csharp
using Wedjat;

var result = Search.Run("--text", "invoice AND paid", @"C:\Docs");
foreach (var item in result.Items) Console.WriteLine(item.Path);

using var search = Search.Start("--name", "*.pdf", @"C:\Docs");
foreach (var ev in search.Events())
    if (ev is FoundEvent found) Console.WriteLine(found.Item.Name);
```

Put the native library next to the application.

## Script filters

A Lua 5.4 script can decide which files and matching lines are kept (`--script FILE`, or More options → Script
filter in the app):

```lua
function file_filter(path, name, param)   -- return true to keep the file
  return string.sub(name, -3) == ".rs"
end

function line_filter(number, text, param) -- return true to keep the matching line
  return not string.match(text, "^%s*//")
end
```

`param` is the text given with `--script-param` (or the app's param field). Scripts can use the `string`, `table`,
`math` and `utf8` libraries and the basic functions, but not files, programs or the network. Functions that load code
(`load`, `require`, …), catch errors (`pcall`, `xpcall`), print, or set metatables are left out. Memory is limited,
and a call that runs longer than two seconds is stopped, long pattern searches included.

## Converter programs

Any program that prints a file's text can add a file type: `--converter "ext1,ext2=program {file}"`, or More options
→ Documents → Converter programs in the app. `{file}` is replaced by the file's path. Converters are tried before
the built-in readers.
