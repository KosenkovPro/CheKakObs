use std::{ffi::OsStr, path::Path};

pub(super) fn current() -> String {
    let vars = [
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "DISPLAY",
        "XDG_SESSION_ID",
    ]
    .map(|name| std::env::var_os(name).filter(|s| !s.is_empty()));
    identify(vars.each_ref().map(|s| s.as_deref()))
}

fn identify([wayland, runtime, x11, login]: [Option<&OsStr>; 4]) -> String {
    if let Some(name) = wayland {
        // The compositor may export its socket as a basename or absolute
        // path. DISPLAY can describe a separate, optional XWayland server.
        let socket = Path::new(name);
        if socket.is_absolute() {
            return format!("wayland:{socket:?}");
        }
        if let Some(dir) = runtime.map(Path::new).filter(|p| p.is_absolute()) {
            return format!("wayland:{:?}", dir.join(socket));
        }
        return format!("wayland:{login:?}:{socket:?}");
    }
    if let Some(name) = x11 {
        // The default screen can be explicit. Preserve hostname, transport
        // and non-default screens (including forwarded SSH displays).
        let Some(text) = name.to_str() else {
            return format!("x11:{name:?}");
        };
        let canonical = text
            .strip_suffix(".0")
            .filter(|s| {
                s.rsplit_once(':')
                    .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
            .unwrap_or(text);
        return format!("x11:{canonical:?}");
    }
    format!("login:{runtime:?}:{login:?}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_and_terminal_share_only_the_same_graphical_endpoint() {
        let session = |v: [Option<&str>; 4]| identify(v.map(|s| s.map(OsStr::new)));
        let runtime = Some("/run/user/1010");
        let wayland = session([Some("wayland-0"), runtime, Some(":0"), Some("3")]);
        assert_eq!(
            wayland,
            session([Some("/run/user/1010/wayland-0"), runtime, None, None])
        );
        assert_ne!(
            wayland,
            session([Some("wayland-1"), runtime, Some(":0"), Some("3")])
        );
        assert_ne!(
            wayland,
            session([Some("wayland-0"), Some("/other"), None, None])
        );
        let x = session([None, runtime, Some(":0"), Some("3")]);
        assert_ne!(wayland, x);
        assert_eq!(x, session([None, None, Some(":0.0"), None]));
        for other in [":0.1", ":1", "localhost:0", "localhost:10.0"] {
            assert_ne!(x, session([None, runtime, Some(other), Some("3")]));
        }
    }
}
