# gpui_platform_macos 0.3.0

Apache-2.0. Upstream crates.io source at 531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. See LICENSE-APACHE. CheKakObs adds bounded external text and HTML drop handling and the local chekakobs-drop dependency. Modified source files carry CheKakObs comments.

CheKakObs 1.0.1 adds interface zoom at the platform window boundary. Shared input, resize and layout conversion lives in ../chekakobs_zoom.rs. Native display scale and saved placement stay unchanged.

CheKakObs 1.0.1 also defers AppKit termination to the main queue while the desktop checks unfinished input, saves and recovery handles. AppKit receives a cancellation if the session cannot be saved.

CheKakObs 1.0.1 modifies the Apache-2.0 AppKit backend for conversion between display coordinates during tab drags, zoom delegation and saved pre-zoom bounds. The shared zoom adapter exposes the active interface factor.
