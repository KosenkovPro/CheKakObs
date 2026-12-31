//! Shared Windows resources for the desktop, CLI and standalone MCP binaries.
//! Cargo invokes this in the owning package, so the server keeps its own version.
use std::{fs, path::Path};

pub fn embed(out: &Path, binary: &str, description: &str, icon: bool) {
    println!("cargo:rerun-if-changed=../windows_version.rs");
    let version = env!("CARGO_PKG_VERSION");
    let major = env!("CARGO_PKG_VERSION_MAJOR").parse::<u16>().unwrap();
    let minor = env!("CARGO_PKG_VERSION_MINOR").parse::<u16>().unwrap();
    let patch = env!("CARGO_PKG_VERSION_PATCH").parse::<u16>().unwrap();
    let pre = env!("CARGO_PKG_VERSION_PRE");
    let flags = if pre.is_empty() { 0 } else { 2 }; // VS_FF_PRERELEASE
    let revision = pre
        .rsplit('.')
        .next()
        .and_then(|n| n.parse::<u16>().ok())
        .unwrap_or(0);
    let icon_line = if icon { "1 ICON \"CheKakObs.ico\"" } else { "" };
    let resource = format!(
        r#"{icon_line}
1 VERSIONINFO
FILEVERSION {major},{minor},{patch},{revision}
PRODUCTVERSION {major},{minor},{patch},{revision}
FILEFLAGSMASK 0x3fL
FILEFLAGS {flags}
FILEOS 0x40004L
FILETYPE 1
FILESUBTYPE 0
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "Kosenkov Ivan\0"
            VALUE "FileDescription", "{description}\0"
            VALUE "FileVersion", "{version}\0"
            VALUE "InternalName", "{binary}\0"
            VALUE "LegalCopyright", "Copyright (c) 2026 Kosenkov Ivan\0"
            VALUE "OriginalFilename", "{binary}.exe\0"
            VALUE "ProductName", "CheKakObs\0"
            VALUE "ProductVersion", "{version}\0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#
    );
    let rc = out.join(format!("{binary}.rc"));
    fs::write(&rc, resource).expect("write Windows resources");
    embed_resource::compile_for(rc, [binary], embed_resource::ParamsIncludeDirs([out]))
        .manifest_required()
        .expect("embed Windows resources");
}
