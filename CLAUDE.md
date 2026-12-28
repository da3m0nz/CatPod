# CatPod

A tray cat that runs faster as the computer works harder, and instant file search across every drive (in the spirit of RunCat 365 and Everything, written from scratch). Windows 10 and 11, 64-bit. Interface in English and Persian.

## This project
- Language: **Rust only** (edition 2021, the `windows` crate for Win32). All app, service and search code is Rust; don't add C#, .NET, C++ or scripting-language code to the app. New features, tests and benchmarks are written in Rust. The only non-Rust files are build glue: the NSIS installer, the GitHub workflows and the shared brand-kit tools (`tools/rtl.py`, `tools/release_notes.sh`), which stay identical to the brand kit's copies.
- Run / build: `cargo build --release` on Windows (MSVC), or `cargo build --release --target x86_64-pc-windows-gnu` from Linux with `mingw-w64`. The binary is `target/<target>/release/CatPod.exe`. Flags: `--login` (started by the logon task; exits at once if "Open at login" is off), `--service`, `--install-service`, `--uninstall-service`.
- Tests: `cargo test --lib` (the search core in `src/core` builds and tests on any platform) and `python3 tools/rtl.py --check README.md docs/releases/*.md .github/*.md`. `cargo run --release --example bench -- <folder>` times searches over a million entries; speed is the first priority, so check it before and after any change to `src/core`.
- Layout: `src/core` (index, query language, search, cache, USN record parsing), `src/game.rs` (the endless game's rules, platform-independent and tested), `src/icons.rs` and `src/svgpath.rs` (interface icons as SVG path data and their reader, tested), `src/win` (Windows: `app.rs` tray runner, tooltip and the setters every setting goes through, `menu.rs` the owner-drawn tray menu with the readings panel, `ui.rs` search window drawn with Direct2D/DirectWrite, `settings_window.rs` the Settings window, `game.rs` the endless game window, `chrome.rs` frameless windows and their round buttons, `shell.rs` Explorer integration, `indexer.rs`, `ntfs.rs`, `service.rs`, `scan.rs`, `metrics.rs`, `runner.rs`, `settings.rs`).
- Runners: `assets/runners/<key>/<key>_N.png`, listed in `runner::BUILT_IN` (English and Persian names, and `color` for runners that keep their colours; the rest are tinted to the taskbar). The cat, parrot and horse are from RunCat 365; the others are unchanged frames from the RunCat Runner Gallery (Apache 2.0), with each author in `assets/runners/CREDITS.md`. Only add runners that still read at 16 px. `runner::Art` loads any runner, crops non-square frames and centres them in a square, so the tray, the search window and Settings all show it the same way.
- Tasks window (`src/win/tasks.rs`, opened from the tray menu): pages Processes (`procs.rs`, NtQuerySystemInformation), History (`src/history.rs` file format, tested; `recorder.rs` writes `history.bin` from the metrics thread every 15 s, 30 days kept, `Settings::keep_history`), Startup Apps (`startup.rs`, Run keys and Startup folders switched through StartupApproved, never deleted), Services (`services.rs`), Connections (`net.rs`) and File Locks (`locks.rs`, Restart Manager; also `CatPod.exe --locks <path>`, the Explorer verb `CatPod.Locks` written by the installer, and the search window's menu). Lists load on worker threads. A change that needs administrator rights goes through `admin.rs`: CatPod starts itself elevated with `--admin <hex request>`, which accepts only its fixed request types. Inspired by the features of Argus (AGPL): never copy its code.
- Interface text: `src/win/i18n.rs` (the `strings!` table); add every new string in both languages. Persian numbers use Persian digits and dates use the Solar Hijri calendar.
- Capitalization (the owner is strict about it): English labels, buttons, menu items, tabs and titles are in **Title Case, as in YoRHa FM**, with short words lowercase (`Check for Updates`, `Add Your Own Runner…`, `Open at Login`). Counts and units stay lowercase (`12 results`, `2 GB free of 250 GB`, `3 h 5 min`), and full sentences (hints, messages) use sentence case.
- Font: **Vazirmatn for all text in the app, English and Persian alike** (the owner's decision; this replaces the shared Inter + Vazirmatn rule for CatPod's interface). Four weights are embedded (`assets/fonts/Vazirmatn-400/500/600/700.ttf`); `gfx::FAMILY` names the family for DirectWrite and the GDI search box. Brand artwork still follows the brand kit.
- Icons: Fluent UI System Icons, 20 px regular, as in RoozPod (MIT, `assets/icons/LICENSE-Fluent-UI-System-Icons.txt`). Copy a new icon's path data from `@fluentui/svg-icons` into `src/icons.rs`; `svgpath` turns arcs into curves and `gfx::Canvas::icon` fills it. Very thin shapes (a single dash) are drawn as plain rectangles, because some Direct2D builds drop them.
- Windows and menu follow RoozPod: frameless windows (`chrome.rs`: no caption, rounded corners, shadow kept, round glass buttons for settings, minimize, maximize and close), and an owner-drawn tray menu (Vazirmatn 15 px, hover = the menu colour moved toward gold, Quit in red, no submenus). Settings live in the Settings window (tabs General, Runner, Tooltip, Search, About), not in the menu. The tray icon: pointing shows the tooltip readings chosen in Settings (`settings.tooltip`, `tip` bits), a left click opens search, a right click the menu. Every `NIM_MODIFY` must carry `NIF_SHOWTIP`, or the tooltip stops showing.
- Skills: `.claude/skills/ui-design` (required), `.claude/skills/github-actions-templates` (both from ckorhonen/claude-skills) and `.claude/skills/ui-ux-pro-max`. The search window follows Yorify's look (the reference YoRHa Software app): the palette roles in `gfx::Palette` match Yorify's `app.css` (`selected` = `--bg-active`, `hover` = `--bg-hover`, `accent_text` = gold-deep), a page head with a large title and a quiet count, pill-shaped chips with a gold fill when on, 12 px field corners, 8 px row corners, on an 8-point grid. Also the unslop-ui rules: one accent, no gradients or glows, calm copy (but Title Case for labels, see Capitalization).
- Installers:
  - Windows: `installer/catpod.nsi` (NSIS), installing to `C:\Program Files\YoRHa Software\CatPod`. It also installs the CatPod Index service (`CatPodIndex`, LocalSystem, named pipe `\\.\pipe\CatPod.Volumes` for signed-in users only) and the logon task `YoRHa Software\CatPod` (all users, limited rights, no delay), and writes `HKLM\Software\YoRHa Software\CatPod\LogonTask = 1` so the app does not also use the Run key.
  - macOS, Linux: none (CatPod is Windows-only).
  - Installer artwork: `installer/installer-sidebar.bmp` and `installer-header.bmp`, generated by the brand kit. The icon source is `assets/icon/catpod.svg`; `res/catpod.ico` is exported from it.
- CI: `.github/workflows/ci.yml`. It tests the core, builds the app and the installer on Windows, installs it, checks the files, service, task and that the app starts, uninstalls it, and runs `rtl.py --check` on the Markdown files.
- Release:
  1. Bump the version in `Cargo.toml` (and `res/catpod.rc`, `res/catpod.manifest`).
  2. Write the notes in a new file, `docs/releases/vX.Y.Z.md` (start with `## CatPod X.Y.Z`), then run `rtl.py` on it.
  3. Merge, then push the tag `vX.Y.Z`, or publish a release with a new tag `vX.Y.Z` on `main` from GitHub's Releases page (leave its text empty). `.github/workflows/release.yml` builds the installer and publishes the release, or fills in the one made on the website, with `tools/catpod_release_body.sh` (the shared template); `release-notes.yml` updates a published release when its notes file changes.
- In-app updates: `src/update.rs` (tested: version compare, reading GitHub's latest-release answer, `SHA256SUMS.txt`) and `src/win/update.rs` (WinHTTP, SHA-256 with BCrypt, a check a minute after start and then daily). A newer release shows "Install Update X.Y.Z" in the tray menu; the installer is downloaded to `%TEMP%`, checked against `SHA256SUMS.txt` and run (the installer closes the app). It depends on the release file names `CatPod-Windows-Setup.exe` and `SHA256SUMS.txt`, so never rename them. Users can turn the check off (Settings → General → Check for Updates).

## YoRHa Software rules (shared by every YoRHa Software project)

This project is made by **YoRHa Software** (designer and owner: Da3m0nZ, https://github.com/da3m0nz). All YoRHa Software projects must look, read and install the same way. The full brand guide and the artwork generator are in the `brand-kit/` folder of https://github.com/da3m0nz/da3m0nz. Follow these rules in every change.

### Brand
- Palette: paper `#F2F1EC` (background), paper-mid `#E8E5DC`, hairline `#D9D6CC`, ink `#1F1E1C` (text), ink-deep `#14140F` (dark background), mute `#6E6D66` (captions), gold `#E0A23B` (the one brand accent), blue `#3B4FD2` (AI, code, build), coral `#E2664C` (errors), moss `#4F8A5B` (success). Gold and coral are never text colours on paper: use gold-deep `#886000` or coral-deep `#B04028` for text.
- Brand artwork (banners, badges, social preview, installer images) uses **only Inter (English) and Vazirmatn (Persian)**, with text converted to outlines. Labels are Inter SemiBold in capitals with wide letter spacing (`DESKTOP  ·  FREE`).
- Never draw or edit brand artwork by hand: regenerate it with `brand-kit/make.py` and copy the output into `.github/brand/` (README artwork) and the installer art folder. Every image has a light and a dark version where GitHub can show either.
- The logo files are `.github/brand/logo-ink.svg` (light backgrounds) and `logo-paper.svg` (dark). Don't recolour, stretch or redraw them.
- The fonts inside the app itself (for example Doran) stay as they are; the owner holds the license for them.

### README layout
Keep this order and these blocks (they come from `brand-kit/readme_parts.py`, so other projects match):
1. Banner (`<picture>` with `banner-dark.svg` / `banner-light.svg`), the three badges, and the link row.
2. English: short intro and screenshot, **Download** (table: Platform | File | Installs to), **Installation notice**, **Features**, **Build from source**, **Builds and releases**, project-specific sections, **Contributors**, **License**.
3. `## فارسی` inside `<div dir="rtl">`: the same content in Persian (دریافت, نکتهٔ نصب, امکانات, …).
4. The footer with the YoRHa Software logo and "Designed by Da3m0nZ · Built with Claude · © YoRHa Software".

**Contributors** always lists Da3m0nZ (Design · Product) and Claude (Engineering). Don't remove the Installation notice: it tells people how to get past the Windows and macOS warnings.

### Installers and releases
- Every installer puts the app in a **YoRHa Software** folder:
  - Windows: `C:\Program Files\YoRHa Software\<App>`, for all users, Start menu folder **YoRHa Software** (all users). The installer asks for administrator rights (UAC) before it copies anything, and starts the app afterwards as the signed-in user, not as administrator.
  - macOS: `/Applications/YoRHa Software/<App>.app`, built as a `.pkg` with `macos-pkg.sh` (shared, keep it identical in every project).
  - Linux: `/opt/yorha-software/<app>`, with a link in `/usr/bin`.
- Installers are in **English**, short and plain: Welcome → Folder → Install → Finish. Publisher is always **YoRHa Software**. Use the installer artwork from the brand kit. Don't add extra pages, options or bundled software.
- Release file names don't change, because download links and in-app updates depend on them: `<App>-Windows-Setup.exe`, `<App>-macOS.pkg`, `<App>-Linux-amd64.deb`, `<App>-Linux-x86_64.AppImage`. Every release also has `SHA256SUMS.txt`.
- The apps are **not code-signed with paid certificates** (the project is free). macOS apps are signed ad hoc (free) so they run on Apple Silicon. Never add a step that needs a paid certificate, and keep the README's Installation notice in line with what the installers really do.
- If an app's install location ever changes, migrate existing installs (remove the old copy, keep settings, shortcuts and "open at login" working), as the current installers do for the old per-user installs. CI installs the previous release first and checks the move.
- Release notes: every version has its own file, `docs/releases/<tag>.md` (for example `docs/releases/v1.4.6.md`). Never reuse or overwrite another version's notes. The release workflow puts them inside the shared template (`.github/RELEASE_TEMPLATE.md`: download table and installation notice), and the **Release notes** workflow updates a published release whenever its file changes.
- Versions follow semantic versioning: `x.y.Z` fixes, `x.Y.0` features, `X.0.0` big changes.

### Design and skills
- Skills: use the skill collection at https://github.com/ckorhonen/claude-skills. **`ui-design` is required**: copy `skills/ui-design` into this project's `.claude/skills/ui-design` (with its MIT `LICENSE`) before building any interface, and follow it for every screen, component, animation and layout in the app. Add any other skill from the collection that the project needs the same way (`.claude/skills/<name>`, license included) and list them under "This project".
- Look and feel: follow the **Apple Human Interface Guidelines**. Aim for clarity, deference to content and depth, with native-feeling controls, an 8-point spacing grid, generous whitespace, rounded corners, translucent (blurred) materials, smooth motion that respects "reduce motion", full light and dark modes, and full accessibility (contrast, keyboard, screen readers).
- Use the YoRHa Software palette above. In new apps, the interface also uses only Inter (English) and Vazirmatn (Persian). Existing apps keep the fonts they ship with.
- App icon: make it in the same style as the YoRHa FM and RoozPod icons, a **macOS Big Sur–style app icon**:
  - a rounded square ("squircle", about 22% corner radius) inside the standard margin of the icon grid;
  - a soft diagonal gradient in one colour family, chosen so no other YoRHa Software app uses it (YoRHa FM is coral to orange, RoozPod is teal to navy, Yorify is lavender to deep violet);
  - one simple, bold symbol of what the app does, in white or a light tint, with gentle depth (a soft shadow, a little glass or inner light);
  - no words, and still readable at 16 px.
- Keep the icon's source as a 1024 px SVG in the repo and export every size the platforms need (`.ico`, `.icns`, PNGs, tray or menu bar icons). Add the icon to `brand-kit/icons/` and `APPS` in `brand-kit/make.py` so the banners and the profile card use it.

### Persian text on GitHub
- GitHub sets each paragraph's direction from its first letter, so a Persian line that starts with a Latin word, a number or Markdown markup shows left to right. Every Persian line in Markdown (README, release notes, any `.md`) starts with a RIGHT-TO-LEFT MARK (U+200F), after the Markdown markers (`## `, `- `, `> `, table cells). Persian sections also sit inside `<div dir="rtl">`.
- Don't type the mark by hand: run `rtl.py` (in `brand-kit/`, and copied into each project) on the files you changed. CI runs `rtl.py --check` and fails if a Persian line is missing it.

### Working on the code
- Every change goes through a pull request. Merge only when CI is green: CI builds every installer and installs and uninstalls it on clean machines.
- Write commit messages and code comments in plain English. The app's interface text is written in plain, short sentences in both English and Persian.
- License: **GNU GPL v3 or later**. Fonts, sounds and data that ship with the app keep their own licenses (see the README and their credit files). Don't add dependencies whose license isn't compatible with GPL v3.
- Community files (`.github/CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, `SECURITY.md`, issue forms, pull request and release templates) are shared by every project: change them in the brand kit and copy them to every project.
