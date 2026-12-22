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

Paths may use `~` and environment variables (`%USERPROFILE%`, `${HOME}`).

- **Windows:** registry key `HKEY_LOCAL_MACHINE\SOFTWARE\Policies\Wedjat` (and `HKEY_CURRENT_USER\...`). The path
  lists are multi-string values (or text separated by `;`); the switches are DWORD values (1 = on).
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

## File manager menus and file types

`wedjat --install-shell` adds "Search with Wedjat" to the file manager's folder menu and opens saved searches, tabs
and workspaces with Wedjat; `wedjat --uninstall-shell` removes them. Both work for the current user only, without
administrator rights. The same is available in the app under Tools.

## Single-window mode

Tools → Settings → Window: further launches (for example from the file manager menu) open as tabs in the running
window instead of new windows.
