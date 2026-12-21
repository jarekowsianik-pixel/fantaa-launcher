//! Reuse shaders another launcher built on the same core has already prepared.
//!
//! Every entry is named by a hash of what it was made from, and the core checks
//! its contents before use. Entries from another version or graphics driver are
//! never matched or are refused and made again, so a foreign cache can only
//! save work. The other launcher's files are only read.

use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{Reply, first_run};

/// Written into the cache once its import has finished.
const MARKER: &str = "shader-import.txt";
const SHADERS: &str = "shaders";
const BLOBS: &str = "blobs";
const SEARCH_DEPTH: usize = 6;
const SEARCH_TIME: Duration = Duration::from_secs(20);
const WORKERS: usize = 4;
/// Room to leave on the disk when entries must be copied from another drive.
const SPARE_GB: f64 = 15.0;

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    shaders: u64,
    pipelines: u64,
}

/// Runs once for each cache folder, before its first preparation or start.
#[tauri::command]
pub async fn import_shader_cache(state: tauri::State<'_, crate::Launcher>, cache_dir: PathBuf, game_dir: PathBuf) -> Reply<Imported> {
    let base = state.base.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Our own shaders from before the settings folder moved come first.
        #[cfg(windows)]
        if cache_dir.starts_with(&base) {
            let shaders = crate::own_folder::bring_shaders(&base).map_err(|e| e.to_string())?;
            if shaders > 0 {
                return Ok(Imported { shaders, pipelines: 0 });
            }
        }
        #[cfg(not(windows))]
        let _ = base;
        if !cache_dir.is_absolute() || done(&cache_dir) {
            return Ok(Imported::default());
        }
        let sources = sources(&cache_dir, &game_dir, first_run::search_roots(), Instant::now() + SEARCH_TIME);
        import(&cache_dir, &sources).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A cleared cache is imported again even if the marker was left behind.
fn done(cache: &Path) -> bool {
    cache.join(MARKER).is_file() && is_cache(cache)
}

fn sources(dest: &Path, game: &Path, roots: Vec<PathBuf>, deadline: Instant) -> Vec<PathBuf> {
    // The core's own default, then folders beside the game, then every drive.
    let mut found = Vec::new();
    let mut add = |dir: PathBuf| {
        let same = |other: &Path| match (dir.canonicalize(), other.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => dir == other,
        };
        if is_cache(&dir) && !same(dest) && !found.iter().any(|other: &PathBuf| same(other)) {
            found.push(dir);
        }
    };
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")));
    // An empty list of roots also keeps tests away from the user's own caches.
    if let Some(base) = base.filter(|_| !roots.is_empty()) {
        add(base.join("larp").join("cache"));
    }
    if game.is_absolute() {
        add(game.join("cache"));
        if let Some(parent) = game.parent() {
            add(parent.join("cache"));
        }
    }
    let mut queue: VecDeque<(PathBuf, usize)> = roots.into_iter().map(|root| (root, 0)).collect();
    while let Some((dir, depth)) = queue.pop_front() {
        if Instant::now() >= deadline {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children = Vec::new();
        let mut candidate = false;
        for entry in entries.flatten() {
            // Links and junctions are not folders here, so a cycle cannot trap the search.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let name = entry.file_name();
            candidate |= name.eq_ignore_ascii_case(SHADERS);
            if depth < SEARCH_DEPTH && !first_run::skipped(&name.to_string_lossy()) {
                children.push((entry.path(), depth + 1));
            }
        }
        if candidate && is_cache(&dir) {
            add(dir);
        } else {
            queue.extend(children);
        }
    }
    found
}

/// `<dir>/shaders/<2 hex digits>/<62 hex digits>`, the core's layout.
fn is_cache(dir: &Path) -> bool {
    buckets(&dir.join(SHADERS))
        .iter()
        .take(4)
        .any(|bucket| entries(bucket).next().is_some())
}

fn hex(name: &str) -> bool {
    name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The name of a finished shader or pipeline inside its two-digit folder.
pub(crate) fn is_entry(name: &str) -> bool {
    matches!(name.len(), 30 | 62) && hex(name)
}

fn buckets(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_dir())
                && entry.file_name().to_str().is_some_and(|name| name.len() == 2 && hex(name))
        })
        .map(|entry| entry.path())
        .collect()
}

/// Finished entries only. Files still being written have another name.
fn entries(bucket: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(bucket)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            entry.file_type().is_ok_and(|kind| kind.is_file())
                && entry.file_name().to_str().is_some_and(is_entry)
        })
        .map(|entry| entry.path())
}

fn import(dest: &Path, sources: &[PathBuf]) -> io::Result<Imported> {
    let mut total = Imported::default();
    for source in sources {
        total.shaders += tree(&source.join(SHADERS), &dest.join(SHADERS))?;
        let (from, to) = (source.join("pipelines"), dest.join("pipelines"));
        total.pipelines += tree(&from.join(BLOBS), &to.join(BLOBS))?;
        lists(&from, &to)?;
        lists(&from.join(BLOBS), &to.join(BLOBS))?;
    }
    fs::create_dir_all(dest)?;
    let list: String = sources.iter().map(|dir| format!("{}\n", dir.display())).collect();
    fs::write(dest.join(MARKER), list)?;
    Ok(total)
}

/// Adds the entries `to` lacks and returns how many there were.
fn tree(from: &Path, to: &Path) -> io::Result<u64> {
    let buckets = buckets(from);
    let (next, added) = (AtomicUsize::new(0), AtomicU64::new(0));
    let work = || -> io::Result<()> {
        while let Some(bucket) = buckets.get(next.fetch_add(1, Relaxed)) {
            let folder = to.join(bucket.file_name().unwrap_or_default());
            fs::create_dir_all(&folder)?;
            for entry in entries(bucket) {
                if place(&entry, &folder.join(entry.file_name().unwrap_or_default()))? {
                    added.fetch_add(1, Relaxed);
                }
            }
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..WORKERS).map(|_| scope.spawn(work)).collect();
        workers.into_iter().try_for_each(|worker| {
            worker.join().unwrap_or_else(|_| Err(io::Error::other("Shader import stopped")))
        })
    })?;
    Ok(added.into_inner())
}

/// The core replaces an entry by renaming a new file over it and never writes
/// into one, so a hard link takes no space and cannot change the original.
fn place(from: &Path, to: &Path) -> io::Result<bool> {
    match fs::hard_link(from, to) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // Another drive, or a file system without links.
        Err(_) => copy(from, to),
    }
}

/// These lists are appended to, so they are copied, and only into a cache without its own.
fn lists(from: &Path, to: &Path) -> io::Result<()> {
    for entry in fs::read_dir(from).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let known = name.to_str().is_some_and(|name| {
            matches!(name, "created-pipelines.bin" | "created-shaders.bin" | "drawn-pipelines.txt" | "quad-pipelines.txt")
                || (name.starts_with("warm-manifest-") && name.ends_with(".bin"))
        });
        if known && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            fs::create_dir_all(to)?;
            copy(&entry.path(), &to.join(name))?;
        }
    }
    Ok(())
}

fn copy(from: &Path, to: &Path) -> io::Result<bool> {
    if to.exists() {
        return Ok(false);
    }
    #[cfg(windows)]
    if crate::platform::checks::free_gb(to).is_some_and(|free| free < SPARE_GB) {
        return Err(io::Error::from(io::ErrorKind::StorageFull));
    }
    // A name the core ignores until the whole file is there.
    let part = to.with_extension("import.tmp");
    match fs::copy(from, &part).and_then(|_| fs::rename(&part, to)) {
        Ok(()) => Ok(true),
        Err(error) => {
            let _ = fs::remove_file(&part);
            // The other launcher may replace or clear an entry meanwhile.
            if error.kind() == io::ErrorKind::NotFound { Ok(false) } else { Err(error) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    #[test]
    fn finds_another_cache_and_adds_only_finished_missing_entries() {
        let temp = tempfile::tempdir().unwrap();
        let other = temp.path().join("Games/Other launcher/cache");
        let dest = temp.path().join("mine/cache");
        let (a, b) = ("a".repeat(62), "b".repeat(62));
        put(other.join("shaders/0f").join(&a), "theirs");
        put(other.join("shaders/0f").join(&b), "theirs");
        put(other.join("shaders/0f/.tmp-12-0"), "partial");
        put(other.join("shaders/translation-distrust-1-2"), "");
        put(other.join("pipelines/blobs/10").join("c".repeat(30)), "blob");
        put(other.join("pipelines/created-pipelines.bin"), "list");
        put(other.join("pipelines/blobs/warm-manifest-v2-1.bin"), "manifest");
        put(other.join("dstorage/data"), "large");
        put(dest.join("shaders/0f").join(&a), "mine");
        // A folder that is only called shaders is not a cache.
        put(temp.path().join("project/shaders/0f/readme.txt"), "");

        let sources = sources(&dest, Path::new(""), vec![temp.path().to_owned()], soon());
        assert!(sources.contains(&other) && !sources.contains(&dest), "{sources:?}");
        assert!(!sources.contains(&temp.path().join("project")));

        assert!(!done(&dest));
        assert_eq!(import(&dest, std::slice::from_ref(&other)).unwrap(), Imported { shaders: 1, pipelines: 1 });
        assert!(done(&dest));
        assert_eq!(fs::read(dest.join("shaders/0f").join(&a)).unwrap(), b"mine");
        assert_eq!(fs::read(dest.join("shaders/0f").join(&b)).unwrap(), b"theirs");
        for absent in ["shaders/0f/.tmp-12-0", "shaders/translation-distrust-1-2", "dstorage"] {
            assert!(!dest.join(absent).exists(), "{absent}");
        }
        assert!(dest.join("pipelines/blobs/warm-manifest-v2-1.bin").is_file());

        // Appending to our list leaves the other launcher's alone.
        fs::write(dest.join("pipelines/created-pipelines.bin"), "longer list").unwrap();
        assert_eq!(fs::read(other.join("pipelines/created-pipelines.bin")).unwrap(), b"list");
        assert_eq!(import(&dest, &[other]).unwrap(), Imported::default());
    }

    #[test]
    fn a_cleared_cache_is_imported_again() {
        let temp = tempfile::tempdir().unwrap();
        import(temp.path(), &[]).unwrap();
        assert!(temp.path().join(MARKER).is_file() && !done(temp.path()));
    }
}
