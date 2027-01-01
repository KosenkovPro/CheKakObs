#![windows_subsystem = "windows"]

include!("main.rs");

// An allocated section survives release stripping. The CLI and MCP binaries
// must never carry this section, even though they may know the expected ID.
#[used]
#[cfg_attr(not(target_os = "macos"), unsafe(link_section = ".ckgui"))]
#[cfg_attr(target_os = "macos", unsafe(link_section = "__TEXT,__ckgui"))]
static GUI_IMAGE: [u8; updates::GUI_ID.len()] = *updates::GUI_ID.as_bytes().first_chunk().unwrap();

fn main() -> std::process::ExitCode {
    std::hint::black_box(&GUI_IMAGE);
    desktop_main()
}
