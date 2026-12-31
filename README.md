# Ashish Explorer

A lightweight, fast file manager for Windows, written in Rust (egui). Created by Ashish Rana.

## Features
Explorer with tabs, inline folder expand, details/large-icon views, drag & drop (move, Ctrl = copy), undo (Ctrl+Z),
ZIP compress/extract, Open with (Chrome, VLC, VS Code...), terminals (PowerShell / CMD / Windows Terminal),
type `cmd` or `pow` in the address bar, preview pane (images, text, docx/xlsx/pptx), default-drive start page,
USB phone detection, Smart Search, Library (all images/videos/documents/audio on all drives), Analytics,
Cleaner + Duplicate Finder, password-protected Private Vault, Protection Manager with permission prompts,
dark/light theme, auto-update from GitHub Releases.

## What's new in this update
Phone browsing inside the app, paste from Windows/Chrome (Ctrl+V), real vault locking (NTFS), folder tree sidebar,
PDF preview, Extract-to dialog with Browse, Open-with choice dialog, saved one-time file index, customizable layout and colors.

## Setup
1. Open `src/updater.rs` and set `REPO` to `your-username/your-repo` (public repo).
2. Upload this whole folder to GitHub (keep `.github`). Repo -> Settings -> Actions -> General ->
   Workflow permissions -> **Read and write**.
3. Push to `main`. The **Build and Release** action builds `ashish-explorer.exe` and publishes a Release.
4. Download the exe from Releases. After that the app updates itself from the bottom bar.

## Shortcuts
Ctrl+C/X/V, Ctrl+Z (undo), Ctrl+A, Ctrl+I (invert), Ctrl+D / Del, Shift+Del, F2, F5, Enter, Alt+Enter (properties),
Backspace / Alt+Up, Alt+Left/Right, Ctrl+L, Ctrl+T / Ctrl+W / Ctrl+Tab (tabs), Ctrl+N (new window),
Ctrl+Shift+N (new folder), Ctrl+F / Ctrl+E (search), Space (preview), Right/Left arrow (expand/collapse folder), Home/End.
