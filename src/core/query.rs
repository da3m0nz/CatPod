use super::index::{fold, fold_char, Index, PathCache, UNKNOWN};
use regex::{Regex, RegexBuilder};
use std::collections::HashSet;

/// FILETIME units: 100 ns since 1601-01-01 UTC.
pub const TICKS_PER_DAY: i64 = 864_000_000_000;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Options {
    pub match_case: bool,
    pub whole_word: bool,
    pub match_path: bool,
    pub regex: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Filter {
    #[default]
    All,
    Audio,
    Compressed,
    Document,
    Executable,
    Folder,
    Picture,
    Video,
}

impl Filter {
    pub const ALL: [Filter; 8] = [
        Filter::All,
        Filter::Audio,
        Filter::Compressed,
        Filter::Document,
        Filter::Executable,
        Filter::Folder,
        Filter::Picture,
        Filter::Video,
    ];

    fn query(self) -> Option<&'static str> {
        Some(match self {
            Filter::All => return None,
            Filter::Audio => "ext:aac;ac3;aif;aifc;aiff;amr;ape;au;cda;dts;fla;flac;m1a;m2a;m3u;m4a;m4b;m4p;mid;midi;mka;mod;mp2;mp3;mpa;ogg;opus;ra;rmi;snd;voc;wav;weba;wma",
            Filter::Compressed => "ext:7z;ace;arj;bz2;cab;gz;gzip;jar;lz;lzma;rar;tar;tgz;txz;xz;z;zip;zst",
            Filter::Document => "ext:c;chm;cpp;cs;csv;doc;docm;docx;dot;dotx;epub;h;hpp;htm;html;ini;java;js;json;key;log;lua;md;numbers;odp;ods;odt;pages;pdf;pps;ppsx;ppt;pptm;pptx;py;rs;rtf;ts;txt;wpd;wps;xls;xlsb;xlsm;xlsx;xml;yaml;yml",
            Filter::Executable => "ext:bat;cmd;com;exe;lnk;msi;msix;ps1;scr",
            Filter::Folder => "folder:",
            Filter::Picture => "ext:ani;avif;bmp;gif;heic;heif;ico;jfif;jpe;jpeg;jpg;jxl;pcx;png;psd;raw;svg;tga;tif;tiff;webp;wmf",
            Filter::Video => "ext:3g2;3gp;amv;asf;avi;divx;flv;m2ts;m2v;m4v;mkv;mov;mp4;mpe;mpeg;mpg;mts;ogm;ogv;qt;rm;rmvb;ts;vob;webm;wmv",
        })
    }
}

/// Local time context for date filters such as `dm:today`.
#[derive(Clone, Copy, Debug)]
pub struct Clock {
    pub now_utc: i64,
    pub utc_offset: i64,
}

pub struct Candidate<'a> {
    pub index: &'a Index,
    pub entry: u32,
    pub cache: &'a mut PathCache,
    pub metadata: &'a dyn Fn(&str, bool) -> Option<(i64, i64)>,
    full_path: Option<Option<String>>,
}

impl<'a> Candidate<'a> {
    pub fn new(index: &'a Index, cache: &'a mut PathCache, metadata: &'a dyn Fn(&str, bool) -> Option<(i64, i64)>) -> Self {
        Candidate { index, entry: 0, cache, metadata, full_path: None }
    }

    pub fn reset(&mut self, entry: u32) {
        self.entry = entry;
        self.full_path = None;
    }

    fn full_path(&mut self) -> Option<&str> {
        if self.full_path.is_none() {
            self.full_path = Some(self.index.full_path(self.entry, self.cache));
        }
        self.full_path.as_ref().unwrap().as_deref()
    }

    fn ensure_metadata(&mut self) -> bool {
        if self.index.has_metadata(self.entry) {
            return true;
        }
        let directory = self.index.is_directory(self.entry);
        let entry = self.entry;
        let loader = self.metadata;
        let Some(path) = self.full_path().map(str::to_owned) else { return false };
        match loader(&path, directory) {
            Some((size, modified)) => {
                self.index.set_metadata(entry, size, modified);
                true
            }
            None => false,
        }
    }
}

#[derive(Debug)]
pub enum Kind {
    Text { needle: String, case: bool, whole_word: bool, path: bool },
    Wildcard { pattern: Vec<char>, suffix: String, case: bool, path: bool },
    Regex { regex: Regex, path: bool },
    Extension(HashSet<String>),
    Directory(bool),
    Size { op: Op, value: i64 },
    Date { op: Op, start: i64, end: i64 },
    All(Vec<Condition>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug)]
pub struct Condition {
    pub kind: Kind,
    pub negated: bool,
}

impl Condition {
    fn needs_metadata(&self) -> bool {
        match &self.kind {
            Kind::Size { .. } | Kind::Date { .. } => true,
            Kind::All(list) => list.iter().any(Condition::needs_metadata),
            _ => false,
        }
    }

    pub fn evaluate(&self, candidate: &mut Candidate) -> bool {
        self.matches(candidate) != self.negated
    }

    fn matches(&self, c: &mut Candidate) -> bool {
        match &self.kind {
            Kind::Text { needle, case, whole_word, path } => {
                if *path {
                    let Some(target) = c.full_path() else { return false };
                    if *case {
                        contains(target.as_bytes(), needle.as_bytes(), *whole_word)
                    } else {
                        contains(fold(target).as_bytes(), needle.as_bytes(), *whole_word)
                    }
                } else if *case {
                    contains(c.index.name(c.entry).as_bytes(), needle.as_bytes(), *whole_word)
                } else {
                    contains(c.index.folded_name(c.entry), needle.as_bytes(), *whole_word)
                }
            }
            Kind::Wildcard { pattern, suffix, case, path } => {
                let target = if *path {
                    match c.full_path() {
                        Some(p) => p,
                        None => return false,
                    }
                } else {
                    c.index.name(c.entry)
                };
                if !suffix.is_empty() {
                    let tail = target.len().checked_sub(suffix.len()).and_then(|start| target.get(start..));
                    match tail {
                        Some(tail) if (*case && tail == suffix) || (!*case && fold(tail) == *suffix) => {}
                        _ => return false,
                    }
                }
                wildcard_match(target, pattern, *case)
            }
            Kind::Regex { regex, path } => {
                if *path {
                    c.full_path().is_some_and(|p| regex.is_match(p))
                } else {
                    regex.is_match(c.index.name(c.entry))
                }
            }
            Kind::Extension(set) => {
                if c.index.is_directory(c.entry) {
                    return false;
                }
                let name = c.index.folded_name(c.entry);
                match memchr::memrchr(b'.', name) {
                    Some(dot) => std::str::from_utf8(&name[dot + 1..]).is_ok_and(|ext| set.contains(ext)),
                    None => set.contains(""),
                }
            }
            Kind::Directory(directory) => c.index.is_directory(c.entry) == *directory,
            Kind::Size { op, value } => {
                if c.index.is_directory(c.entry) || !c.ensure_metadata() {
                    return false;
                }
                let size = c.index.size(c.entry);
                size != UNKNOWN && compare(size, *value, *op)
            }
            Kind::Date { op, start, end } => {
                if !c.ensure_metadata() {
                    return false;
                }
                let time = c.index.modified(c.entry);
                if time == UNKNOWN {
                    return false;
                }
                match op {
                    Op::Gt => time >= *end,
                    Op::Ge => time >= *start,
                    Op::Lt => time < *start,
                    Op::Le => time < *end,
                    Op::Eq => time >= *start && time < *end,
                }
            }
            Kind::All(list) => list.iter().all(|condition| condition.evaluate(c)),
        }
    }
}

fn compare(left: i64, right: i64, op: Op) -> bool {
    match op {
        Op::Eq => left == right,
        Op::Lt => left < right,
        Op::Le => left <= right,
        Op::Gt => left > right,
        Op::Ge => left >= right,
    }
}

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b >= 0x80
}

fn contains(haystack: &[u8], needle: &[u8], whole_word: bool) -> bool {
    if !whole_word {
        return memchr::memmem::find(haystack, needle).is_some();
    }
    memchr::memmem::find_iter(haystack, needle).any(|start| {
        let end = start + needle.len();
        let starts = start == 0 || !is_word_byte(haystack[start - 1]);
        let ends = end == haystack.len() || !is_word_byte(haystack[end]);
        starts && ends
    })
}

pub fn wildcard_match(text: &str, pattern: &[char], case: bool) -> bool {
    let text: Vec<char> = text.chars().collect();
    let (mut t, mut p, mut star, mut resume) = (0usize, 0usize, usize::MAX, 0usize);
    let equal = |a: char, b: char| a == b || (!case && fold_char(a) == fold_char(b));
    while t < text.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = p;
            p += 1;
            resume = t;
        } else if p < pattern.len() && (pattern[p] == '?' || equal(pattern[p], text[t])) {
            p += 1;
            t += 1;
        } else if star != usize::MAX {
            p = star + 1;
            resume += 1;
            t = resume;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

#[derive(Debug, Default)]
pub struct Query {
    /// AND of ORs: every clause must have at least one matching condition.
    pub clauses: Vec<Vec<Condition>>,
}

#[derive(Debug)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Query {
    pub fn is_empty(&self) -> bool {
        self.clauses.is_empty()
    }

    pub fn evaluate(&self, candidate: &mut Candidate) -> bool {
        self.clauses.iter().all(|clause| clause.iter().any(|condition| condition.evaluate(candidate)))
    }

    /// A plain, positive name substring that every result must contain. The
    /// search uses it to scan the name buffer with `memmem` instead of testing
    /// every entry.
    pub fn anchor(&self) -> Option<(&str, bool)> {
        self.clauses
            .iter()
            .filter(|clause| clause.len() == 1 && !clause[0].negated)
            .filter_map(|clause| match &clause[0].kind {
                Kind::Text { needle, case, path: false, .. } => Some((needle.as_str(), *case)),
                _ => None,
            })
            .max_by_key(|(needle, _)| needle.len())
    }

    /// Positive name substrings, for highlighting matches in results.
    pub fn highlights(&self) -> Vec<(String, bool)> {
        self.clauses
            .iter()
            .flatten()
            .filter(|condition| !condition.negated)
            .filter_map(|condition| match &condition.kind {
                Kind::Text { needle, case, path: false, .. } if !needle.is_empty() => Some((needle.clone(), *case)),
                _ => None,
            })
            .collect()
    }

    pub fn parse(text: &str, options: Options, filter: Filter, clock: Clock) -> Result<Query, ParseError> {
        let mut query = Query::default();
        if options.regex {
            if !text.trim().is_empty() {
                let regex = build_regex(text, options.match_case)?;
                query.clauses.push(vec![Condition { kind: Kind::Regex { regex, path: options.match_path }, negated: false }]);
            }
        } else {
            query.add_tokens(&tokenize(text), options, clock)?;
        }
        if let Some(extra) = filter.query() {
            query.add_tokens(&tokenize(extra), options, clock)?;
        }
        query.clauses.sort_by_key(|clause| clause.iter().any(Condition::needs_metadata));
        Ok(query)
    }

    fn add_tokens(&mut self, tokens: &[String], options: Options, clock: Clock) -> Result<(), ParseError> {
        let mut join = false;
        for token in tokens {
            if token == "|" {
                join = !self.clauses.is_empty();
                continue;
            }
            let mut conditions = Vec::new();
            for alternative in split_outside_quotes(token, '|') {
                if let Some(condition) = parse_condition(&alternative, options, clock)? {
                    conditions.push(condition);
                }
            }
            if conditions.is_empty() {
                continue;
            }
            if join && !self.clauses.is_empty() {
                self.clauses.last_mut().unwrap().extend(conditions);
            } else {
                self.clauses.push(conditions);
            }
            join = token.ends_with('|');
        }
        Ok(())
    }
}

fn build_regex(pattern: &str, case: bool) -> Result<Regex, ParseError> {
    RegexBuilder::new(pattern)
        .case_insensitive(!case)
        .size_limit(8 << 20)
        .build()
        .map_err(|error| ParseError(error.to_string().lines().last().unwrap_or("").trim().to_owned()))
}

fn unquote(text: &str) -> String {
    text.replace('"', "")
}

fn parse_condition(token: &str, options: Options, clock: Clock) -> Result<Option<Condition>, ParseError> {
    let mut token = token;
    let mut negated = false;
    while let Some(rest) = token.strip_prefix('!') {
        negated = !negated;
        token = rest;
    }
    if token.is_empty() {
        return Ok(None);
    }
    let kind = positive_condition(token, options, clock)?;
    Ok(kind.map(|kind| Condition { kind, negated }))
}

fn text_kind(text: &str, options: Options, path: bool, case: bool) -> Option<Kind> {
    if text.is_empty() {
        return None;
    }
    if text.contains('*') || text.contains('?') {
        let last = text.rfind(['*', '?']).unwrap();
        let suffix = &text[last + 1..];
        return Some(Kind::Wildcard {
            pattern: text.chars().collect(),
            suffix: if case { suffix.to_owned() } else { fold(suffix) },
            case,
            path,
        });
    }
    Some(Kind::Text {
        needle: if case { text.to_owned() } else { fold(text) },
        case,
        whole_word: options.whole_word,
        path,
    })
}

fn positive_condition(token: &str, options: Options, clock: Clock) -> Result<Option<Kind>, ParseError> {
    let default_path = |text: &str| options.match_path || text.contains('\\');
    if let Some(colon) = token.find(':').filter(|&c| c > 0 && !token.starts_with('"')) {
        let function = token[..colon].to_ascii_lowercase();
        let argument = unquote(&token[colon + 1..]);
        match function.as_str() {
            "ext" => {
                let set = argument.split(';').map(|e| fold(e.trim().trim_start_matches('.'))).collect();
                return Ok(Some(Kind::Extension(set)));
            }
            "file" | "files" | "folder" | "folders" => {
                let kind = Kind::Directory(function.starts_with("folder"));
                let directory = Condition { kind, negated: false };
                return Ok(Some(match text_kind(&argument, options, default_path(&argument), options.match_case) {
                    Some(text) => Kind::All(vec![directory, Condition { kind: text, negated: false }]),
                    None => directory.kind,
                }));
            }
            "regex" => {
                let regex = build_regex(&argument, options.match_case)?;
                return Ok(Some(Kind::Regex { regex, path: options.match_path || argument.contains("\\\\") }));
            }
            "path" => return Ok(text_kind(&argument, options, true, options.match_case)),
            "case" => return Ok(text_kind(&argument, options, default_path(&argument), true)),
            "nocase" => return Ok(text_kind(&argument, options, default_path(&argument), false)),
            "size" => return Ok(parse_size(&argument)),
            "dm" | "datemodified" => return Ok(parse_date(&argument, clock)),
            _ => {}
        }
    }
    let text = unquote(token);
    Ok(text_kind(&text, options, default_path(&text), options.match_case))
}

fn split_comparison(argument: &str) -> (Op, &str) {
    for (prefix, op) in [(">=", Op::Ge), ("<=", Op::Le), (">", Op::Gt), ("<", Op::Lt), ("=", Op::Eq)] {
        if let Some(rest) = argument.strip_prefix(prefix) {
            return (op, rest.trim());
        }
    }
    (Op::Eq, argument.trim())
}

fn parse_size(argument: &str) -> Option<Kind> {
    let (op, value) = split_comparison(argument);
    const KB: i64 = 1024;
    let keyword = match value.to_ascii_lowercase().as_str() {
        "empty" => Some((Op::Eq, 0)),
        "tiny" => Some((Op::Le, 10 * KB)),
        "small" => Some((Op::Le, 100 * KB)),
        "medium" => Some((Op::Le, KB * KB)),
        "large" => Some((Op::Gt, 16 * KB * KB)),
        "huge" => Some((Op::Gt, 128 * KB * KB)),
        "gigantic" => Some((Op::Gt, KB * KB * KB)),
        _ => None,
    };
    if let Some((keyword_op, bytes)) = keyword {
        return Some(Kind::Size { op: if op == Op::Eq { keyword_op } else { op }, value: bytes });
    }
    let lower = value.to_ascii_lowercase();
    let digits_end = lower.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(lower.len());
    let number: f64 = lower[..digits_end].parse().ok()?;
    let multiplier = match lower[digits_end..].trim() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1024.0 * 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(Kind::Size { op, value: (number * multiplier) as i64 })
}

/// Days since 1601-01-01 for a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 584_694
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 584_694;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    (year, month, day)
}

fn parse_date(argument: &str, clock: Clock) -> Option<Kind> {
    let (op, value) = split_comparison(argument);
    let today = (clock.now_utc + clock.utc_offset).div_euclid(TICKS_PER_DAY);
    let (year, month, _) = civil_from_days(today);
    let weekday = (today + 1).rem_euclid(7);
    let week_start = today - (weekday + 6) % 7;
    let month_start = days_from_civil(year, month, 1);
    let next_month = if month == 12 { days_from_civil(year + 1, 1, 1) } else { days_from_civil(year, month + 1, 1) };
    let previous_month = if month == 1 { days_from_civil(year - 1, 12, 1) } else { days_from_civil(year, month - 1, 1) };
    let (start, end) = match value.to_ascii_lowercase().as_str() {
        "today" => (today, today + 1),
        "yesterday" => (today - 1, today),
        "thisweek" => (week_start, week_start + 7),
        "lastweek" => (week_start - 7, week_start),
        "thismonth" => (month_start, next_month),
        "lastmonth" => (previous_month, month_start),
        "thisyear" => (days_from_civil(year, 1, 1), days_from_civil(year + 1, 1, 1)),
        "lastyear" => (days_from_civil(year - 1, 1, 1), days_from_civil(year, 1, 1)),
        other => {
            let parts: Vec<i64> = other.split(['-', '/', '.']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
            match parts.as_slice() {
                [y] if *y > 1600 => (days_from_civil(*y, 1, 1), days_from_civil(*y + 1, 1, 1)),
                [y, m] if (1..=12).contains(m) => {
                    let end = if *m == 12 { days_from_civil(*y + 1, 1, 1) } else { days_from_civil(*y, *m + 1, 1) };
                    (days_from_civil(*y, *m, 1), end)
                }
                [y, m, d] if (1..=12).contains(m) && (1..=31).contains(d) => {
                    let start = days_from_civil(*y, *m, *d);
                    (start, start + 1)
                }
                _ => return None,
            }
        }
    };
    let to_utc = |days: i64| days * TICKS_PER_DAY - clock.utc_offset;
    Some(Kind::Date { op, start: to_utc(start), end: to_utc(end) })
}

fn split_outside_quotes(text: &str, separator: char) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut quoted = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c == separator && !quoted {
            parts.push(String::new());
        } else {
            parts.last_mut().unwrap().push(c);
        }
    }
    parts.retain(|p| !p.is_empty());
    parts
}

pub fn tokenize(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in text.chars() {
        if c == '"' {
            quoted = !quoted;
        }
        if c.is_whitespace() && !quoted {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        } else {
            current.push(c);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub fn filetime_from_civil(year: i64, month: i64, day: i64) -> i64 {
    days_from_civil(year, month, day) * TICKS_PER_DAY
}

pub fn civil_from_filetime(ticks: i64) -> (i64, i64, i64, i64, i64) {
    let days = ticks.div_euclid(TICKS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let seconds = ticks.rem_euclid(TICKS_PER_DAY) / 10_000_000;
    (year, month, day, seconds / 3600, (seconds / 60) % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_roundtrip() {
        assert_eq!(days_from_civil(1601, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 14)), (2026, 12, 14));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("Report.DOCX", &"*.docx".chars().collect::<Vec<_>>(), false));
        assert!(!wildcard_match("Report.DOCX", &"*.docx".chars().collect::<Vec<_>>(), true));
        assert!(wildcard_match("python3", &"py?hon*".chars().collect::<Vec<_>>(), false));
    }

    #[test]
    fn tokens_and_clauses() {
        let clock = Clock { now_utc: filetime_from_civil(2026, 12, 14), utc_offset: 0 };
        let query = Query::parse("a \"b c\" | d !e ext:jpg size:>1mb", Options::default(), Filter::All, clock).unwrap();
        assert_eq!(query.clauses.len(), 5);
        assert_eq!(query.clauses[1].len(), 2);
        assert!(query.clauses.last().unwrap()[0].needs_metadata());
        assert!(Query::parse("(", Options { regex: true, ..Default::default() }, Filter::All, clock).is_err());
    }
}
