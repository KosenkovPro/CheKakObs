// Cargo harness=false still enables cfg(test). Keep this entry point out of
// the application and use the exact same smoke fixture and restart stages.
#![allow(dead_code, unused_imports)]

#[cfg(not(windows))]
include!("main.rs");

#[cfg(windows)]
fn main() {
    println!("Windows uses the ignored smoke::native_editor unit test");
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    use std::{
        env,
        process::{Command, ExitCode},
    };
    let args = env::args().skip(1).collect::<Vec<_>>();
    // A package-wide test invocation must never open a GUI.
    if args.is_empty() {
        println!("native-ui skipped (requires explicit --run-native)");
        return ExitCode::SUCCESS;
    }
    assert_eq!(env::var("CK_SECOND").as_deref(), Ok("1"));
    if args == ["--run-native"] {
        let profile = tempfile::tempdir().expect("create isolated profile");
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .arg("--isolated-native")
            .env("LOCALAPPDATA", profile.path());
        for name in [
            "CK_TEST_BOARD_STAGE",
            "CK_BENCH",
            "CK_TABS",
            "CK_HIT_BENCH",
            "CK_TREE_BENCH",
            "CK_INPUT_BENCH",
            "CK_SEARCH_BENCH",
        ] {
            command.env_remove(name);
        }
        let status = command.status().expect("start isolated UI process");
        return if status.success() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let restart = args
        == [
            "--ignored",
            "--exact",
            "smoke::native_editor",
            "--nocapture",
        ];
    assert!(
        args == ["--isolated-native"] || restart,
        "Unexpected native-ui arguments"
    );
    assert_eq!(restart, env::var_os("CK_TEST_BOARD_STAGE").is_some());
    let profile = std::path::PathBuf::from(env::var_os("LOCALAPPDATA").unwrap());
    assert!(profile.is_absolute());
    let root = env::temp_dir().canonicalize().unwrap();
    let isolated = profile.canonicalize().unwrap();
    assert!(isolated.starts_with(&root) && isolated != root);
    smoke::native_editor();
    if !restart {
        println!("CheKakObs native-ui passed on {}", env!("CK_BUILD_TARGET"));
    }
    ExitCode::SUCCESS
}
