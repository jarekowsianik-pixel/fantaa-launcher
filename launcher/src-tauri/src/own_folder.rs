//! FANTAA used to share its settings folder with the original VODKA launcher.
//! The first start with a folder of its own copies what is there. The shared
//! folder is only read, so the other launcher keeps its settings and saves.
use std::{
    fs, io,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use crate::{settings, shader_import};

/// The identifier both launchers used.
pub const SHARED: &str = "app.skuza.vodka";
const CONFIG: &str = "launcher-config.json";
const CACHE: &str = "cache";
/// Present until the prepared shaders have been brought over too.
const PENDING: &str = "bring-shaders.txt";
/// The first release that keeps its settings and saves apart.
const FIRST_SEPARATE: &str = "1.0.13";

/// Whether this release uses the same folder as we do.
pub fn separate(version: &str) -> bool {
    !crate::updater::is_newer(version, FIRST_SEPARATE)
}

/// The folder to use now. If the copy cannot be completed, this start still
/// uses the shared folder, so nothing is missing, and the next one tries again.
pub fn choose(own: PathBuf, launcher: &Path) -> PathBuf {
    let Some(shared) = own.parent().map(|dir| dir.join(SHARED)) else {
        return own;
    };
    if own == shared || own.join(CONFIG).exists() || !shared.join(CONFIG).is_file() {
        return own;
    }
    match adopt(&shared, &own, launcher.parent()) {
        Ok(()) => own,
        Err(error) => {
            eprintln!("Keeping the shared settings folder for now: {error:#}");
            shared
        }
    }
}

/// The configuration is written last. Until then the copy is not in use.
fn adopt(shared: &Path, own: &Path, beside: Option<&Path>) -> Result<()> {
    let bytes = fs::read(shared.join(CONFIG))?;
    let text = std::str::from_utf8(&bytes)?.trim_start_matches('\u{feff}');
    let mut config: Value = serde_json::from_str(text).context("Reading the shared settings")?;
    fs::create_dir_all(own)?;
    for entry in fs::read_dir(shared)? {
        let entry = entry?;
        let name = entry.file_name();
        // The browser profile and logs belong to the launcher that wrote them.
        // A hundred thousand shaders can take minutes. They follow once the window is open.
        if name != CONFIG && name != CACHE && name != "webview" && name != "logs" {
            carry(&entry.path(), &own.join(name), true)?;
        }
    }
    if shared.join(CACHE).is_dir() {
        fs::write(own.join(PENDING), "")?;
    }
    if let Some(paths) = config.get_mut("paths").and_then(Value::as_object_mut) {
        for path in paths.values_mut() {
            if let Some(moved) = path.as_str().and_then(|path| rebase(path, shared, own)) {
                *path = moved.into();
            }
        }
        // The other launcher's settings can name its own core.
        if let Some(core) = beside.map(crate::names::core_in).filter(|core| core.is_file()) {
            paths.insert("larpExe".into(), core.to_string_lossy().into());
        }
    }
    settings::atomic_write(&own.join(CONFIG), &serde_json::to_vec_pretty(&config)?)?;
    ensure!(own.join(CONFIG).is_file(), "The settings were not saved");
    Ok(())
}

/// Whether the shaders still have to be brought over to this folder.
pub fn shaders_pending(own: &Path) -> bool {
    own.join(PENDING).is_file()
}

/// Brings them over and returns how many files were added. An interrupted copy
/// continues with what is missing.
pub fn bring_shaders(own: &Path) -> io::Result<u64> {
    if !shaders_pending(own) {
        return Ok(0);
    }
    let shared = own.with_file_name(SHARED).join(CACHE);
    let added = if shared.is_dir() { carry(&shared, &own.join(CACHE), false)? } else { 0 };
    fs::remove_file(own.join(PENDING))?;
    Ok(added)
}

fn rebase(path: &str, from: &Path, to: &Path) -> Option<String> {
    let from = from.to_str()?;
    let head = path.get(..from.len())?;
    let rest = &path[from.len()..];
    (head.eq_ignore_ascii_case(from) && (rest.is_empty() || rest.starts_with(['\\', '/'])))
        .then(|| format!("{}{rest}", to.display()))
}

/// Finished cache entries never change and are linked. Everything else is copied.
/// Unless the `whole` folder matters, a file in use is left out: a cache is refilled.
fn carry(from: &Path, to: &Path, whole: bool) -> io::Result<u64> {
    let mut added = 0;
    let kind = fs::symlink_metadata(from)?.file_type();
    if kind.is_dir() {
        // The game's unpacked data can take many gigabytes and is made again.
        if from.file_name().is_some_and(|name| name == "dstorage") {
            return Ok(0);
        }
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            added += carry(&entry.path(), &to.join(entry.file_name()), whole)?;
        }
    } else if kind.is_file() {
        let entry = from.file_name().and_then(|name| name.to_str()).is_some_and(shader_import::is_entry);
        // Entries never change, so one that is already there is complete.
        if entry && !whole && to.exists() {
            return Ok(0);
        }
        if entry && fs::hard_link(from, to).is_ok() {
            return Ok(1);
        }
        // An interrupted earlier attempt may have left an older or partial copy.
        match fs::copy(from, to) {
            Err(error) if whole => return Err(error),
            _ => added += 1,
        }
    }
    Ok(added)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_releases_before_the_split_share_the_other_folder() {
        for (version, own) in [("1.0.8", false), ("1.0.12", false), ("1.0.13", true), ("1.0.14", true), ("1.1.0", true)] {
            assert_eq!(separate(version), own, "{version}");
        }
    }

    fn put(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn the_first_start_copies_everything_once_and_leaves_the_shared_folder_alone() {
        let temp = tempfile::tempdir().unwrap();
        let shared = temp.path().join(SHARED);
        let own = temp.path().join("app.fantaa.launcher");
        let launcher = temp.path().join("app/vodka-launcher.exe");
        assert_eq!(choose(own.clone(), &launcher), own);
        assert!(!own.exists());

        put(temp.path().join("app/vodka.exe"), "core");
        let at = |rest: &str| shared.join(rest).display().to_string();
        let config = serde_json::json!({
            "paths": { "gameDir": "D:/Game", "larpExe": "D:/VODKA/vodka.exe", "dataDir": at("data"),
                       "cacheDir": at("cache").to_uppercase(), "modsDir": format!("{}-mods", shared.display()) },
            "language": "pl"
        });
        put(shared.join(CONFIG), &format!("\u{feff}{config}"));
        put(shared.join("data/7952987A/save"), "progress");
        let entry = format!("cache/shaders/0f/{}", "a".repeat(62));
        put(shared.join(&entry), "shader");
        put(shared.join("cache/pipelines/created-pipelines.bin"), "list");
        put(shared.join("cache/dstorage/unpacked"), "large");
        put(shared.join("webview/profile"), "");

        assert_eq!(choose(own.clone(), &launcher), own);
        let saved: Value = serde_json::from_slice(&fs::read(own.join(CONFIG)).unwrap()).unwrap();
        let path = |key: &str| PathBuf::from(saved["paths"][key].as_str().unwrap());
        assert_eq!(path("gameDir"), Path::new("D:/Game"));
        assert_eq!(path("larpExe"), temp.path().join("app/vodka.exe"));
        assert_eq!(path("dataDir"), own.join("data"));
        assert!(path("cacheDir").starts_with(&own));
        assert_eq!(path("modsDir"), PathBuf::from(format!("{}-mods", shared.display())));
        assert_eq!(saved["language"], "pl");
        // The window opens before the shaders are copied. A stopped copy continues.
        assert!(shaders_pending(&own) && !own.join("cache").exists());
        let second = format!("cache/shaders/0f/{}", "b".repeat(62));
        put(shared.join(&second), "shader");
        put(own.join(&second), "shader");
        assert_eq!(bring_shaders(&own).unwrap(), 2);
        assert!(!shaders_pending(&own));
        assert_eq!(bring_shaders(&own).unwrap(), 0);
        assert_eq!(fs::read(own.join(&entry)).unwrap(), b"shader");
        assert!(!own.join("cache/dstorage").exists() && !own.join("webview").exists());

        // The two sides are independent from now on.
        fs::write(own.join("data/7952987A/save"), "mine").unwrap();
        fs::write(own.join("cache/pipelines/created-pipelines.bin"), "longer").unwrap();
        assert_eq!(fs::read(shared.join("data/7952987A/save")).unwrap(), b"progress");
        assert_eq!(fs::read(shared.join("cache/pipelines/created-pipelines.bin")).unwrap(), b"list");
        assert_eq!(fs::read_to_string(shared.join(CONFIG)).unwrap(), format!("\u{feff}{config}"));
        assert_eq!(choose(own.clone(), &launcher), own);
        assert_eq!(fs::read(own.join("data/7952987A/save")).unwrap(), b"mine");
    }

    #[test]
    fn an_unusable_copy_keeps_the_shared_folder() {
        let temp = tempfile::tempdir().unwrap();
        let shared = temp.path().join(SHARED);
        let own = temp.path().join("app.fantaa.launcher");
        put(shared.join(CONFIG), "{");
        assert_eq!(choose(own.clone(), Path::new("")), shared);
        assert!(!own.join(CONFIG).exists());
        put(shared.join(CONFIG), "{}");
        assert_eq!(choose(own.clone(), Path::new("")), own);
    }
}
