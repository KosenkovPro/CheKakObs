//! Read just the named Start menu shortcut. No Resolve, shell launch or save.
//! Pass an in-memory copy to the Shell Link object, never a path from the link.
use super::super::inventory;
use super::{Check, State, State::*, require};
use std::{io::Read, path::Path};
use windows::{
    Win32::{
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, IPersistStream,
        },
        UI::Shell::{
            FOLDERID_Programs, IShellLinkW, KF_FLAG_DONT_VERIFY, SHCreateMemStream,
            SHGetKnownFolderPath, SLGP_RAWPATH, ShellLink,
        },
    },
    core::Interface,
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: this guard is local to the successful CoInitializeEx call.
        unsafe { CoUninitialize() };
    }
}

fn read(exe: &str) -> Check<State> {
    // SAFETY: fresh thread, no COM objects survive the apartment guard.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
        .ok()
        .map_err(|_| Unavailable)?;
    let _apartment = Apartment;
    // SAFETY: the OS returns a task-allocated, NUL-terminated known folder.
    let folder = unsafe {
        let raw = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DONT_VERIFY, None)
            .map_err(|_| Unavailable)?;
        let text = raw.to_string();
        CoTaskMemFree(Some(raw.0.cast()));
        text.map_err(|_| Unavailable)?
    };
    let folder = Path::new(&folder);
    if !folder.is_absolute()
        || !matches!(folder.components().next(),
        Some(std::path::Component::Prefix(p)) if matches!(p.kind(), std::path::Prefix::Disk(_)))
    {
        return Err(Unavailable);
    }
    let _dir = inventory::directory(folder).map_err(|_| Unavailable)?;
    let file = inventory::plain_file(&folder.join("CheKakObs.lnk")).map_err(|e| match e {
        "missing" => Absent,
        "link" => Different,
        _ => Unavailable,
    })?;
    const LIMIT: u64 = 1024 * 1024;
    let mut bytes = vec![];
    file.take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Unavailable)?;
    require(!bytes.is_empty() && bytes.len() <= LIMIT as usize)?;
    let mut buf = vec![0u16; 32768];
    let mut field = |get: &dyn Fn(&mut [u16]) -> windows::core::Result<()>| -> Check<String> {
        buf.fill(0);
        get(&mut buf).map_err(|_| Different)?;
        let end = buf.iter().position(|c| *c == 0).ok_or(Different)?;
        require(end + 1 < buf.len())?;
        String::from_utf16(&buf[..end]).map_err(|_| Different)
    };
    // SAFETY: use only the fixed Windows ShellLink class, initialized on this
    // thread. Stream bytes and all output buffers remain live across calls.
    unsafe {
        let stream = SHCreateMemStream(Some(&bytes)).ok_or(Unavailable)?;
        let link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|_| Unavailable)?;
        let persist: IPersistStream = link.cast().map_err(|_| Unavailable)?;
        persist.Load(&stream).map_err(|_| Different)?;
        require(
            field(&|b| link.GetDescription(b))? == "CheKakObs (pro.kosenkov.chekakobs)"
                && field(&|b| link.GetArguments(b))?.is_empty()
                && link.GetHotkey().map_err(|_| Different)? == 0
                && link.GetShowCmd().map_err(|_| Different)?.0 == 1,
        )?;
        let target = field(&|b| link.GetPath(b, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32))?;
        let path = Path::new(&target);
        require(
            path.is_absolute()
                && target.to_ascii_lowercase().ends_with(r"\chekakobs.exe")
                && !target.contains('"')
                && !target.chars().any(char::is_control),
        )?;
        let working = field(&|b| link.GetWorkingDirectory(b))?;
        require(
            path.parent()
                .and_then(Path::to_str)
                .is_some_and(|p| p.eq_ignore_ascii_case(&working)),
        )?;
        let mut index = -1;
        buf.fill(0);
        link.GetIconLocation(&mut buf, &mut index)
            .map_err(|_| Different)?;
        let end = buf.iter().position(|c| *c == 0).ok_or(Different)?;
        require(
            index == 0
                && String::from_utf16(&buf[..end])
                    .map_err(|_| Different)?
                    .eq_ignore_ascii_case(&target),
        )?;
        Ok(if target.eq_ignore_ascii_case(exe) {
            Current
        } else {
            Other
        })
    }
}

pub(super) fn inspect(exe: &str) -> State {
    // The calling CLI or GPUI worker may already be in a different apartment.
    let exe = exe.to_owned();
    std::thread::Builder::new()
        .name("start-menu-inspection".into())
        .spawn(move || read(&exe).unwrap_or_else(|state| state))
        .ok()
        .and_then(|job| job.join().ok())
        .unwrap_or(Unavailable)
}
