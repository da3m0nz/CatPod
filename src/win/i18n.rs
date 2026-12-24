//! Interface text in English and Persian. Every string has both.

use std::sync::atomic::{AtomicU8, Ordering::Relaxed};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    English,
    Persian,
}

static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(language: Language) {
    CURRENT.store(language as u8, Relaxed);
}

pub fn current() -> Language {
    if CURRENT.load(Relaxed) == 1 {
        Language::Persian
    } else {
        Language::English
    }
}

pub fn is_rtl() -> bool {
    current() == Language::Persian
}

macro_rules! strings {
    ($($key:ident => $en:expr, $fa:expr;)*) => {
        #[allow(non_camel_case_types)]
        #[derive(Clone, Copy, PartialEq, Eq, Debug)]
        pub enum S { $($key,)* }

        pub fn t(key: S) -> &'static str {
            let persian = current() == Language::Persian;
            match key {
                $(S::$key => if persian { $fa } else { $en },)*
            }
        }
    };
}

strings! {
    AppName => "CatPod", "CatPod";
    SearchFiles => "Search files", "جستجوی فایل‌ها";
    SearchTitle => "Search", "جستجو";
    UpdateInstall => "Install update {version}", "نصب نسخهٔ {version}";
    UpdateDownloading => "Downloading update…", "در حال دریافت به‌روزرسانی…";
    UpdateAvailableTitle => "CatPod {version} is available", "نسخهٔ {version} از CatPod آماده است";
    UpdateAvailableText => "Choose Install update in the CatPod menu.", "از منوی CatPod گزینهٔ نصب نسخهٔ تازه را بزنید.";
    UpdateFailedTitle => "Couldn't download the update", "به‌روزرسانی دریافت نشد";
    UpdateFailedText => "Check your connection and try again from the menu.", "اتصال اینترنت را بررسی کنید و دوباره از منو امتحان کنید.";
    CheckUpdates => "Check for updates", "بررسی به‌روزرسانی";
    SearchPlaceholder => "Search files", "جستجوی فایل‌ها";
    Runner => "Runner", "دونده";
    RunnerCat => "Cat", "گربه";
    RunnerParrot => "Parrot", "طوطی";
    RunnerHorse => "Horse", "اسب";
    OpenRunnersFolder => "Add your own runner…", "افزودن دوندهٔ دلخواه…";
    Settings => "Settings", "تنظیمات";
    Theme => "Theme", "ظاهر";
    ThemeSystem => "Match system", "مطابق سیستم";
    ThemeLight => "Light", "روشن";
    ThemeDark => "Dark", "تیره";
    SpeedSource => "Runs with", "سرعت بر اساس";
    SourceCpu => "CPU", "پردازنده";
    SourceGpu => "GPU", "کارت گرافیک";
    SourceMemory => "Memory", "حافظه";
    FrameRate => "Top speed", "بیشترین سرعت";
    TemperatureUnit => "Temperature", "دما";
    Celsius => "Celsius", "سلسیوس";
    Fahrenheit => "Fahrenheit", "فارنهایت";
    LanguageMenu => "Language", "زبان";
    LanguageSystem => "Match system", "مطابق سیستم";
    OpenAtLogin => "Open at login", "اجرا هنگام ورود";
    Game => "Endless game", "بازی بی‌پایان";
    GamePress => "Press Space to play", "برای شروع Space را بزنید";
    GameHint => "Space, Up or a click jumps over the sprouts.", "با Space، کلید بالا یا کلیک از روی جوانه‌ها بپرید.";
    GameOver => "Game over", "بازی تمام شد";
    GameRecord => "New best score", "رکورد تازه";
    GameBest => "Best", "بهترین";
    RebuildIndex => "Rebuild file index", "ساخت دوبارهٔ فهرست فایل‌ها";
    About => "About CatPod", "دربارهٔ CatPod";
    Quit => "Quit CatPod", "خروج از CatPod";
    Cpu => "CPU", "پردازنده";
    Gpu => "GPU", "کارت گرافیک";
    Memory => "Memory", "حافظه";
    Storage => "Storage", "فضای ذخیره";
    Network => "Network", "شبکه";
    Temperature => "Temperature", "دما";
    User => "User", "کاربر";
    Kernel => "System", "سیستم";
    Used => "Used", "استفاده‌شده";
    Free => "free", "آزاد";
    Total => "total", "کل";
    Sent => "Sent", "ارسال";
    Received => "Received", "دریافت";
    ColumnName => "Name", "نام";
    ColumnFolder => "Folder", "پوشه";
    ColumnSize => "Size", "اندازه";
    ColumnModified => "Modified", "تغییر";
    FilterAll => "All", "همه";
    FilterAudio => "Audio", "صوتی";
    FilterCompressed => "Archives", "فشرده";
    FilterDocument => "Documents", "اسناد";
    FilterExecutable => "Programs", "برنامه‌ها";
    FilterFolder => "Folders", "پوشه‌ها";
    FilterPicture => "Pictures", "تصاویر";
    FilterVideo => "Videos", "ویدیوها";
    MatchCase => "Match case", "حساس به حروف بزرگ و کوچک";
    WholeWord => "Whole words", "کلمهٔ کامل";
    MatchPath => "Search in folder names", "جستجو در مسیر";
    Regex => "Regular expression", "عبارت باقاعده";
    Results => "results", "نتیجه";
    OneResult => "1 result", "۱ نتیجه";
    FilesIndexed => "files", "فایل";
    Indexing => "Indexing", "در حال فهرست‌برداری";
    ModeNtfs => "live NTFS index", "فهرست زندهٔ NTFS";
    ModeScan => "folder scan", "پیمایش پوشه‌ها";
    NoResultsTitle => "No files match", "فایلی پیدا نشد";
    NoResultsHint => "Try fewer words, or search all file types.", "کلمه‌های کمتری امتحان کنید یا در همهٔ نوع فایل‌ها بگردید.";
    ShowAllTypes => "Search all file types", "جستجو در همهٔ نوع فایل‌ها";
    InvalidQuery => "This search can't be read:", "این جستجو قابل خواندن نیست:";
    Open => "Open", "باز کردن";
    OpenFolder => "Show in folder", "نمایش در پوشه";
    CopyPath => "Copy path", "کپی مسیر";
    CopyName => "Copy name", "کپی نام";
    Properties => "Properties", "ویژگی‌ها";
    Today => "Today", "امروز";
    Yesterday => "Yesterday", "دیروز";
    Help => "Search tips", "راهنمای جستجو";
    HelpText => "Ctrl+Alt+Space opens CatPod from anywhere.\n\nwords        all words must match\na | b        either one\n!word        exclude\n\"a b\"        exact phrase\n*.pdf        wildcards (whole name)\nfolder\\name  a backslash also searches folders\n\next:jpg;png   file types\nfile: folder:   only files, only folders\nsize:>10mb    size (also empty, small, large, huge)\ndm:today      date modified (yesterday, thisweek, lastmonth, 2026, 2026-05-31)\nregex:^a.*z$  regular expression\n\nEnter opens · Ctrl+Enter shows in folder · Ctrl+C copies the file\nCtrl+Shift+C copies the path · Alt+Enter shows properties · Esc closes",
        "با Ctrl+Alt+Space CatPod از هر جایی باز می‌شود.\n\nwords        همهٔ کلمه‌ها باید باشند\na | b        یکی از دو\n!word        حذف\n\"a b\"        عبارت دقیق\n*.pdf        نویسه‌های جانشین (کل نام)\nfolder\\name  با بک‌اسلش در پوشه‌ها هم جستجو می‌شود\n\next:jpg;png   نوع فایل\nfile: folder:   فقط فایل یا فقط پوشه\nsize:>10mb    اندازه (همچنین empty، small، large، huge)\ndm:today      تاریخ تغییر (yesterday، thisweek، lastmonth، 2026، 2026-05-31)\nregex:^a.*z$  عبارت باقاعده\n\nEnter باز می‌کند · Ctrl+Enter پوشه را نشان می‌دهد · Ctrl+C فایل را کپی می‌کند\nCtrl+Shift+C مسیر را کپی می‌کند · Alt+Enter ویژگی‌ها · Esc بستن";
    FirstRunTitle => "CatPod is running", "CatPod در حال اجراست";
    FirstRunText => "Press Ctrl+Alt+Space to search your files. Right-click the cat for settings.", "برای جستجوی فایل‌ها Ctrl+Alt+Space را بزنید. برای تنظیمات روی گربه راست‌کلیک کنید.";
    HotkeyTaken => "Ctrl+Alt+Space is used by another app. Open search from the cat's menu.", "کلید Ctrl+Alt+Space را برنامهٔ دیگری گرفته است. جستجو را از منوی گربه باز کنید.";
    AboutText => "CatPod {version}\nA tray cat that runs with your computer, and instant file search.\n\nDesigned by Da3m0nZ · Built with Claude\n© YoRHa Software · GPL v3 or later\nRunner artwork from RunCat 365 (Apache 2.0).",
        "CatPod {version}\nگربه‌ای در نوار وظیفه که با رایانهٔ شما می‌دود، و جستجوی فوری فایل‌ها.\n\nطراحی: Da3m0nZ · ساخته‌شده با Claude\n© YoRHa Software · مجوز GPL نسخهٔ ۳ یا بالاتر\nتصاویر دونده‌ها از RunCat 365 (Apache 2.0).";
}

/// Formats a number with grouping, in Persian digits when the interface is Persian.
pub fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            grouped.push(if is_rtl() { '٬' } else { ',' });
        }
        grouped.push(c);
    }
    localize_digits(&grouped)
}

pub fn localize_digits(text: &str) -> String {
    if !is_rtl() {
        return text.to_owned();
    }
    text.chars()
        .map(|c| match c {
            '0'..='9' => char::from_u32('۰' as u32 + (c as u32 - '0' as u32)).unwrap(),
            '.' => '٫',
            _ => c,
        })
        .collect()
}

pub fn bytes(value: u64) -> String {
    const UNITS_EN: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    const UNITS_FA: [&str; 5] = ["بایت", "کیلوبایت", "مگابایت", "گیگابایت", "ترابایت"];
    let mut size = value as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < 4 {
        size /= 1024.0;
        unit += 1;
    }
    let text = if unit == 0 { format!("{value}") } else if size < 10.0 { format!("{size:.1}") } else { format!("{size:.0}") };
    let units = if is_rtl() { UNITS_FA } else { UNITS_EN };
    format!("{} {}", localize_digits(&text), units[unit])
}

pub fn percent(value: f32) -> String {
    let text = localize_digits(&format!("{value:.1}%"));
    if is_rtl() {
        text.replace('%', "٪")
    } else {
        text
    }
}

pub fn results(count: usize) -> String {
    if count == 1 {
        t(S::OneResult).to_owned()
    } else {
        format!("{} {}", number(count as u64), t(S::Results))
    }
}
