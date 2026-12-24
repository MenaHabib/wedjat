# Administration

## Where Wedjat keeps its files

| Folder | Holds |
|---|---|
| Settings | settings, history, favourites, the list of indexes (`indexes.json`) |
| Data | indexes |
| Cache | converted document text and recognised (OCR) text |

By default these are the system's usual folders for the current user. Tools → Settings → Folders shows them.

- **Portable mode:** put an empty file named `wedjat-portable` next to the Wedjat programs. Everything is then kept
  in a `WedjatData` folder beside them (for running from a USB drive).
- **Custom folder:** set the environment variable `WEDJAT_HOME` to a folder; everything is kept there.

## Policies

An administrator can limit what Wedjat searches and which features it offers. Policies are read when Wedjat starts.

| Setting | Meaning |
|---|---|
| `AllowedSearchPaths` | When set, only these folders (and what is in them) can be searched |
| `DisabledSearchPaths` | These folders (and what is in them) are never searched |
| `DisableScripts` | Script filters are turned off |
| `DisableExternalConverters` | Converter programs are turned off |
| `DisableIndexing` | Indexes cannot be created or updated |
| `DisableUpdates` | Wedjat neither looks for new versions nor offers to |

Paths may use `~` and environment variables (`%USERPROFILE%`, `${HOME}`). Users can change their environment
variables, so write rules that matter as fixed paths.

- Links and `..` do not get around the rules: the folder a path really leads to counts. The rules also apply to files
  found with an index, to viewing and opening files, and to entries inside archives.
- A policy that cannot be read, or that has an unknown setting (a typing error, for example), blocks every search
  until it is corrected, and Wedjat says what is wrong.
- When there is no policy, the file named by the environment variable `WEDJAT_POLICY_FILE` is used. It is meant for
  trying out policies: it cannot loosen one that is installed.
- The policies limit Wedjat only. Use the system's file permissions to keep files from users.

- **Windows:** registry key `HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Wedjat` (and `HKEY_CURRENT_USER\...`). The path
  lists are multi-string values (or text separated by `;`); the switches are DWORD values (1 = on). A user's own key
  can only make the computer's policy stricter.
- **macOS:** a configuration profile for the domain `com.wedjat.policy` (arrays and booleans), or
  `/Library/Application Support/Wedjat/policy.json`.
- **Linux:** `/etc/wedjat/policy.json`, for example:

```json
{
  "AllowedSearchPaths": ["/srv/shared", "~/Documents"],
  "DisabledSearchPaths": ["/srv/shared/hr"],
  "DisableScripts": true
}
```

## Files from others

Saved searches, tabs and workspaces can name converter programs, a Tesseract program and a filter script. Wedjat shows
them and asks before it uses them. An index kept by someone else never brings its own programs: only those set on this
computer are run.

## File manager menus and file types

`wedjat --install-shell` adds "Search with Wedjat" to the file manager's folder menu and opens saved searches, tabs
and workspaces with Wedjat; `wedjat --uninstall-shell` removes them. Both work for the current user only, without
administrator rights. The same is available in the app under Tools.

## Single-window mode

Tools → Settings → Window: further launches (for example from the file manager menu) open as tabs in the running
window instead of new windows.
