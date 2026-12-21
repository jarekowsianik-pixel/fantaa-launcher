//! Read story saves from the Xbox cloud with the Xbox app's sign-in.
//!
//! A console syncs each save to Connected Storage as a container with the same
//! blobs the runtime keeps on disk. The Xbox app authorizes every request in a
//! small helper that runs inside its package (xbox_helper.ps1), so no password
//! or token reaches the launcher. The helper can only read, and only this
//! title's saves. Microsoft does not offer this to other apps: it can stop
//! working at any time.
//!
//! Adapted from GTA 6 Save to Anything by Noamb15
//! (https://github.com/Noamb15/gta6-save-to-anything, MIT, see
//! third-party/save-to-anything/LICENSE).
#![cfg_attr(not(windows), allow(dead_code))]

use std::{collections::BTreeSet, time::Duration};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;

const DATA: &str = "Save Game Data";
const NO_ANSWER: &str = "Xbox did not answer. Check your internet connection and try again.";
pub(super) const NO_SAVES: &str = "This Xbox account has no story saves in the cloud. Save on the console, quit the game, wait a minute and try again.";
const MAX_CONTAINERS: usize = 1_000;

struct Answer {
    status: u16,
    body: Vec<u8>,
}

/// Sends one read for a path below the title's storage. `true` asks for a new sign-in token.
type Read<'a> = &'a mut dyn FnMut(&str, bool) -> Result<Answer>;

fn quote(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b if b.is_ascii_alphanumeric() || b",-._~".contains(&b) => char::from(b).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

fn get(read: Read, path: &str, pause: Duration) -> Result<Answer> {
    let (mut refresh, mut last) = (false, None);
    for attempt in 0..4 {
        if attempt > 0 && last.is_some() {
            std::thread::sleep(pause * attempt);
        }
        match read(path, refresh) {
            Ok(answer) if answer.status == 401 && !refresh => refresh = true,
            Ok(answer) if answer.status == 429 || answer.status >= 500 => {
                last = Some(anyhow!("HTTP {}", answer.status));
            }
            Ok(answer) => return Ok(answer),
            Err(error) => last = Some(error),
        }
    }
    Err(last.unwrap_or_else(|| anyhow!("HTTP 401")).context(NO_ANSWER))
}

fn body(answer: Answer) -> Result<Vec<u8>> {
    ensure!(answer.status == 200, "Xbox refused to share the saves (HTTP {}).", answer.status);
    Ok(answer.body)
}

fn json(answer: Answer) -> Result<Value> {
    serde_json::from_slice(&body(answer)?).context("Reading the Xbox save list")
}

fn list(read: Read, pause: Duration) -> Result<BTreeSet<String>> {
    let (mut names, mut seen) = (BTreeSet::new(), BTreeSet::new());
    let mut path = "?maxItems=100".to_owned();
    loop {
        let answer = get(read, &path, pause)?;
        // An account that never saved this title on a console has no storage.
        if answer.status == 404 && seen.is_empty() {
            return Ok(names);
        }
        let page = json(answer)?;
        for blob in page["blobs"].as_array().context("Reading the Xbox save list")? {
            names.insert(blob["fileName"].as_str().context("Reading the Xbox save list")?.to_owned());
        }
        ensure!(names.len() <= MAX_CONTAINERS, "Too many saves in the Xbox cloud");
        let Some(next) = page["pagingInfo"]["continuationToken"].as_str().filter(|t| !t.is_empty()) else {
            return Ok(names);
        };
        ensure!(seen.insert(next.to_owned()), "The Xbox save list repeats itself");
        path = format!("?maxItems=100&continuationToken={}", quote(next));
    }
}

/// The reference of the save itself. The service lists blobs as a map or as an array.
fn save_atom(manifest: &Value) -> Option<String> {
    let field = |item: &Value, a: &str, b: &str| {
        item.get(a).or_else(|| item.get(b)).and_then(Value::as_str).map(str::to_owned)
    };
    let atom = match manifest.get("atoms").or_else(|| manifest.get("Atoms"))? {
        Value::Object(map) => map.get(DATA)?.as_str()?.to_owned(),
        Value::Array(list) => list
            .iter()
            .find(|item| field(item, "name", "Name").as_deref() == Some(DATA))
            .and_then(|item| field(item, "atom", "Atom"))?,
        _ => return None,
    };
    Some(if atom.contains(',') { atom } else { format!("{atom},binary") })
}

/// Every container's save, by container name. The caller checks and filters them.
fn download(read: Read, pause: Duration) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = Vec::new();
    let mut total = 0;
    for name in list(read, pause)? {
        let manifest = json(get(read, &format!("/{}", quote(&name)), pause)?)?;
        let Some(atom) = save_atom(&manifest) else {
            continue;
        };
        let save = body(get(read, &format!("/{}", quote(&atom)), pause)?)?;
        total += save.len() as u64;
        ensure!(total <= super::console::MAX_TOTAL, "Too many saves in the Xbox cloud");
        files.push((name, save));
    }
    if files.is_empty() {
        bail!(NO_SAVES);
    }
    Ok(files)
}

/// The signed-in Gamertag and its cloud saves.
#[cfg(windows)]
pub(super) fn fetch() -> Result<(String, Vec<(String, Vec<u8>)>)> {
    let mut helper = helper::Helper::start()?;
    let files = download(&mut |path, refresh| helper.get(path, refresh), Duration::from_secs(2))?;
    Ok((helper.gamertag.clone(), files))
}

#[cfg(not(windows))]
pub(super) fn fetch() -> Result<(String, Vec<(String, Vec<u8>)>)> {
    bail!("The Xbox app only runs on Windows.")
}

#[cfg(windows)]
mod helper {
    use std::{
        fs::{self, File},
        hash::{BuildHasher, Hasher, RandomState},
        io::{BufRead, BufReader, Write},
        path::PathBuf,
        process::Stdio,
        time::{Duration, Instant},
    };

    use anyhow::{Context, Result, anyhow, bail, ensure};
    use base64::{Engine, prelude::BASE64_STANDARD};
    use serde_json::{Value, json};

    use super::Answer;

    const SCRIPT: &str = include_str!("xbox_helper.ps1");
    const PACKAGE: &str = "Microsoft.GamingApp_8wekyb3d8bbwe";
    const MISSING: &str = "The Xbox app is not installed. Install it from the Microsoft Store, sign in with the account you play on and try again.";
    const SIGNED_OUT: &str = "The Xbox app is not signed in. Open it, sign in with the account you play on and try again.";
    const UNUSABLE: &str = "The Xbox app's sign-in could not be used. Update the Xbox app and Gaming Services in the Microsoft Store, then try again.";

    pub struct Helper {
        // Closing the pipe ends the helper.
        reader: BufReader<File>,
        writer: File,
        pub gamertag: String,
        _script: tempfile::TempDir,
    }

    /// Run a script inside the Xbox app's package and connect to its pipe.
    fn open(script: &str) -> Result<Helper> {
        let id: String = (0..2)
            .map(|_| format!("{:016x}", RandomState::new().build_hasher().finish()))
            .collect();
        let pipe = format!("FANTAA-Xbox-{id}");
        let dir = tempfile::Builder::new().prefix("fantaa-xbox-").tempdir()?;
        let file = dir.path().join("helper.ps1");
        fs::write(&file, script)?;
        let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let shell = root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        // Single quotes are doubled inside a PowerShell literal.
        let literal = |text: String| text.replace('\'', "''");
        let command = format!(
            "Invoke-CommandInDesktopPackage -PackageFamilyName '{PACKAGE}' -AppId 'Microsoft.Xbox.App' -Command '{}' -Args '{}' -PreventBreakaway -ErrorAction Stop",
            literal(shell.display().to_string()),
            literal(format!(
                "-NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File \"{}\" -PipeName {pipe}",
                file.display()
            )),
        );
        let started = crate::process::command(&shell)
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", &command])
            .stdin(Stdio::null())
            .output()
            .context(UNUSABLE)?;
        if !started.status.success() {
            let text = String::from_utf8_lossy(&started.stderr);
            let text: String = text.trim().chars().take(300).collect();
            return Err(anyhow!("{text}").context(UNUSABLE));
        }
        let (path, since) = (format!(r"\\.\pipe\{pipe}"), Instant::now());
        let pipe = loop {
            match File::options().read(true).write(true).open(&path) {
                Ok(pipe) => break pipe,
                Err(_) if since.elapsed() < Duration::from_secs(45) => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(error) => return Err(anyhow!(error).context(UNUSABLE)),
            }
        };
        Ok(Helper {
            writer: pipe.try_clone()?,
            reader: BufReader::new(pipe),
            gamertag: String::new(),
            _script: dir,
        })
    }

    impl Helper {
        pub fn start() -> Result<Self> {
            let installed = std::env::var_os("LOCALAPPDATA")
                .is_some_and(|local| PathBuf::from(local).join("Packages").join(PACKAGE).is_dir());
            ensure!(installed, MISSING);
            let mut helper = open(SCRIPT)?;
            let hello = helper.line().context(UNUSABLE)?;
            if hello["ok"] != true {
                let detail = anyhow!("{}", hello["detail"].as_str().unwrap_or_default().to_owned());
                return Err(detail.context(match hello["reason"].as_str() {
                    Some("not_signed_in") => SIGNED_OUT,
                    Some("xbox_live") => super::NO_ANSWER,
                    _ => UNUSABLE,
                }));
            }
            helper.gamertag = hello["gamertag"].as_str().unwrap_or_default().to_owned();
            Ok(helper)
        }

        fn line(&mut self) -> Result<Value> {
            let mut line = String::new();
            ensure!(self.reader.read_line(&mut line)? > 0, "The Xbox helper closed");
            Ok(serde_json::from_str(&line)?)
        }

        pub fn get(&mut self, path: &str, refresh: bool) -> Result<Answer> {
            let request = json!({ "path": path, "refresh": refresh });
            self.writer.write_all(format!("{request}\n").as_bytes())?;
            let answer = self.line()?;
            if let Some(error) = answer["error"].as_str() {
                bail!("{error}");
            }
            Ok(Answer {
                status: answer["status"]
                    .as_u64()
                    .and_then(|status| status.try_into().ok())
                    .context("Reading Xbox's answer")?,
                body: BASE64_STANDARD.decode(answer["body"].as_str().unwrap_or_default())?,
            })
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Replaces the sign-in and the network, and keeps the pipe, the address rules and the framing.
        #[test]
        #[ignore = "Starts a process inside the Xbox app's package, without its sign-in"]
        fn the_helper_starts_in_the_package_and_refuses_other_addresses() {
            let from = SCRIPT.find("    $reason = 'xbox_app'").unwrap();
            let to = SCRIPT.find("    Send-Line @{ ok = $true").unwrap();
            let fake = "    $tag = 'Tester'; $storage = 'x'\n    function Get-Signed($url, $h, $r) { @{ status = 200; body = [Convert]::ToBase64String($utf8.GetBytes(\"$url $r\")) } }\n";
            let mut helper = open(&format!("{}{fake}{}", &SCRIPT[..from], &SCRIPT[to..])).unwrap();
            assert_eq!(helper.line().unwrap()["gamertag"], "Tester");
            for path in ["?maxItems=100", "?maxItems=100&continuationToken=a%2Fb%3D", "/SARC0000,savedgame"] {
                assert_eq!(helper.get(path, false).unwrap().body, format!("x{path} False").as_bytes());
            }
            assert_eq!(helper.get("/a", true).unwrap().body, b"x/a True");
            for path in ["", "/../b", "/a/b", "/%2E%2E", "/%2fb", ".evil.example/", "@evil.example/", "/a?b=c", "/a\nb", "/a\n"] {
                assert!(helper.get(path, false).is_err(), "{path:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ok(value: Value) -> Result<Answer> {
        Ok(Answer { status: 200, body: value.to_string().into_bytes() })
    }

    fn status(status: u16) -> Result<Answer> {
        Ok(Answer { status, body: Vec::new() })
    }

    #[test]
    fn every_page_and_both_manifest_shapes_are_read_through_an_expired_token_and_a_busy_service() {
        let mut calls = Vec::new();
        let mut busy = true;
        let files = download(
            &mut |path, refresh| {
                calls.push(path.to_owned());
                match path {
                    "?maxItems=100" if !refresh => status(401),
                    "?maxItems=100" => ok(json!({
                        "blobs": [{ "fileName": "SARC0000,savedgame" }],
                        "pagingInfo": { "continuationToken": "a/b=" }
                    })),
                    "?maxItems=100&continuationToken=a%2Fb%3D" => ok(json!({
                        "blobs": [{ "fileName": "SARC0015,savedgame" }, { "fileName": "Other,savedgame" }]
                    })),
                    "/SARC0000,savedgame" if std::mem::take(&mut busy) => status(503),
                    "/SARC0000,savedgame" => ok(json!({ "atoms": [
                        { "name": "Save Game Header", "atom": "h" },
                        { "name": "Save Game Data", "atom": "one" }
                    ] })),
                    "/SARC0015,savedgame" => ok(json!({ "atoms": { "Save Game Data": "two,binary" } })),
                    "/Other,savedgame" => ok(json!({ "atoms": {} })),
                    "/one,binary" => Ok(Answer { status: 200, body: b"first".to_vec() }),
                    "/two,binary" => Ok(Answer { status: 200, body: b"second".to_vec() }),
                    other => panic!("{other}"),
                }
            },
            Duration::ZERO,
        )
        .unwrap();
        let expected = [("SARC0000,savedgame", "first"), ("SARC0015,savedgame", "second")];
        assert_eq!(files, expected.map(|(name, data)| (name.to_owned(), data.as_bytes().to_vec())));
        assert_eq!(calls.iter().filter(|c| *c == "/SARC0000,savedgame").count(), 2);
    }

    #[test]
    fn an_empty_account_a_refusal_and_a_lost_connection_are_told_apart() {
        let run = |answer: fn() -> Result<Answer>| {
            let mut calls = 0;
            let error = download(
                &mut |_, _| {
                    calls += 1;
                    answer()
                },
                Duration::ZERO,
            )
            .unwrap_err();
            (error.to_string(), calls)
        };
        assert_eq!(run(|| status(404)), (NO_SAVES.into(), 1));
        assert_eq!(run(|| ok(json!({ "blobs": [] }))), (NO_SAVES.into(), 1));
        assert_eq!(run(|| status(403)), ("Xbox refused to share the saves (HTTP 403).".into(), 1));
        assert_eq!(run(|| Err(anyhow!("offline"))), (NO_ANSWER.into(), 4));
        // A list that never ends must not loop.
        let endless = || ok(json!({ "blobs": [], "pagingInfo": { "continuationToken": "x" } }));
        assert_eq!(run(endless), ("The Xbox save list repeats itself".into(), 2));
    }
}
