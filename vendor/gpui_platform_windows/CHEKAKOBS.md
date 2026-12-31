# gpui_platform_windows 0.3.0

Apache-2.0. Upstream crates.io source at 531fd5df2f7fb9c6f8406f885c5254dfa5755ba9. See LICENSE-APACHE. CheKakObs adds bounded external text and HTML drop handling and the local chekakobs-drop dependency. Modified source files carry CheKakObs comments.

CheKakObs also modifies src/display.rs, src/events.rs and src/window.rs and adds src/display/placement.rs. These changes translate workspace coordinates, track physical monitors across DPI transitions, and recover inaccessible windows after display changes without requesting activation.

The Windows backend also keeps the original fullscreen restore rectangle and monitor geometry together. It remaps that rectangle when the target work area or scale changes, reapplies fullscreen bounds on display changes, and uses the actual client area when a DPI transition omits WM_SIZE.

CheKakObs modifies src/gpui_platform_windows.rs, src/window.rs and src/events.rs to provide UI-thread interface zoom. Rendering, input, IME and direct manipulation use the combined monitor and application scale. Saved placement, screen coordinates and frame constraints stay in monitor units. An asynchronous private window message updates existing clients without changing their physical bounds.
