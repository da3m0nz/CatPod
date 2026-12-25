//! The platform-independent part of in-app updates: reading GitHub's
//! "latest release" answer, comparing versions and checking the download
//! against the release's SHA256SUMS.txt. The Windows side (download, run
//! the installer) is in `win::update`.

/// The repository whose releases are checked.
pub const LATEST_RELEASE: &str = "https://api.github.com/repos/da3m0nz/CatPod/releases/latest";
/// Release file names never change (see CLAUDE.md), so they can be looked up by name.
pub const SETUP_FILE: &str = "CatPod-Windows-Setup.exe";
pub const SUMS_FILE: &str = "SHA256SUMS.txt";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    /// Reads "1.2.3" or "v1.2.3". Anything after the patch number
    /// (such as "-beta") makes it a pre-release, which is never offered.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.trim();
        let text = text.strip_prefix('v').or_else(|| text.strip_prefix('V')).unwrap_or(text);
        let mut parts = text.split('.');
        let mut next = || parts.next()?.parse::<u32>().ok();
        let version = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(version)
    }

    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version(0, 0, 0))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// A newer release that can be installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub setup_url: String,
    pub sums_url: String,
}

/// Reads GitHub's answer for the latest release. Returns a release only when
/// it is newer than `current`, is not a draft or pre-release, and has both the
/// installer and the checksums.
pub fn newer_release(json: &str, current: Version) -> Option<Release> {
    if json_bool(json, "draft") == Some(true) || json_bool(json, "prerelease") == Some(true) {
        return None;
    }
    let version = Version::parse(&json_string(json, "tag_name")?)?;
    if version <= current {
        return None;
    }
    let urls = json_strings(json, "browser_download_url");
    let find = |name: &str| urls.iter().find(|u| u.rsplit('/').next() == Some(name) && u.starts_with("https://github.com/")).cloned();
    Some(Release { version, setup_url: find(SETUP_FILE)?, sums_url: find(SUMS_FILE)? })
}

/// The expected SHA-256 of `file` in a `sha256sum` listing, as 32 bytes.
pub fn checksum_for(sums: &str, file: &str) -> Option<[u8; 32]> {
    sums.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        let name = name.trim_start().trim_start_matches('*');
        (name == file).then(|| parse_hex(hash)).flatten()
    })
}

fn parse_hex(text: &str) -> Option<[u8; 32]> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, pair) in bytes.chunks(2).enumerate() {
        out[i] = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The first string value of `key`. GitHub's JSON has no escapes in the
/// fields read here (tags and URLs), so a full parser isn't needed; a value
/// with a backslash is refused rather than guessed.
fn json_string(json: &str, key: &str) -> Option<String> {
    json_strings(json, key).into_iter().next()
}

fn json_strings(json: &str, key: &str) -> Vec<String> {
    let needle = format!("\"{key}\"");
    let mut out = Vec::new();
    let mut rest = json;
    while let Some(i) = rest.find(&needle) {
        rest = &rest[i + needle.len()..];
        let after = rest.trim_start();
        let Some(after) = after.strip_prefix(':') else { continue };
        let after = after.trim_start();
        let Some(value) = after.strip_prefix('"') else { continue };
        let Some(end) = value.find('"') else { break };
        let value = &value[..end];
        if !value.contains('\\') {
            out.push(value.to_owned());
        }
    }
    out
}

fn json_bool(json: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\"");
    let i = json.find(&needle)?;
    let after = json[i + needle.len()..].trim_start().strip_prefix(':')?.trim_start();
    if after.starts_with("true") {
        Some(true)
    } else if after.starts_with("false") {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{
      "url": "https://api.github.com/repos/da3m0nz/CatPod/releases/1",
      "tag_name": "v1.2.0",
      "draft": false,
      "prerelease": false,
      "assets": [
        {"name": "CatPod-Windows-Setup.exe",
         "browser_download_url": "https://github.com/da3m0nz/CatPod/releases/download/v1.2.0/CatPod-Windows-Setup.exe"},
        {"name": "SHA256SUMS.txt",
         "browser_download_url": "https://github.com/da3m0nz/CatPod/releases/download/v1.2.0/SHA256SUMS.txt"}
      ]
    }"#;

    #[test]
    fn versions() {
        assert_eq!(Version::parse("v1.2.3"), Some(Version(1, 2, 3)));
        assert_eq!(Version::parse("1.10.0"), Some(Version(1, 10, 0)));
        assert_eq!(Version::parse("1.2"), None);
        assert_eq!(Version::parse("1.2.3-beta"), None);
        assert_eq!(Version::parse("1.2.3.4"), None);
        assert!(Version(1, 10, 0) > Version(1, 9, 9));
        assert_eq!(Version(1, 0, 2).to_string(), "1.0.2");
    }

    #[test]
    fn offers_only_newer_releases() {
        let release = newer_release(ANSWER, Version(1, 0, 0)).unwrap();
        assert_eq!(release.version, Version(1, 2, 0));
        assert!(release.setup_url.ends_with("/CatPod-Windows-Setup.exe"));
        assert!(release.sums_url.ends_with("/SHA256SUMS.txt"));
        assert_eq!(newer_release(ANSWER, Version(1, 2, 0)), None);
        assert_eq!(newer_release(ANSWER, Version(2, 0, 0)), None);
    }

    #[test]
    fn refuses_incomplete_or_unpublished_releases() {
        assert_eq!(newer_release(&ANSWER.replace("\"draft\": false", "\"draft\": true"), Version(1, 0, 0)), None);
        assert_eq!(newer_release(&ANSWER.replace("\"prerelease\": false", "\"prerelease\":true"), Version(1, 0, 0)), None);
        assert_eq!(newer_release(&ANSWER.replace("SHA256SUMS.txt\"}", "other.txt\"}"), Version(1, 0, 0)), None);
        let elsewhere = ANSWER.replace("https://github.com/da3m0nz/CatPod/releases/download/v1.2.0/CatPod", "https://example.com/CatPod");
        assert_eq!(newer_release(&elsewhere, Version(1, 0, 0)), None);
    }

    #[test]
    fn checksums() {
        let sums = "3e06563caa70ab8257c17e54ba8f83719399c21dca32c6fc16022e2bb8430d88  CatPod-Windows-Setup.exe\n\
                    746a017b87d6e22284a8f92946e8390ad58fdee24427bc11347ca0c12206339b *CatPod.exe\n";
        let setup = checksum_for(sums, SETUP_FILE).unwrap();
        assert_eq!(setup[0], 0x3e);
        assert_eq!(setup[31], 0x88);
        assert_eq!(checksum_for(sums, "CatPod.exe").unwrap()[0], 0x74);
        assert_eq!(checksum_for(sums, "missing.exe"), None);
        assert_eq!(checksum_for("abc  CatPod-Windows-Setup.exe", SETUP_FILE), None);
    }
}
