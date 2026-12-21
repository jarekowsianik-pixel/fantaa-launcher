//! Release selection is repeated at install time. The UI supplies a tag, never URLs.
use super::*;
use serde::de::DeserializeOwned;

// v0.4.15 introduced the shared launcher/core build stamp.
const FIRST_PAIRED_BUILD: &str = "0.4.15";

pub(super) fn stable(tag: &str) -> Option<SemVer> {
    let version = parse_semver(tag)?;
    (tag == format!("v{}.{}.{}", version.major, version.minor, version.patch)).then_some(version)
}

fn rollback_version(tag: &str) -> Result<SemVer> {
    let version = stable(tag).context("Choose a stable release tag such as v0.6.2")?;
    ensure!(
        version >= parse_semver(FIRST_PAIRED_BUILD).unwrap()
            && version != parse_semver(CURRENT_VERSION).context("Invalid launcher version")?,
        "Choose another FANTAA release from v{FIRST_PAIRED_BUILD} onward"
    );
    Ok(version)
}

pub(super) fn response_text(response: reqwest::blocking::Response, limit: u64) -> Result<String> {
    ensure!(allowed_response_url(response.url()), "Unexpected release host");
    let mut text = String::new();
    response.take(limit + 1).read_to_string(&mut text)?;
    ensure!(
        text.len() as u64 <= limit,
        "Release response exceeds size limit"
    );
    Ok(text)
}

fn fetch<T: DeserializeOwned>(source: Source, suffix: &str) -> Result<T> {
    // Nobody publishes this fork on the mirror. Its account name is free for anyone
    // to register there, so never take update metadata or checksums from it.
    ensure!(source == Source::GitHub, "This build only updates from GitHub");
    let client = http_client(Duration::from_secs(20))?;
    let mut request = client.get(format!("{}{suffix}", source.api()));
    if source == Source::GitHub {
        request = request
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
    } else {
        request = request.header("Accept", "application/json");
    }
    let name = source.name();
    let response = request
        .send()
        .with_context(|| format!("Checking {name} for releases"))?;
    ensure!(
        response.status().is_success(),
        "{name} returned HTTP {}",
        response.status()
    );
    serde_json::from_str(&response_text(response, 8 * 1024 * 1024)?)
        .with_context(|| format!("Parsing {name} release metadata"))
}

fn info(source: Source, release: GitHubRelease, requested: Option<&str>) -> Result<UpdateInfo> {
    let tag = release.tag_name.as_str();
    ensure!(
        !release.draft && !release.prerelease && stable(tag).is_some(),
        "Expected a stable release"
    );
    if let Some(expected) = requested {
        ensure!(
            tag == expected,
            "Requested {expected}, but {} returned {tag}",
            source.name()
        );
    }
    let page = source.page();
    let release_url = format!("{page}/tag/{tag}");
    ensure!(release.html_url == release_url, "Unexpected release page");
    let asset = |name: &str| -> Result<&GitHubAsset> {
        let mut matches = release
            .assets
            .iter()
            .filter(|a| a.name.eq_ignore_ascii_case(name));
        let file = matches
            .next()
            .with_context(|| format!("{tag} is missing {name}"))?;
        ensure!(
            matches.next().is_none() && file.name == name,
            "Ambiguous release asset {name}"
        );
        ensure!(
            file.browser_download_url == format!("{page}/download/{tag}/{name}"),
            "Unexpected {name} URL for {tag}"
        );
        Ok(file)
    };
    let zip = asset(ASSET_NAME)?;
    let sums = asset(CHECKSUMS_NAME)?;
    ensure!(
        (1..=MAX_RELEASE_ZIP).contains(&zip.size) && (1..=65536).contains(&sums.size),
        "Invalid release asset size"
    );
    let latest_version = tag[1..].to_owned();
    Ok(UpdateInfo {
        current_version: CURRENT_VERSION.to_owned(),
        update_available: is_newer(CURRENT_VERSION, &latest_version),
        latest_version,
        release_name: release
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| tag.to_owned()),
        release_url,
        notes: release.body.unwrap_or_default(),
        asset_url: Some(zip.browser_download_url.clone()),
        asset_size: Some(zip.size),
        checksums_url: Some(sums.browser_download_url.clone()),
        source: source.name().to_owned(),
    })
}

pub(super) fn release(source: Source, tag: Option<&str>) -> Result<UpdateInfo> {
    let suffix = match tag {
        Some(tag) => {
            ensure!(stable(tag).is_some(), "Invalid release tag");
            format!("/tags/{tag}")
        }
        None => "/latest".to_owned(),
    };
    match fetch(source, &suffix).and_then(|found| info(source, found, tag)) {
        // The API allows 60 anonymous requests an hour for each address, which
        // other people and programs behind the same connection share.
        Err(api) if source == Source::GitHub => from_pages(tag)
            .map_err(|pages| anyhow!("{api:#}. Release page: {pages:#}")),
        result => result,
    }
}

/// The same release from GitHub's ordinary pages, which have no such limit.
/// These carry no notes. `info` applies the same checks as to the API's answer.
fn from_pages(tag: Option<&str>) -> Result<UpdateInfo> {
    let client = http_client(Duration::from_secs(20))?;
    let page = Source::GitHub.page();
    let head = |url: String| -> Result<reqwest::blocking::Response> {
        let response = client.head(&url).send().context("Checking the release page")?;
        ensure!(allowed_response_url(response.url()), "Unexpected release host");
        ensure!(response.status().is_success(), "GitHub returned HTTP {}", response.status());
        Ok(response)
    };
    let tag = match tag {
        Some(tag) => tag.to_owned(),
        None => page_tag(head(format!("{page}/latest"))?.url()).context("GitHub did not name the latest release")?,
    };
    let assets = [ASSET_NAME, CHECKSUMS_NAME]
        .into_iter()
        .map(|name| {
            let url = format!("{page}/download/{tag}/{name}");
            // `content_length` describes the empty body of a HEAD response.
            let size = head(url.clone())?
                .headers()
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|size| size.to_str().ok()?.parse().ok())
                .with_context(|| format!("GitHub did not give the size of {name}"))?;
            Ok(GitHubAsset { name: name.to_owned(), size, browser_download_url: url })
        })
        .collect::<Result<_>>()?;
    let release = GitHubRelease {
        html_url: format!("{page}/tag/{tag}"),
        name: Some(format!("FANTAA Launcher {}", tag.trim_start_matches('v'))),
        body: None,
        draft: false,
        prerelease: false,
        assets,
        tag_name: tag.clone(),
    };
    info(Source::GitHub, release, Some(&tag))
}

/// `/releases/latest` redirects to the page of the latest release.
fn page_tag(url: &Url) -> Option<String> {
    let tag = url.as_str().strip_prefix(&format!("{}/tag/", Source::GitHub.page()))?;
    stable(tag).map(|_| tag.to_owned())
}

pub(super) fn rollback(tag: &str) -> Result<UpdateInfo> {
    rollback_version(tag)?;
    release(Source::GitHub, Some(tag)).or_else(|github| {
        release(Source::Mirror, Some(tag)).map_err(|mirror| {
            anyhow!("Could not verify {tag}. GitHub: {github:#}. Mirror: {mirror:#}")
        })
    })
}

fn eligible(source: Source, releases: Vec<GitHubRelease>) -> Vec<UpdateInfo> {
    let mut versions = std::collections::BTreeMap::new();
    for release in releases {
        if let Ok(version) = rollback_version(&release.tag_name)
            && let Ok(info) = info(source, release, None)
        {
            versions.entry(version).or_insert(info);
        }
    }
    versions.into_values().rev().collect()
}

fn list(source: Source) -> Result<Vec<UpdateInfo>> {
    let suffix = match source {
        Source::GitHub => "?per_page=100",
        Source::Mirror => "?limit=100",
    };
    Ok(eligible(source, fetch(source, suffix)?))
}

/// Every other release this launcher can install, newest first.
pub fn previous_releases() -> Result<Vec<UpdateInfo>> {
    list(Source::GitHub)
        .or_else(|api| list_from_feed().map_err(|feed| anyhow!("{api:#}. Release feed: {feed:#}")))
        .context("Could not list releases")
}

/// GitHub's release feed has no request limit but names only the ten newest
/// releases. Sizes and addresses are resolved when one is installed.
fn list_from_feed() -> Result<Vec<UpdateInfo>> {
    let client = http_client(Duration::from_secs(20))?;
    let response = client.get(format!("{}.atom", Source::GitHub.page())).send()?;
    ensure!(response.status().is_success(), "GitHub returned HTTP {}", response.status());
    Ok(feed_versions(&response_text(response, 8 * 1024 * 1024)?))
}

fn feed_versions(feed: &str) -> Vec<UpdateInfo> {
    let link = format!("href=\"{}/tag/", Source::GitHub.page());
    let tags: std::collections::BTreeMap<_, _> = feed
        .split(link.as_str())
        .skip(1)
        .filter_map(|rest| {
            let tag = rest.split('"').next()?;
            Some((rollback_version(tag).ok()?, tag))
        })
        .collect();
    tags.into_values()
        .rev()
        .map(|tag| UpdateInfo {
            current_version: CURRENT_VERSION.to_owned(),
            update_available: is_newer(CURRENT_VERSION, tag),
            latest_version: tag[1..].to_owned(),
            release_name: tag.to_owned(),
            release_url: format!("{}/tag/{tag}", Source::GitHub.page()),
            notes: String::new(),
            asset_url: None,
            asset_size: None,
            checksums_url: None,
            source: Source::GitHub.name().to_owned(),
        })
        .collect()
}

// The checksum authenticates the ZIP against the release metadata. Check the
// actual payload as well to catch mislabelled or mixed release artifacts.
pub(super) fn build_stamp(exe: &[u8]) -> Result<&[u8]> {
    ensure!(exe.starts_with(b"MZ"), "Not a FANTAA executable");
    let mut stamp = None;
    for (offset, _) in exe.iter().enumerate().filter(|(_, b)| **b == b'V') {
        let Some(id) = exe[offset..]
            .strip_prefix(b"VODKA-BUILD-ID:")
            .and_then(|tail| tail.get(..28))
        else {
            continue;
        };
        if id[..12].iter().all(u8::is_ascii_hexdigit)
            && id[12] == b'-'
            && id[13..27].iter().all(u8::is_ascii_digit)
            && id[27] == b';'
        {
            ensure!(
                stamp.is_none_or(|prev| prev == id),
                "Conflicting FANTAA build IDs"
            );
            stamp = Some(id);
        }
    }
    stamp.context("Missing FANTAA build ID")
}

// A suffix alone does not prove this is a self-update artifact. The runner
// also carries a build ID, so require the launcher's config filename as well.
pub(super) fn launcher_backup(bytes: &[u8]) -> bool {
    const CONFIG: &[u8] = b"launcher-config.json";
    build_stamp(bytes).is_ok() && bytes.windows(CONFIG.len()).any(|word| word == CONFIG)
}

pub(super) fn verify_pair(tag: &str, core: &[u8], launcher: &[u8]) -> Result<()> {
    let version = rollback_version(tag)?;
    ensure!(
        build_stamp(core)? == build_stamp(launcher)?,
        "Launcher and runner builds do not match"
    );
    // Tauri writes both file and product versions in VS_FIXEDFILEINFO.
    // Include its resource key and padding to avoid matching a stray DWORD.
    let ms =
        u32::from(u16::try_from(version.major)?) << 16 | u32::from(u16::try_from(version.minor)?);
    let ls = u32::from(u16::try_from(version.patch)?) << 16;
    let fixed: Vec<u8> = [0xfeef04bd, 0x10000, ms, ls, ms, ls]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let key = b"V\0S\0_\0V\0E\0R\0S\0I\0O\0N\0_\0I\0N\0F\0O\0\0\0\0\0";
    ensure!(
        launcher.iter().enumerate().any(|(i, byte)| *byte == 0xbd
            && launcher[..i].ends_with(key)
            && launcher[i..].starts_with(&fixed)),
        "Downloaded launcher does not report version {tag}"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(source: Source, tag: &str) -> GitHubRelease {
        GitHubRelease {
            tag_name: tag.into(),
            name: None,
            body: None,
            html_url: format!("{}/tag/{tag}", source.page()),
            draft: false,
            prerelease: false,
            assets: [ASSET_NAME, CHECKSUMS_NAME]
                .map(|name| GitHubAsset {
                    name: name.into(),
                    size: 42,
                    browser_download_url: format!("{}/download/{tag}/{name}", source.page()),
                })
                .into(),
        }
    }

    #[test]
    fn accepts_only_canonical_paired_older_versions() {
        for tag in [
            "0.5.0",
            "v0.5",
            "v00.5.0",
            "V0.5.0",
            "v0.5.0 ",
            "v0.5.0/../",
            "v0.5.0+local",
            "v0.5.1-beta",
            "v0.4.14",
            &format!("v{CURRENT_VERSION}"),
        ] {
            assert!(rollback_version(tag).is_err(), "{tag}");
        }
        assert!(rollback_version("v0.4.15").is_ok());
        // Somebody who went back can choose any newer release, not only the latest.
        assert!(rollback_version("v999.0.0").is_ok());
    }

    #[test]
    fn history_excludes_incomplete_drafts_and_duplicates_and_sorts_numerically() {
        let source = Source::GitHub;
        let mut input: Vec<_> = [
            "v0.4.15", "v0.5.0", "v0.4.15", "v0.4.10", "v0.5.1", "v0.5.2", "v0.5.3", "v0.5.4",
        ]
        .map(|tag| fixture(source, tag))
        .into();
        input[4].draft = true;
        input[5].prerelease = true;
        input[6].assets.pop();
        input[7].assets.remove(0);
        assert_eq!(
            eligible(source, input)
                .into_iter()
                .map(|i| i.latest_version)
                .collect::<Vec<_>>(),
            ["0.5.0", "0.4.15"]
        );
    }

    #[test]
    fn mirror_must_match_requested_tag_and_all_urls() {
        let mirror = Source::Mirror;
        let tag = "v0.5.0";
        assert!(info(mirror, fixture(mirror, tag), Some(tag)).is_ok());
        assert!(info(mirror, fixture(mirror, tag), Some("v0.5.1")).is_err());
        let mut bad = fixture(mirror, tag);
        bad.assets[1].browser_download_url = fixture(Source::GitHub, tag)
            .assets
            .remove(1)
            .browser_download_url;
        assert!(info(mirror, bad, Some(tag)).is_err());
        let mut dup = fixture(mirror, tag);
        dup.assets.push(fixture(mirror, tag).assets.remove(0));
        assert!(info(mirror, dup, Some(tag)).is_err());
    }

    #[test]
    fn launcher_must_match_tag_and_core_stamp() {
        let core = b"MZ...VODKA-BUILD-ID:123456789abc-20261212000000;";
        let mut exe = core.to_vec();
        for c in "VS_VERSION_INFO\0\0".encode_utf16() {
            exe.extend(c.to_le_bytes());
        }
        for word in [0xfeef04bdu32, 0x10000, 5, 0, 5, 0] {
            exe.extend(word.to_le_bytes());
        }
        verify_pair("v0.5.0", core, &exe).unwrap();
        assert!(verify_pair("v0.5.1", core, &exe).is_err());
        exe[20] = b'f';
        assert!(verify_pair("v0.5.0", core, &exe).is_err());
        assert!(build_stamp(b"MZ...VODKA-BUILD-ID:dev;").is_err());
    }

    #[test]
    fn missing_or_null_title_and_notes_use_the_release_tag() {
        for nullable in [false, true] {
            let mut json = serde_json::json!({
                "tag_name":"v0.5.0", "draft":false, "prerelease":false,
                "html_url":"https://github.com/jarekowsianik-pixel/fantaa-launcher/releases/tag/v0.5.0"
            });
            if nullable {
                json["name"] = serde_json::Value::Null;
                json["body"] = serde_json::Value::Null;
            }
            let mut release: GitHubRelease = serde_json::from_value(json).unwrap();
            release.assets = fixture(Source::GitHub, "v0.5.0").assets;
            let result = info(Source::GitHub, release, None).unwrap();
            assert_eq!(result.release_name, "v0.5.0");
            assert_eq!(result.notes, "");
        }
    }

    #[test]
    fn the_latest_page_names_a_stable_release_of_this_repository_only() {
        let page = Source::GitHub.page();
        let tag = |url: String| page_tag(&Url::parse(&url).unwrap());
        assert_eq!(tag(format!("{page}/tag/v1.0.8")).as_deref(), Some("v1.0.8"));
        for other in [
            page.clone(),
            format!("{page}/latest"),
            format!("{page}/tag/v1.0.8-beta.1"),
            format!("{page}/tag/v1.0.8/other"),
            "https://github.com/someone/else/releases/tag/v9.0.0".into(),
        ] {
            assert_eq!(tag(other.clone()), None, "{other}");
        }
    }

    #[test]
    fn the_release_feed_lists_other_stable_releases_of_this_repository() {
        let page = Source::GitHub.page();
        let link = |url: &str| format!("<link rel=\"alternate\" href=\"{url}\"/>\n");
        let feed = [
            link(&page),
            link(&format!("{page}/tag/v1.0.9")),
            link(&format!("{page}/tag/v1.0.11")),
            link(&format!("{page}/tag/v1.0.9")),
            link(&format!("{page}/tag/v1.0.12-rc.1")),
            link(&format!("{page}/tag/v{CURRENT_VERSION}")),
            link("https://github.com/someone/else/releases/tag/v1.0.10"),
        ]
        .concat();
        let found: Vec<_> = feed_versions(&feed).into_iter().map(|i| i.latest_version).collect();
        assert_eq!(found, ["1.0.11", "1.0.9"]);
    }

    #[test]
    #[ignore = "Live read-only request to GitHub"]
    fn the_live_release_feed_can_be_listed() {
        let found: Vec<_> = list_from_feed().unwrap().into_iter().map(|i| i.latest_version).collect();
        println!("{found:?}");
        assert!(found.contains(&"1.0.8".to_owned()));
    }

    #[test]
    #[ignore = "Live read-only request to GitHub"]
    fn release_pages_answer_without_the_api() {
        let latest = from_pages(None).unwrap();
        assert!(latest.asset_size.unwrap() > 1024 * 1024);
        let tag = format!("v{}", latest.latest_version);
        assert_eq!(from_pages(Some(&tag)).unwrap().asset_url, latest.asset_url);
        // Also usable while the API refuses requests.
        println!("{:?}", release(Source::GitHub, None).unwrap());
    }

    #[test]
    #[ignore = "Live read-only request to both release hosts"]
    fn official_history_and_mirror_tags_are_usable() {
        for source in [Source::GitHub, Source::Mirror] {
            let history = list(source).unwrap();
            let first = history.first().expect("no eligible versions");
            let tag = format!("v{}", first.latest_version);
            let exact = release(source, Some(&tag)).unwrap();
            assert_eq!(first.asset_url, exact.asset_url);
            assert_eq!(first.checksums_url, exact.checksums_url);
            assert_eq!(first.asset_size, exact.asset_size);
            println!("{source:?}: {} releases through {tag}", history.len());
        }
    }
}
