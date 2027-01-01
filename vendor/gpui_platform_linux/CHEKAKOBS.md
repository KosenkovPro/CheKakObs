# gpui_platform_linux 0.3.0

Apache-2.0. Upstream crates.io source at 531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. See LICENSE-APACHE. CheKakObs adds bounded external text and HTML drop handling and the local chekakobs-drop dependency. Modified source files carry CheKakObs comments.

CheKakObs also modifies the X11 and Wayland clients and Wayland clipboard. X11 caches the item only after a successful write. Wayland keeps text per protocol source, assigns separate markers to clipboard and primary selection updates, checks the input serial before replacing local data and accepts UTF-8 text/plain.

CheKakObs 1.0.1 adds interface zoom at the platform window boundary. Shared input, resize and layout conversion lives in ../chekakobs_zoom.rs. Native display scale and saved placement stay unchanged.

CheKakObs 1.0.1 modifies the Apache-2.0 X11 backend for RandR monitor identities, desktop work areas, display-change notifications, initial window placement and windowed bounds. The shared zoom adapter exposes the active interface factor for drag coordinates.

CheKakObs 1.0.1 updates src/linux/platform.rs for X11 and Wayland. File reveal checks the OpenDirectory portal response, respects cancellation and uses FileManager1.ShowItems before falling back to opening a directory. The portal descriptor is opened without following the final symlink or waiting on a pipe.

CheKakObs 1.0.1 routes local document opening through the X11 and Wayland clients in src/linux. Wayland forwards the activation token. OpenFile receives a regular file descriptor. Native launchers are available as a fallback after checking file identity. Both portal paths respect explicit cancellation and denial.

CheKakObs 1.0.1 modifies src/linux/wayland/client.rs and window.rs to use xdg-output logical monitor geometry, account for rotation with wl_output alone, order displays by position, and refresh a surface's output selection on mode changes and disconnection. Surface scale events take priority over integer output scale.
