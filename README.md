# RunCat 365

**A cute running cat animation on your Windows Taskbar.**

> [!CAUTION]
>
> - This project is for Windows, so we do not accept inquiries about macOS version.
> - We do not accept issues or pull requests in languages other than English.
> - Issues that do not follow the Issue Template will be closed without question.

[![Issues](https://img.shields.io/github/issues/runcat-dev/RunCat365)](https://github.com/runcat-dev/RunCat365/issues)
[![Forks](https://img.shields.io/github/forks/runcat-dev/RunCat365)](https://github.com/runcat-dev/RunCat365/network/members)
[![Stars](https://img.shields.io/github/stars/runcat-dev/RunCat365)](https://github.com/runcat-dev/RunCat365/stargazers)
[![Top Language](https://img.shields.io/github/languages/top/runcat-dev/RunCat365)](https://github.com/runcat-dev/RunCat365/)
[![Releases](https://img.shields.io/github/v/release/runcat-dev/RunCat365)](https://github.com/runcat-dev/RunCat365/releases)
[![License](https://img.shields.io/github/license/runcat-dev/RunCat365)](https://github.com/runcat-dev/RunCat365/)

`C#` `Win32` `.NET 9.0` `Visual Studio` `RunCat`

## Demo

<img src="./docs/images/demo.gif" width="600" height="200" alt="demo" />
<br/>
<img src="./docs/images/overview.png" width="600" height="600" alt="overview" />
<br/>
<img src="./docs/images/custom_runner.png" width="600" height="467" alt="overview" />
<br/>
<img src="./docs/images/endless_game.png" width="600" height="375" alt="endless game" />

## Installation

RunCat 365 is available for installation on the Microsoft Store.

- Requirement: Windows 10 version 19041.0 or higher
- Microsoft Store: https://apps.microsoft.com/detail/9nw5lpnvwfwj
- Language:
  - Chinese (simplified)
  - Chinese (traditional)
  - English (default)
  - French
  - German
  - Japanese
  - Korean
  - Spanish

## RunCat Developers' Community

This is a space for RunCat contributors to communicate closely regarding development and operations.
We welcome anyone interested in contributing to RunCat.
However, please note that this is a place for discussing features, not for submitting requests.
For requests, please create an Issue according to the template.

Portal: https://runcat-dev.github.io

## Contributors

<a href="https://github.com/runcat-dev/RunCat365/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=runcat-dev/RunCat365" />
</a>

## File Search (added in this fork)

This fork adds an instant file-name search window inspired by desktop search tools such as Everything.
All code was written for this fork; the original RunCat365 features are unchanged.

- Open it with **Ctrl+Alt+Space**, by double-clicking the tray icon, or from the tray menu.
- Every fixed and removable drive is indexed in the background and kept up to date live.
  - Run as administrator (tray menu → Settings → Restart as Administrator) to index NTFS drives through the USN change journal: millions of files in seconds, with real-time updates.
  - Without administrator rights, drives are indexed by a folder scan and kept current with file system watchers.
  - The index is cached in `%LocalAppData%\RunCat365\file_index.bin` so search is available right after start.
- Results appear as you type: Name, Path, Size, and Date Modified, sortable by clicking a column.
- Filters: All, Audio, Compressed, Document, Executable, Folder, Picture, Video.
- Options: Match Case (Ctrl+I), Match Whole Word (Ctrl+B), Match Path (Ctrl+U), Regex (Ctrl+R).
- Syntax: `a b` (AND), `a | b` (OR), `!a` (NOT), `"exact phrase"`, `*` and `?` wildcards, `ext:jpg;png`, `file:`, `folder:`, `path:`, `regex:`, `case:`, `size:>10mb`, `dm:today` / `dm:2026-05`.
- Enter opens, Ctrl+Enter opens the containing folder, Ctrl+C copies the files, Ctrl+Shift+C copies the full paths, Alt+Enter shows properties, drag and drop to other apps, Esc hides the window.

Modifications to the original source are licensed under the Apache License 2.0, same as the original project.
