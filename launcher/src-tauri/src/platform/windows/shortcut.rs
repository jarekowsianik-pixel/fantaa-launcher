use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};

use crate::{quick_play::ARG, shortcut::Entry};
#[cfg(test)]
use ::windows::Win32::System::Com::STGM_READ;
use ::windows::Win32::{
    System::Com::{CoTaskMemFree, STGM_READWRITE},
    UI::Shell::{FOLDERID_Desktop, KF_FLAG_DEFAULT, SHGetKnownFolderPath},
};
use ::windows::{
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            DELETE, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
            FILE_SHARE_READ, FileDispositionInfo, SetFileInformationByHandle,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile, IPersistStream,
        },
        UI::{
            Shell::{
                IShellLinkDataList, IShellLinkW, SHCreateMemStream, SLDF_RUNAS_USER, ShellLink,
            },
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
    core::{HSTRING, Interface},
};
use anyhow::{Context, Result, ensure};

/// Points existing shortcuts and taskbar pins at the launcher's new name.
/// Everything else the player set on them is kept.
pub(crate) fn follow(old: &Path, new: &Path) {
    let roaming = std::env::var_os("APPDATA").map(std::path::PathBuf::from);
    let pins = roaming.map(|dir| dir.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"));
    // SAFETY: a plain query for a folder. The returned string is copied and freed.
    let desktop = unsafe {
        SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok().and_then(|path| {
            let text = path.to_string().ok();
            CoTaskMemFree(Some(path.0.cast()));
            text.map(std::path::PathBuf::from)
        })
    };
    for dir in [desktop, pins].into_iter().flatten() {
        follow_in(&dir, old, new);
    }
}

fn follow_in(dir: &Path, old: &Path, new: &Path) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            && let Err(error) = retarget(&path, old, new)
        {
            eprintln!("Updating {}: {error:#}", path.display());
        }
    }
}

fn retarget(path: &Path, old: &Path, new: &Path) -> Result<()> {
    let same = |text: &[u16]| Path::new(&string(text)).as_os_str().eq_ignore_ascii_case(old);
    with_link(|link, file| {
        let (mut target, mut icon) = ([0; 32768], [0; 32768]);
        let mut index = 0;
        // SAFETY: the buffers live through each call. The target is never resolved or run.
        unsafe {
            file.Load(&HSTRING::from(path), STGM_READWRITE)?;
            link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
            if !same(&target) {
                return Ok(());
            }
            link.GetIconLocation(&mut icon, &mut index)?;
            link.SetPath(&HSTRING::from(new))?;
            if same(&icon) {
                link.SetIconLocation(&HSTRING::from(new), index)?;
            }
            file.Save(&HSTRING::from(path), true)?;
        }
        Ok(())
    })
}

#[cfg(test)]
#[test]
fn shortcuts_follow_a_new_launcher_name_and_keep_everything_else() {
    let temp = tempfile::tempdir().unwrap();
    let (old, new) = (temp.path().join("vodka-launcher.exe"), temp.path().join("FANTAA Launcher.exe"));
    let other = temp.path().join("other.exe");
    for exe in [&old, &new, &other] {
        std::fs::write(exe, b"fixture").unwrap();
    }
    let link = |name: &str| temp.path().join(name);
    write(&link("play.lnk"), &old, Entry::QuickPlay).unwrap();
    write(&link("open.lnk"), &old, Entry::Launcher).unwrap();
    write(&link("other.lnk"), &other, Entry::Launcher).unwrap();
    std::fs::write(link("broken.lnk"), b"not a link").unwrap();
    let kept = std::fs::read(link("other.lnk")).unwrap();
    // The old program is gone by then.
    std::fs::remove_file(&old).unwrap();
    follow_in(temp.path(), &old, &new);
    assert!(inspect(&link("play.lnk"), &new).unwrap() == Some(Entry::QuickPlay));
    assert!(inspect(&link("open.lnk"), &new).unwrap() == Some(Entry::Launcher));
    assert_eq!(std::fs::read(link("other.lnk")).unwrap(), kept);
}

pub(crate) const NAME: &str = "FANTAA.lnk";
pub(crate) const ALTERNATE: Option<&str> = Some("FANTAA (quick play).lnk");
const PLAY: &str = "Play FANTAA";

fn with_link<T>(action: impl FnOnce(&IShellLinkW, &IPersistFile) -> Result<T>) -> Result<T> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: every successful CoInitializeEx, including S_FALSE, needs a matching call.
            unsafe { CoUninitialize() }
        }
    }
    // SAFETY: all interfaces stay on this thread and drop before the apartment.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let _apartment = Apartment;
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let file = link.cast()?;
    action(&link, &file)
}

fn string(buf: &[u16]) -> OsString {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..len])
}

pub(crate) fn inspect(path: &Path, exe: &Path) -> Result<Option<Entry>> {
    inspect_file(&File::open(path)?, exe)
}

fn inspect_file(file: &File, exe: &Path) -> Result<Option<Entry>> {
    // Parse the exact handle we will mark for deletion. Never reopen the
    // desktop name through COM, and bound reads of unrelated desktop files.
    const LIMIT: u64 = 1024 * 1024;
    let mut data = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut data)?;
    if data.is_empty() || data.len() as u64 > LIMIT {
        return Ok(None);
    }
    with_link(|link, _| {
        let mut target = [0; 32768];
        let mut args = [0; 256];
        let mut description = [0; 256];
        // SAFETY: the buffers live through each call. Do not resolve or execute the target.
        unsafe {
            let stream = SHCreateMemStream(Some(&data)).context("Reading the desktop shortcut")?;
            if link.cast::<IPersistStream>()?.Load(&stream).is_err() {
                return Ok(None);
            }
            link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
            link.GetArguments(&mut args)?;
            link.GetDescription(&mut description)?;
        }
        if Path::new(&string(&target)) != exe {
            return Ok(None);
        }
        let args = string(&args);
        let description = string(&description);
        if args.is_empty() {
            return Ok(Some(Entry::Launcher));
        }
        if args != ARG || description != PLAY {
            return Ok(None);
        }
        let mut folder = [0; 32768];
        let mut icon = [0; 32768];
        let mut index = -1;
        // SAFETY: read only the loaded link, with live output buffers.
        unsafe {
            link.GetWorkingDirectory(&mut folder)?;
            link.GetIconLocation(&mut icon, &mut index)?;
            let flags = link.cast::<IShellLinkDataList>()?.GetFlags()?;
            Ok((Path::new(&string(&icon)) == exe
                && index == 0
                && Some(Path::new(&string(&folder))) == exe.parent()
                && link.GetHotkey()? == 0
                && link.GetShowCmd()? == SW_SHOWNORMAL
                && flags & SLDF_RUNAS_USER.0 as u32 == 0)
                .then_some(Entry::QuickPlay))
        }
    })
}

pub(crate) fn remove(
    path: &Path,
    exe: &Path,
    original: &same_file::Handle,
    before_delete: impl FnOnce(),
) -> Result<()> {
    // Pin the actual entry against writes and renames. A replacement never
    // needs moving back, even when it has read-only attributes or hard links.
    let file = File::options()
        .access_mode((DELETE | FILE_GENERIC_READ).0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .context("Opening the desktop shortcut for removal")?;
    let pinned = same_file::Handle::from_file(file)?;
    ensure!(
        &pinned == original
            && pinned.as_file().metadata()?.is_file()
            && inspect_file(pinned.as_file(), exe)? == Some(Entry::QuickPlay),
        "The desktop shortcut changed. The file was kept."
    );
    before_delete();
    let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the handle and disposition remain valid through this call.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(pinned.as_file().as_raw_handle()),
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    }
    .context("Removing the desktop shortcut")
}

pub(crate) fn write(path: &Path, exe: &Path, entry: Entry) -> Result<()> {
    let dir = HSTRING::from(exe.parent().unwrap());
    let target = HSTRING::from(exe);
    with_link(|link, file| {
        // SAFETY: all inputs are owned, NUL-terminated UTF-16 strings.
        unsafe {
            link.SetPath(&target)?;
            link.SetWorkingDirectory(&dir)?;
            link.SetIconLocation(&target, 0)?;
            if entry != Entry::Launcher {
                link.SetArguments(&HSTRING::from(ARG))?;
                link.SetDescription(&HSTRING::from(PLAY))?;
            }
            file.Save(&HSTRING::from(path), true)?;
        }
        Ok(())
    })
}

#[cfg(test)]
pub(crate) fn customize(path: &Path) -> Result<()> {
    with_link(|link, file| {
        // SAFETY: only the test fixture is loaded and saved.
        unsafe {
            file.Load(&HSTRING::from(path), STGM_READ)?;
            link.SetHotkey(0x0241)?;
            link.SetWorkingDirectory(&HSTRING::from(path.parent().unwrap()))?;
            link.SetIconLocation(&HSTRING::from(path), 2)?;
            let data = link.cast::<IShellLinkDataList>()?;
            data.SetFlags(data.GetFlags()? | SLDF_RUNAS_USER.0 as u32)?;
            file.Save(&HSTRING::from(path), true)?;
        }
        Ok(())
    })
}

#[test]
fn shell_link_has_the_launcher_icon_and_working_directory() {
    let dir = tempfile::tempdir().unwrap();
    let exe = dir.path().join("vodka-launcher.exe");
    std::fs::write(&exe, b"fixture").unwrap();
    let path = dir.path().join(NAME);
    write(&path, &exe, Entry::QuickPlay).unwrap();
    with_link(|link, file| {
        let mut folder = [0; 1024];
        let mut icon = [0; 1024];
        let mut index = -1;
        // SAFETY: the output buffers and index remain valid for each call.
        unsafe {
            file.Load(&HSTRING::from(path.as_path()), STGM_READ)?;
            link.GetWorkingDirectory(&mut folder)?;
            link.GetIconLocation(&mut icon, &mut index)?;
        }
        assert_eq!(Path::new(&string(&folder)), dir.path());
        assert_eq!(Path::new(&string(&icon)), exe);
        assert_eq!(index, 0);
        Ok(())
    })
    .unwrap();
}
