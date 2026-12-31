# gpui_platform_linux 0.3.0

Apache-2.0. Upstream crates.io source at 531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. See LICENSE-APACHE. CheKakObs adds bounded external text and HTML drop handling and the local chekakobs-drop dependency. Modified source files carry CheKakObs comments.

CheKakObs also modifies the X11 and Wayland clients and Wayland clipboard. X11 caches the item only after a successful write. Wayland keeps text per protocol source, assigns separate markers to clipboard and primary selection updates, checks the input serial before replacing local data and accepts UTF-8 text/plain.
