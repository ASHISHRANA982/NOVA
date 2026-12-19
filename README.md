# Nova Files

A lightweight, fast file manager for Windows, written in Rust (egui).

## Features
- **Explorer**: tabs-free classic browsing, breadcrumb/address bar (Ctrl+L), back/forward/up, This PC with drive usage,
  quick access, favorites, sortable columns, filter box, multi-select (Ctrl/Shift), copy/cut/paste with progress
  (cancelable), rename (F2), new folder/file, delete to Recycle Bin or permanent (Shift+Del), properties, hidden items,
  image/text preview pane, open terminal here, copy path, show in Windows Explorer.
- **Smart Search**: parallel index of a whole drive (or any folder), instant search-as-you-type, multi-word + path
  search, filters (extension, size, modified date), category chips, sort modes, match highlight.
- **Analytics**: drive donut chart, squarified treemap (click to drill down), top usage ranking, largest files, file types.
- **Smart Cleaner**: browser/temp/Discord/thumbnail/update caches, Recycle Bin, Downloads; plus Duplicate Finder (blake3).
- Dark / light theme.

## Build the .exe with GitHub Actions
1. Create a new GitHub repo and upload everything in this folder (keep the `.github` folder).
2. Push to `main`. Open the **Actions** tab -> "Build Windows EXE".
3. When it finishes, download the artifact **NovaFiles-windows-x64** -> `nova-files.exe`.

(Optional: push a tag like `v0.1.0` to also publish the exe as a GitHub Release.)

## Build locally
```
cargo build --release
```
Output: `target/release/nova-files.exe`. Run as Administrator to clean Windows system folders.

## Shortcuts
Ctrl+C/X/V, Ctrl+A, Del, Shift+Del, F2, F5, Enter, Backspace/Alt+Up, Alt+Left/Right, Ctrl+L, Ctrl+Shift+N, Ctrl+F (search).
