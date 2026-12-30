<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset=".github/brand/banner-dark.svg">
    <img src=".github/brand/banner-light.svg" alt="CatPod: A tray cat that runs with your PC, and instant file search." width="100%">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/da3m0nz/CatPod/releases/latest"><img src=".github/brand/badge-download.svg" alt="Download the latest release" height="24"></a>
  <img src=".github/brand/badge-platforms.svg" alt="Platforms" height="24">
  <a href="https://github.com/da3m0nz"><img src=".github/brand/badge-yorha.svg" alt="Made by YoRHa Software" height="24"></a>
</p>

<p align="center">
  <a href="#download"><b>Download</b></a> &nbsp;·&nbsp;
  <a href="#features"><b>Features</b></a> &nbsp;·&nbsp;
  <a href="#build-from-source"><b>Build from source</b></a> &nbsp;·&nbsp;
  <a href="#contributors"><b>Contributors</b></a> &nbsp;·&nbsp;
  <a href="#فارسی"><b>فارسی</b></a>
</p>

CatPod puts a small cat in your Windows taskbar that runs faster as your computer works harder, and finds any file on your drives the moment you type. Press **Ctrl+Alt+Space** anywhere to search.

<p align="center">
  <img src="docs/screenshots/search-light.png" alt="The CatPod search window: a search field, file type filters and a list of matching files" width="820">
</p>

## Download

| Platform | File | Installs to |
|---|---|---|
| Windows 10 and 11 (64-bit) | [`CatPod-Windows-Setup.exe`](https://github.com/da3m0nz/CatPod/releases/latest/download/CatPod-Windows-Setup.exe) | `C:\Program Files\YoRHa Software\CatPod` |

All versions are on the [Releases](https://github.com/da3m0nz/CatPod/releases) page, each with a `SHA256SUMS.txt` file.

## Installation notice

YoRHa Software apps are free and open source. We don't buy code-signing certificates, so your operating system shows a warning the first time you run an installer. This is expected: every release is built by GitHub Actions straight from this repository.

### Windows
1. Run `CatPod-Windows-Setup.exe`.
2. If **"Windows protected your PC"** appears, click **More info**.
3. Click **Run anyway**.
4. When Windows asks **"Do you want to allow this app to make changes to your device?"**, click **Yes**. The installer needs administrator rights to put the app in `C:\Program Files\YoRHa Software`.

### macOS
1. Open `CatPod-macOS.pkg`.
2. If macOS says the installer **"cannot be opened"**, click **Done**.
3. Open **System Settings → Privacy & Security**.
4. Scroll down and click **Open Anyway** next to the installer's name.
5. Confirm with your password and continue the installation.

### Verify your download (optional)
Each release includes a `SHA256SUMS.txt` file. Compare it with:
- **Windows (PowerShell):** `Get-FileHash .\CatPod-Windows-Setup.exe`
- **macOS / Linux:** `shasum -a 256 -c SHA256SUMS.txt --ignore-missing`

## Features

### The runner
- A cat runs in the notification area. It speeds up with CPU load, or with GPU or memory use if you prefer.
- 33 runners to choose from in Settings: the cat, parrot and horse, plus 30 from the [RunCat Runner Gallery](https://runcat-dev.github.io/RunnerGallery/): dogs, a fox, a deer, birds, a stick figure, a rubber duck, a pinwheel and more. Runners in colour keep their colours.
- Add your own: drop PNG frames into a folder and pick it in Settings. Frames from the gallery work as they are, at any width.
- Point at the runner for a tooltip with the readings you choose (CPU and temperature to start). Click it to open search.
- Right-click it for a menu with bars for CPU, GPU, memory, every drive and battery, plus disk and network rates, temperature and uptime.
- The runner follows the taskbar's light or dark theme.
- An endless game in the menu: the cat runs along a road and you jump over sprouts with Space, Up or a click. Your best score is kept.

<img src="docs/screenshots/runners.png" alt="The Runner tab in Settings: a grid of runners, with the fox chosen" width="420">

### Search
- Finds files and folders by name across every drive as you type. A million files search in a few milliseconds.
- Reads the NTFS change journal through the small **CatPod Index** service, so the index is ready at sign-in and stays current without rescanning, and the app itself runs without administrator rights. Other drives are scanned and watched for changes.
- Search syntax: several words, `a | b`, `!exclude`, `"exact phrase"`, wildcards (`*.pdf`), `ext:jpg;png`, `file:`, `folder:`, `size:>10mb`, `dm:today`, `regex:`. Press **F1** in the window for the full list.
- Filters for audio, archives, documents, programs, folders, pictures and videos; match case, whole words, folder names and regular expressions.
- Sort by name, folder, size or date. Open, show in folder, drag to other apps, copy files or paths, and the full Explorer context menu.
- Keyboard first: Enter opens, Ctrl+Enter shows in folder, Ctrl+C copies the file, Ctrl+Shift+C copies the path, Alt+Enter shows properties.

### Tasks
Open **Tasks…** from the cat's menu for a closer look at what the computer is doing, and to change it. Everything is written from scratch for CatPod.
- **Processes**: every running program with its CPU, memory and disk use, updated every two seconds. Filter by name, sort by any column, end a task or a whole process tree (it asks first when that would close more than one program, or one Windows needs).
- **History**: CPU, memory, disk and network for the last hour, day, week or month, recorded every 15 seconds. Click the chart to see which programs were busiest at that moment. Recording takes a few hundred kilobytes a day, keeps 30 days, and can be turned off in Settings → Keep Usage History.
- **Startup Apps**: the programs that start when you sign in (Run keys and Startup folders), turned on or off the way Windows does it, so nothing is deleted.
- **Services**: start, stop and restart services, and choose how they start (automatic, delayed, manual or disabled).
- **Connections**: every TCP and UDP connection and listening port with the program behind it. Type a port such as `:443` to find it, or close a connection.
- **File Locks**: drop a file or folder on the window, choose one, or pick **What's Using This** in Explorer or the search results, and see which programs have it open. End them from the list.

Changes that need administrator rights ask for them only when needed, through the usual Windows prompt.

<img src="docs/screenshots/tasks.png" alt="The Tasks window with the Processes page open" width="640">

<img src="docs/screenshots/history.png" alt="The History page: a CPU chart for the last hour and the busiest programs at a chosen moment" width="640">

### Made to be quick
- Written in Rust with no runtime, about 3.5 MB. It starts in a few milliseconds, and the installer opens it at sign-in with no startup delay.
- The index is kept on disk, so after a restart results are there before the desktop finishes loading.
- English and Persian interface set in Vazirmatn, light and dark themes, high-DPI and right-to-left layouts.
- Frameless windows with round buttons and a Settings window with tabs, in the same style as the other YoRHa Software apps. Every control works from the keyboard.
- Updates itself: once a day it asks GitHub for the latest release and offers it in the menu. The installer is checked against the release's `SHA256SUMS.txt` before it runs. Turn it off in Settings → Check for updates.

## Build from source

CatPod is a Rust project. On Windows:

```sh
rustup target add x86_64-pc-windows-msvc
cargo build --release
```

To cross-compile from Linux, install `mingw-w64` and build with `--target x86_64-pc-windows-gnu`. The search core is platform-independent, so its tests and benchmark run anywhere:

```sh
cargo test --lib
cargo run --release --example bench -- /usr
```

The installer is built with [NSIS](https://nsis.sourceforge.io):

```sh
makensis -DVERSION=1.0.0 installer/catpod.nsi
```

## Builds and releases

GitHub Actions builds CatPod, runs the tests, builds the installer and installs and uninstalls it on a clean Windows machine for every pull request. Publishing a version tag (`v1.0.0`) builds the release and attaches `CatPod-Windows-Setup.exe` and `SHA256SUMS.txt`, with the notes from `docs/releases/<tag>.md`.

## How it works

| Part | What it does |
|---|---|
| `src/core` | The index (names in one contiguous buffer, searched with SIMD substring search on every core), the query language, sorting and the on-disk cache. |
| `src/win/service.rs` | The CatPod Index service. It reads NTFS volumes for the app over a local named pipe that only signed-in users can open. |
| `src/win/indexer.rs` | Loads the cache, replays the change journal since the last run, scans other drives and keeps the index current. |
| `src/win/app.rs`, `menu.rs`, `ui.rs`, `settings_window.rs` | The tray runner, its menu, the search window and the Settings window, drawn with Direct2D and DirectWrite. |
| `src/win/tasks.rs` and `procs.rs`, `services.rs`, `startup.rs`, `net.rs`, `locks.rs`, `admin.rs` | The Tasks window and what it reads and changes: processes, services, startup apps, connections and file locks (Restart Manager). `admin.rs` runs a change that needs administrator rights in a second, elevated copy of CatPod. |
| `src/history.rs`, `src/win/recorder.rs` | The usage history: its file format (tested on any platform) and the recorder on the metrics thread. |
| `src/game.rs`, `src/win/game.rs` | The endless game: its rules (tested on any platform) and its window. |

Settings are stored in `HKEY_CURRENT_USER\Software\YoRHa Software\CatPod`, and the index cache in `%LOCALAPPDATA%\YoRHa Software\CatPod`.


## Contributors

<table>
  <tr>
    <td align="center" width="140">
      <a href="https://github.com/da3m0nz"><img src="https://github.com/da3m0nz.png?size=160" width="72" alt=""><br><b>Da3m0nZ</b></a><br>
      <sub>Design · Product</sub>
    </td>
    <td align="center" width="140">
      <a href="https://github.com/claude"><img src="https://github.com/claude.png?size=160" width="72" alt=""><br><b>Claude</b></a><br>
      <sub>Engineering</sub>
    </td>
  </tr>
</table>

Ideas, bug reports and pull requests are welcome. See [CONTRIBUTING.md](.github/CONTRIBUTING.md).


## License

CatPod is free software under the [GNU General Public License v3 or later](LICENSE). The runner artwork comes from [RunCat 365](https://github.com/runcat-dev/RunCat365) and the [RunCat Runner Gallery](https://github.com/runcat-dev/RunnerGallery) (Apache 2.0, authors in [CREDITS](assets/runners/CREDITS.md)), and the Vazirmatn font is under the SIL Open Font License, and the interface icons are Fluent UI System Icons (MIT). See [NOTICE](NOTICE).

## ‏فارسی

<div dir="rtl">

‏CatPod یک گربهٔ کوچک در نوار وظیفهٔ ویندوز است که هرچه رایانه پرکارتر باشد تندتر می‌دود، و هر فایلی را روی درایوهای شما همان لحظه که تایپ می‌کنید پیدا می‌کند. از هر جایی کلید **Ctrl+Alt+Space** را بزنید تا جستجو باز شود.

### ‏دریافت

| ‏سیستم‌عامل | ‏فایل | ‏محل نصب |
|---|---|---|
| ویندوز ۱۰ و ۱۱ (۶۴ بیتی) | [`CatPod-Windows-Setup.exe`](https://github.com/da3m0nz/CatPod/releases/latest/download/CatPod-Windows-Setup.exe) | `C:\Program Files\YoRHa Software\CatPod` |

### ‏نکتهٔ نصب

‏برنامه‌های YoRHa Software رایگان و متن‌باز هستند. ما گواهی پولی امضای دیجیتال نمی‌خریم؛ برای همین بار اولی که فایل نصب را اجرا می‌کنید، سیستم‌عامل هشدار می‌دهد. این طبیعی است: همهٔ نسخه‌ها را GitHub Actions مستقیماً از همین مخزن می‌سازد.

- ‏**ویندوز:** اگر پیام «Windows protected your PC» آمد، روی **More info** و بعد **Run anyway** بزنید. وقتی ویندوز برای دسترسی مدیر سؤال کرد، **Yes** را بزنید.
- ‏**مک:** اگر پیام داد که فایل نصب «cannot be opened»، روی **Done** بزنید. به **System Settings ← Privacy & Security** بروید، پایین صفحه کنار نام فایل روی **Open Anyway** بزنید و با رمز عبور تأیید کنید.

‏برای اطمینان از سالم بودن فایل، آن را با `SHA256SUMS.txt` همان نسخه مقایسه کنید.

### ‏امکانات

- ‏گربه در ناحیهٔ اعلان‌ها می‌دود و با بار پردازنده تندتر می‌شود؛ می‌توانید به‌جای آن کارت گرافیک یا حافظه را انتخاب کنید.
- ‏۳۳ دونده برای انتخاب در تنظیمات: گربه، طوطی و اسب، و ۳۰ دونده از [گالری دونده‌های RunCat](https://runcat-dev.github.io/RunnerGallery/): سگ‌ها، روباه، گوزن، پرنده‌ها، آدمک، اردک، فرفره و بقیه. دونده‌های رنگی رنگشان را نگه می‌دارند.
- ‏دوندهٔ دلخواه خودتان: چند تصویر PNG را در یک پوشه بگذارید و در تنظیمات انتخابش کنید. فریم‌های گالری با هر پهنایی همان‌طور که هستند کار می‌کنند.
- ‏با نگه داشتن نشانگر روی دونده، اطلاعاتی که خودتان انتخاب کرده‌اید نمایش داده می‌شود (در ابتدا پردازنده و دما). با کلیک روی آن جستجو باز می‌شود.
- ‏با راست‌کلیک، منویی با نمودار پردازنده، کارت گرافیک، حافظه، همهٔ درایوها و باتری، و سرعت دیسک و شبکه، دما و مدت روشن بودن را می‌بینید.
- ‏جستجوی نام فایل‌ها و پوشه‌ها در همهٔ درایوها هم‌زمان با تایپ؛ جستجو در یک میلیون فایل چند میلی‌ثانیه طول می‌کشد.
- ‏سرویس کوچک **CatPod Index** دفتر تغییرات NTFS را می‌خواند؛ برای همین فهرست هنگام ورود آماده است، بدون پیمایش دوباره به‌روز می‌ماند و خود برنامه بدون دسترسی مدیر اجرا می‌شود.
- ‏دستورهای جستجو: چند کلمه، `a | b`، `!word`، `"عبارت دقیق"`، `*.pdf`، `ext:jpg;png`، `size:>10mb`، `dm:today` و `regex:`. در پنجره کلید **F1** را بزنید تا فهرست کامل را ببینید.
- ‏صافی برای صدا، فایل فشرده، سند، برنامه، پوشه، تصویر و ویدیو؛ مرتب‌سازی، کشیدن و رها کردن، کپی فایل یا مسیر و منوی کامل راست‌کلیک ویندوز.
- ‏پنجرهٔ **وظایف** از منوی گربه: فرایندها با مصرف پردازنده، حافظه و دیسک، پالایش و مرتب‌سازی، و پایان دادن به برنامه یا همهٔ زیرمجموعه‌هایش.
- ‏**تاریخچه**: پردازنده، حافظه، دیسک و شبکه در یک ساعت، یک روز، یک هفته یا یک ماه گذشته، با ثبت هر ۱۵ ثانیه. با کلیک روی نمودار پرکارترین برنامه‌های همان لحظه را می‌بینید. از تنظیمات ← نگه‌داشتن تاریخچهٔ مصرف می‌توانید خاموشش کنید.
- ‏**اجرای خودکار** و **سرویس‌ها**: روشن و خاموش کردن برنامه‌هایی که هنگام ورود اجرا می‌شوند، و شروع، توقف و تغییر نوع شروع سرویس‌ها.
- ‏**اتصال‌ها**: همهٔ اتصال‌ها و پورت‌های باز TCP و UDP با برنامهٔ صاحبشان؛ با تایپ پورتی مثل `:443` پیدایش کنید یا اتصال را ببندید.
- ‏**قفل فایل**: یک فایل یا پوشه را روی پنجره رها کنید یا از منوی Explorer و نتایج جستجو گزینهٔ «چه برنامه‌ای از این استفاده می‌کند» را بزنید تا برنامه‌هایی که بازش کرده‌اند را ببینید.
- ‏تغییراتی که دسترسی مدیر لازم دارند فقط همان موقع با پنجرهٔ معمول ویندوز اجازه می‌گیرند.
- ‏نوشته‌شده با Rust، بدون نیاز به چیز دیگری و حدود ۳٫۵ مگابایت؛ در چند میلی‌ثانیه باز می‌شود و نصب‌کننده آن را بدون تأخیر هنگام ورود اجرا می‌کند.
- ‏بازی بی‌پایان در منو: گربه در جاده می‌دود و شما با Space، کلید بالا یا کلیک از روی جوانه‌ها می‌پرید. بهترین امتیاز شما ذخیره می‌شود.
- ‏رابط فارسی و انگلیسی با قلم وزیرمتن، تم روشن و تیره، راست‌چین کامل و تاریخ شمسی.
- ‏پنجره‌های بدون قاب با دکمه‌های گرد و پنجرهٔ تنظیمات با زبانه‌ها، هم‌شکل بقیهٔ برنامه‌های YoRHa Software. همهٔ کنترل‌ها با صفحه‌کلید هم کار می‌کنند.
- ‏به‌روزرسانی خودکار: روزی یک بار آخرین نسخه را از GitHub می‌پرسد و در منو پیشنهاد می‌دهد. فایل نصب پیش از اجرا با `SHA256SUMS.txt` همان نسخه بررسی می‌شود. از تنظیمات ← بررسی به‌روزرسانی می‌توانید خاموشش کنید.

### ‏ساخت از کد

‏پروژه با Rust نوشته شده است. در ویندوز `cargo build --release` را اجرا کنید. هستهٔ جستجو به سیستم‌عامل وابسته نیست و آزمون‌هایش با `cargo test --lib` روی هر سیستمی اجرا می‌شود.

### ‏سازندگان

‏طراحی و محصول: Da3m0nZ · مهندسی: Claude

### ‏مجوز

‏CatPod نرم‌افزار آزاد با مجوز GPL نسخهٔ ۳ یا بالاتر است. تصاویر دونده‌ها از RunCat 365 و گالری دونده‌های RunCat (مجوز Apache 2.0) هستند، قلم وزیرمتن با مجوز SIL Open Font License و آیکون‌ها از Fluent UI System Icons (مجوز MIT) هستند.

</div>


---

<p align="center">
  <a href="https://github.com/da3m0nz">
    <picture>
      <source media="(prefers-color-scheme: dark)" srcset=".github/brand/logo-paper.svg">
      <img src=".github/brand/logo-ink.svg" alt="YoRHa Software" height="40">
    </picture>
  </a>
</p>
<p align="center"><sub>Designed by <a href="https://github.com/da3m0nz">Da3m0nZ</a> · Built with <a href="https://github.com/claude">Claude</a> · © 2026 YoRHa Software</sub></p>
