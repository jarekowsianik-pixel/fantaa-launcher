//! The names of our two programs on disk. Packages keep the names every
//! released updater looks for, so an update or a rollback always goes through
//! them. The new launcher then gives the engine its own name.
use std::{
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

pub const CORE: &str = "fantaa-engine.exe";
pub const LAUNCHER: &str = "FANTAA Launcher.exe";
pub const PACKAGED_CORE: &str = "vodka.exe";
pub const PACKAGED_LAUNCHER: &str = "vodka-launcher.exe";

pub fn is_core(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(CORE) || name.eq_ignore_ascii_case(PACKAGED_CORE)
}

pub fn is_launcher(name: &OsStr) -> bool {
    name.eq_ignore_ascii_case(LAUNCHER) || name.eq_ignore_ascii_case(PACKAGED_LAUNCHER)
}

/// The engine in this folder, or where a package would put it.
pub fn core_in(dir: &Path) -> PathBuf {
    let own = dir.join(CORE);
    if own.is_file() { own } else { dir.join(PACKAGED_CORE) }
}

/// Only files of this very build are touched, so another launcher that shares
/// the folder keeps its own. The saved path follows when the settings load.
pub fn tidy(launcher: &Path, build: &str, build_of: impl Fn(&Path) -> Option<String>) {
    let Some(dir) = launcher.parent() else { return };
    let ours = |path: &Path| path.is_file() && build_of(path).as_deref() == Some(build);
    let packaged = dir.join(PACKAGED_CORE);
    // A running engine cannot be replaced. The next start tries again.
    if ours(&packaged)
        && let Err(error) = fs::rename(&packaged, dir.join(CORE))
    {
        eprintln!("Keeping the packaged engine name for now: {error}");
    }
    let extra = dir.join(PACKAGED_LAUNCHER);
    if launcher.file_name().is_some_and(|name| name.eq_ignore_ascii_case(LAUNCHER)) && ours(&extra) {
        let _ = fs::remove_file(extra);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_of_this_build_are_renamed_or_removed() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let build_of = |path: &Path| fs::read_to_string(path).ok();
        let names = || {
            let mut names: Vec<_> = fs::read_dir(dir).unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        };
        let launcher = dir.join(LAUNCHER);
        fs::write(&launcher, "new").unwrap();
        fs::write(dir.join(PACKAGED_CORE), "other").unwrap();
        fs::write(dir.join(PACKAGED_LAUNCHER), "other").unwrap();
        tidy(&launcher, "new", build_of);
        assert_eq!(names(), [LAUNCHER, PACKAGED_LAUNCHER, PACKAGED_CORE]);
        assert_eq!(core_in(dir), dir.join(PACKAGED_CORE));

        // After an update from an older release, over a stale engine.
        fs::write(dir.join(CORE), "old").unwrap();
        fs::write(dir.join(PACKAGED_CORE), "new").unwrap();
        fs::write(dir.join(PACKAGED_LAUNCHER), "new").unwrap();
        tidy(&dir.join(PACKAGED_LAUNCHER), "new", build_of);
        assert!(dir.join(PACKAGED_LAUNCHER).is_file(), "removed the running launcher");
        tidy(&launcher, "new", build_of);
        assert_eq!(names(), [LAUNCHER, CORE]);
        assert_eq!(fs::read_to_string(core_in(dir)).unwrap(), "new");
    }
}
