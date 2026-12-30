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
    // Labels, buttons, menus and titles are in Title Case, as in YoRHa FM;
    // counts and units ("12 results", "2 GB free") and full sentences are not.
    AppName => "CatPod", "CatPod";
    SearchFiles => "Search Files", "جستجوی فایل‌ها";
    SearchTitle => "Search", "جستجو";
    UpdateInstall => "Install Update {version}", "نصب نسخهٔ {version}";
    UpdateDownloading => "Downloading Update…", "در حال دریافت به‌روزرسانی…";
    UpdateAvailableTitle => "CatPod {version} Is Available", "نسخهٔ {version} از CatPod آماده است";
    UpdateAvailableText => "Choose Install Update in the CatPod menu.", "از منوی CatPod گزینهٔ نصب نسخهٔ تازه را بزنید.";
    UpdateFailedTitle => "Couldn't Download the Update", "به‌روزرسانی دریافت نشد";
    UpdateFailedText => "Check your connection and try again from the menu.", "اتصال اینترنت را بررسی کنید و دوباره از منو امتحان کنید.";
    CheckUpdates => "Check for Updates", "بررسی به‌روزرسانی";
    SearchPlaceholder => "Search Files", "جستجوی فایل‌ها";
    Runner => "Runner", "دونده";
    OpenRunnersFolder => "Add Your Own Runner…", "افزودن دوندهٔ دلخواه…";
    RunnerHint => "Put PNG frames in a folder, and it shows up here.", "چند تصویر PNG را در یک پوشه بگذارید تا اینجا نمایش داده شود.";
    Settings => "Settings", "تنظیمات";
    SettingsMenu => "Settings…", "تنظیمات…";
    SectionGeneral => "General", "عمومی";
    SectionTooltip => "Tooltip", "اطلاعات آیکون";
    TooltipHint => "Shown when you point at the cat.", "وقتی نشانگر را روی گربه نگه دارید نمایش داده می‌شود.";
    SectionSearch => "Search", "جستجو";
    SectionAbout => "About", "درباره";
    SearchTipsOpen => "Open", "باز کردن";
    Tagline => "A tray cat that runs with your computer, and instant file search.", "گربه‌ای در نوار وظیفه که با رایانهٔ شما می‌دود، و جستجوی فوری فایل‌ها.";
    LicenseText => "Free software under the GNU GPL v3.", "نرم‌افزار آزاد با مجوز GNU GPL نسخهٔ ۳.";
    TabsHint => "Ctrl+Tab switches sections.", "با Ctrl+Tab بین بخش‌ها جابه‌جا شوید.";
    Shortcut => "Shortcut", "میان‌بر";
    Rebuild => "Rebuild", "ساخت دوباره";
    Version => "Version {version}", "نسخهٔ {version}";
    Credits => "Designed by Da3m0nZ · Built with Claude", "طراحی: Da3m0nZ · ساخته‌شده با Claude";
    Theme => "Theme", "ظاهر";
    ThemeSystem => "Match System", "مطابق سیستم";
    ThemeLight => "Light", "روشن";
    ThemeDark => "Dark", "تیره";
    SpeedSource => "Runs With", "سرعت بر اساس";
    SourceCpu => "CPU", "پردازنده";
    SourceGpu => "GPU", "کارت گرافیک";
    SourceMemory => "Memory", "حافظه";
    FrameRate => "Top Speed", "بیشترین سرعت";
    TemperatureUnit => "Temperature", "دما";
    Celsius => "Celsius", "سلسیوس";
    Fahrenheit => "Fahrenheit", "فارنهایت";
    LanguageMenu => "Language", "زبان";
    LanguageSystem => "Match System", "مطابق سیستم";
    OpenAtLogin => "Open at Login", "اجرا هنگام ورود";
    Game => "Endless Game", "بازی بی‌پایان";
    GamePress => "Press Space to Play", "برای شروع Space را بزنید";
    GameHint => "Space, Up or a click jumps over the sprouts.", "با Space، کلید بالا یا کلیک از روی جوانه‌ها بپرید.";
    GameOver => "Game Over", "بازی تمام شد";
    GameRecord => "New Best Score", "رکورد تازه";
    GameBest => "Best", "بهترین";
    RebuildIndex => "Rebuild File Index", "ساخت دوبارهٔ فهرست فایل‌ها";
    About => "About CatPod", "دربارهٔ CatPod";
    Quit => "Quit CatPod", "خروج از CatPod";
    WindowClose => "Close", "بستن";
    WindowMinimize => "Minimize", "کوچک کردن";
    WindowMaximize => "Maximize", "بزرگ کردن";
    WindowRestore => "Restore", "اندازهٔ قبلی";
    Cpu => "CPU", "پردازنده";
    Gpu => "GPU", "کارت گرافیک";
    Memory => "Memory", "حافظه";
    Storage => "Storage", "فضای ذخیره";
    Disk => "Disk", "دیسک";
    Network => "Network", "شبکه";
    Temperature => "Temperature", "دما";
    Battery => "Battery", "باتری";
    Charging => "Charging", "در حال شارژ";
    PluggedIn => "Plugged In", "به برق وصل";
    OnBattery => "On Battery", "با باتری";
    Uptime => "Uptime", "روشن بودن";
    User => "User", "کاربر";
    Kernel => "System", "سیستم";
    Used => "Used", "استفاده‌شده";
    Free => "free", "آزاد";
    Total => "total", "کل";
    FreeOf => "{free} free of {total}", "{free} آزاد از {total}";
    TimeLeft => "{time} left", "{time} مانده";
    Minutes => "{m} min", "{m} دقیقه";
    HoursMinutes => "{h} h {m} min", "{h} ساعت و {m} دقیقه";
    DaysHours => "{d} d {h} h", "{d} روز و {h} ساعت";
    Sent => "Sent", "ارسال";
    Received => "Received", "دریافت";
    Read => "Read", "خواندن";
    Write => "Write", "نوشتن";
    PerSecond => "{value}/s", "{value}/ثانیه";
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
    MatchCase => "Match Case", "حساس به حروف بزرگ و کوچک";
    WholeWord => "Whole Words", "کلمهٔ کامل";
    MatchPath => "Search in Folder Names", "جستجو در مسیر";
    Regex => "Regular Expression", "عبارت باقاعده";
    Results => "results", "نتیجه";
    OneResult => "1 result", "۱ نتیجه";
    FilesIndexed => "files", "فایل";
    Indexing => "Indexing", "در حال فهرست‌برداری";
    ModeNtfs => "Live NTFS Index", "فهرست زندهٔ NTFS";
    ModeScan => "Folder Scan", "پیمایش پوشه‌ها";
    NoResultsTitle => "No Files Match", "فایلی پیدا نشد";
    NoResultsHint => "Try fewer words, or search all file types.", "کلمه‌های کمتری امتحان کنید یا در همهٔ نوع فایل‌ها بگردید.";
    ShowAllTypes => "Search All File Types", "جستجو در همهٔ نوع فایل‌ها";
    InvalidQuery => "This search can't be read:", "این جستجو قابل خواندن نیست:";
    Open => "Open", "باز کردن";
    OpenFolder => "Show in Folder", "نمایش در پوشه";
    CopyPath => "Copy Path", "کپی مسیر";
    CopyName => "Copy Name", "کپی نام";
    Properties => "Properties", "ویژگی‌ها";
    Today => "Today", "امروز";
    Yesterday => "Yesterday", "دیروز";
    Help => "Search Tips", "راهنمای جستجو";
    HelpText => "Ctrl+Alt+Space opens CatPod from anywhere.\n\nwords        all words must match\na | b        either one\n!word        exclude\n\"a b\"        exact phrase\n*.pdf        wildcards (whole name)\nfolder\\name  a backslash also searches folders\n\next:jpg;png   file types\nfile: folder:   only files, only folders\nsize:>10mb    size (also empty, small, large, huge)\ndm:today      date modified (yesterday, thisweek, lastmonth, 2026, 2026-05-31)\nregex:^a.*z$  regular expression\n\nEnter opens · Ctrl+Enter shows in folder · Ctrl+C copies the file\nCtrl+Shift+C copies the path · Alt+Enter shows properties · Esc closes",
        "با Ctrl+Alt+Space CatPod از هر جایی باز می‌شود.\n\nwords        همهٔ کلمه‌ها باید باشند\na | b        یکی از دو\n!word        حذف\n\"a b\"        عبارت دقیق\n*.pdf        نویسه‌های جانشین (کل نام)\nfolder\\name  با بک‌اسلش در پوشه‌ها هم جستجو می‌شود\n\next:jpg;png   نوع فایل\nfile: folder:   فقط فایل یا فقط پوشه\nsize:>10mb    اندازه (همچنین empty، small، large، huge)\ndm:today      تاریخ تغییر (yesterday، thisweek، lastmonth، 2026، 2026-05-31)\nregex:^a.*z$  عبارت باقاعده\n\nEnter باز می‌کند · Ctrl+Enter پوشه را نشان می‌دهد · Ctrl+C فایل را کپی می‌کند\nCtrl+Shift+C مسیر را کپی می‌کند · Alt+Enter ویژگی‌ها · Esc بستن";
    // Tasks window.
    Tasks => "Tasks", "وظایف";
    TasksMenu => "Tasks…", "وظایف…";
    KeepHistory => "Keep Usage History", "نگه‌داشتن تاریخچهٔ مصرف";
    TabProcesses => "Processes", "فرایندها";
    TabHistory => "History", "تاریخچه";
    TabStartup => "Startup Apps", "اجرای خودکار";
    TabServices => "Services", "سرویس‌ها";
    TabConnections => "Connections", "اتصال‌ها";
    TabLocks => "File Locks", "قفل فایل";
    FilterPlaceholder => "Filter", "پالایش";
    ColumnPid => "PID", "شناسه";
    ColumnCpu => "CPU", "پردازنده";
    ColumnMemory => "Memory", "حافظه";
    ColumnDisk => "Disk", "دیسک";
    ColumnStatus => "Status", "وضعیت";
    ColumnStartType => "Startup Type", "نوع شروع";
    ColumnCommand => "Command", "فرمان";
    ColumnLocation => "Location", "محل";
    ColumnProtocol => "Protocol", "پروتکل";
    ColumnLocal => "Local Address", "نشانی محلی";
    ColumnRemote => "Remote Address", "نشانی مقصد";
    ColumnState => "State", "حالت";
    ColumnProcess => "Process", "فرایند";
    ColumnType => "Type", "نوع";
    EndTask => "End Task", "پایان دادن";
    EndTree => "End Process Tree", "پایان دادن با زیرمجموعه‌ها";
    EndTitle => "End {name}?", "به {name} پایان داده شود؟";
    EndText => "Anything not saved in it will be lost.", "هر چیزی که در آن ذخیره نشده از دست می‌رود.";
    EndTreeText => "This also ends {count} processes it started. Anything not saved in them will be lost.", "{count} فرایندی که این برنامه اجرا کرده هم بسته می‌شوند. هر چیزی که در آن‌ها ذخیره نشده از دست می‌رود.";
    EndTreeTextOne => "This also ends 1 process it started. Anything not saved in them will be lost.", "۱ فرایندی که این برنامه اجرا کرده هم بسته می‌شود. هر چیزی که در آن‌ها ذخیره نشده از دست می‌رود.";
    EndCritical => "Windows needs this process. Ending it can restart the computer.", "ویندوز به این فرایند نیاز دارد. پایان دادن به آن ممکن است رایانه را دوباره راه‌اندازی کند.";
    Cancel => "Cancel", "انصراف";
    NoAccess => "Windows didn't allow this change.", "ویندوز اجازهٔ این تغییر را نداد.";
    ChangeFailed => "That didn't work. The list shows how things are now.", "انجام نشد. فهرست وضعیت فعلی را نشان می‌دهد.";
    Running => "Running", "در حال اجرا";
    Stopped => "Stopped", "متوقف";
    Changing => "Changing", "در حال تغییر";
    Start => "Start", "شروع";
    Stop => "Stop", "توقف";
    Restart => "Restart", "شروع دوباره";
    StartAutomatic => "Automatic", "خودکار";
    StartDelayed => "Automatic (Delayed)", "خودکار (با تأخیر)";
    StartManual => "Manual", "دستی";
    StartDisabled => "Disabled", "غیرفعال";
    StartOther => "Driver", "درایور";
    SetAutomatic => "Start Automatically", "شروع خودکار";
    SetDelayed => "Start Automatically, Delayed", "شروع خودکار با تأخیر";
    SetManual => "Start Manually", "شروع دستی";
    SetDisabled => "Disable", "غیرفعال کردن";
    On => "On", "روشن";
    Off => "Off", "خاموش";
    TurnOn => "Turn On", "روشن کردن";
    TurnOff => "Turn Off", "خاموش کردن";
    ThisUser => "This User", "این کاربر";
    AllUsers => "All Users", "همهٔ کاربران";
    Registry => "Registry", "رجیستری";
    StartupFolder => "Startup Folder", "پوشهٔ Startup";
    Listening => "Listening", "در انتظار اتصال";
    Established => "Connected", "متصل";
    Closing => "Opening or Closing", "در حال باز یا بسته شدن";
    CloseConnection => "Close Connection", "بستن اتصال";
    CopyAddress => "Copy Address", "کپی نشانی";
    ShowListening => "Listening Ports Only", "فقط پورت‌های باز";
    LocksTitle => "What's Using a File", "چه برنامه‌ای از فایل استفاده می‌کند";
    LocksHint => "Drop a file or folder here, or choose one. CatPod lists the programs that have it open.", "یک فایل یا پوشه را اینجا رها کنید یا انتخاب کنید. CatPod برنامه‌هایی را که آن را باز کرده‌اند نشان می‌دهد.";
    ChooseFile => "Choose File…", "انتخاب فایل…";
    ChooseFolder => "Choose Folder…", "انتخاب پوشه…";
    WhatsUsing => "What's Using This", "چه برنامه‌ای از این استفاده می‌کند";
    Checking => "Checking…", "در حال بررسی…";
    NotInUse => "Nothing is using it", "هیچ برنامه‌ای از آن استفاده نمی‌کند";
    NotInUseHint => "You can move, rename or delete it now.", "اکنون می‌توانید آن را جابه‌جا، تغییر نام یا حذف کنید.";
    OneFileChecked => "1 file checked", "۱ فایل بررسی شد";
    FilesChecked => "{count} files checked", "{count} فایل بررسی شد";
    FilesCheckedPartial => "The first {count} files checked", "{count} فایل اول بررسی شد";
    KindApp => "App", "برنامه";
    KindService => "Service", "سرویس";
    KindExplorer => "Explorer", "Explorer";
    KindOther => "Process", "فرایند";
    HistoryOff => "Usage history is off", "تاریخچهٔ مصرف خاموش است";
    HistoryOffHint => "Turn on Keep Usage History in Settings, and CatPod records what your computer does every 15 seconds.", "گزینهٔ نگه‌داشتن تاریخچهٔ مصرف را در تنظیمات روشن کنید تا CatPod هر ۱۵ ثانیه کار رایانه را ثبت کند.";
    HistoryEmpty => "Nothing recorded yet", "هنوز چیزی ثبت نشده";
    HistoryEmptyHint => "CatPod records every 15 seconds while it runs. Come back in a few minutes.", "CatPod هنگام اجرا هر ۱۵ ثانیه ثبت می‌کند. چند دقیقهٔ دیگر برگردید.";
    HistoryPick => "Click the chart to see the busiest programs at that moment.", "روی نمودار کلیک کنید تا پرکارترین برنامه‌ها در آن لحظه را ببینید.";
    HistoryAt => "Busiest at {time}", "پرکارترین‌ها در {time}";
    HistoryGap => "Nothing was recorded then.", "در آن زمان چیزی ثبت نشده.";
    ClearHistory => "Clear History", "پاک کردن تاریخچه";
    RangeHour => "1 Hour", "۱ ساعت";
    RangeDay => "24 Hours", "۲۴ ساعت";
    RangeWeek => "7 Days", "۷ روز";
    RangeMonth => "30 Days", "۳۰ روز";
    Average => "average {value}", "میانگین {value}";
    Peak => "peak {value}", "بیشینه {value}";
    Refresh => "Refresh", "تازه‌سازی";
    OpenFileLocation => "Open File Location", "باز کردن محل فایل";
    NoneMatch => "Nothing matches the filter", "چیزی با این پالایش پیدا نشد";
    NothingHere => "Nothing to show", "چیزی برای نمایش نیست";
    Loading => "Loading…", "در حال بارگذاری…";
    Items => "{count} items", "{count} مورد";
    OneItem => "1 item", "۱ مورد";
    FirstRunTitle => "CatPod Is Running", "CatPod در حال اجراست";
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

/// A length of time, shortest form that still says enough: "45 min", "2 h 15 min", "3 d 4 h".
pub fn duration(seconds: u64) -> String {
    let minutes = seconds / 60;
    let (d, h, m) = (minutes / 1440, minutes / 60 % 24, minutes % 60);
    let text = if d > 0 {
        t(S::DaysHours).replace("{d}", &d.to_string()).replace("{h}", &h.to_string())
    } else if h > 0 {
        t(S::HoursMinutes).replace("{h}", &h.to_string()).replace("{m}", &m.to_string())
    } else {
        t(S::Minutes).replace("{m}", &m.to_string())
    };
    localize_digits(&text)
}
