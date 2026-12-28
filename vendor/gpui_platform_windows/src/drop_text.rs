//! CheKakObs: read the actual OLE drop, never the clipboard.
use super::clipboard::LockedGlobal;
use chekakobs_drop::{LIMIT, Payload, clean};
use windows::Win32::Foundation::S_OK;
use windows::Win32::System::{
    Com::*,
    DataExchange::RegisterClipboardFormatW,
    Ole::{CF_UNICODETEXT, ReleaseStgMedium},
};

fn formats() -> [FORMATETC; 2] {
    let html = unsafe { RegisterClipboardFormatW(windows::core::w!("HTML Format")) };
    [html as u16, CF_UNICODETEXT.0].map(|cf| FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as _,
    })
}

pub(super) fn available(object: &IDataObject) -> bool {
    formats()
        .iter()
        .any(|f| f.cfFormat != 0 && unsafe { object.QueryGetData(f) == S_OK })
}

fn extract(object: &IDataObject, kind: &FORMATETC, html: bool) -> Option<String> {
    if kind.cfFormat == 0 {
        return None;
    }
    struct Medium(STGMEDIUM);
    impl Drop for Medium {
        fn drop(&mut self) {
            unsafe { ReleaseStgMedium(&mut self.0) };
        }
    }
    let medium = Medium(unsafe { object.GetData(kind) }.ok()?);
    if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return None;
    }
    // The global lock is dropped before releasing its owning STGMEDIUM.
    let locked = LockedGlobal::lock(unsafe { medium.0.u.hGlobal })?;
    let data = locked.as_bytes();
    if html {
        if data.len() > LIMIT + 8192 {
            return None;
        }
        let data = data.split(|b| *b == 0).next()?;
        let text = std::str::from_utf8(data).ok()?;
        if !text.starts_with("Version:") {
            return clean(text.to_owned());
        }
        let field = |key: &str| {
            text.lines()
                .take(16)
                .find_map(|s| s.strip_prefix(key))?
                .trim()
                .parse::<usize>()
                .ok()
        };
        let fragment = field("StartFragment:")
            .zip(field("EndFragment:"))
            .and_then(|(start, end)| text.get(start..end))
            .or_else(|| {
                text.split_once("<!--StartFragment-->")?
                    .1
                    .split_once("<!--EndFragment-->")
                    .map(|p| p.0)
            })?;
        clean(fragment.to_owned())
    } else {
        if data.len() > 2 * LIMIT + 2 {
            return None;
        }
        let units = data
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .take_while(|u| *u != 0);
        clean(
            char::decode_utf16(units)
                .collect::<Result<String, _>>()
                .ok()?,
        )
    }
}

pub(super) fn read(object: &IDataObject) -> Option<Payload> {
    let [rich, plain] = formats();
    let payload = Payload {
        html: extract(object, &rich, true),
        plain: extract(object, &plain, false),
    };
    (payload.html.is_some() || payload.plain.is_some()).then_some(payload)
}
