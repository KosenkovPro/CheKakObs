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
    if args == ["--run-native"] || args == ["--p0-heading"] {
        let profile = tempfile::tempdir().expect("create isolated profile");
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .arg(if args == ["--p0-heading"] {
                "--isolated-p0-heading"
            } else {
                "--isolated-native"
            })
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
        let output = command
            .stderr(std::process::Stdio::inherit())
            .output()
            .expect("start isolated UI process");
        let heading = args == ["--p0-heading"];
        let marker = if heading {
            "heading verified at close"
        } else {
            "editor verified at close"
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        print!("{stdout}");
        if !output.status.success() || !stdout.lines().any(|line| line == marker) {
            eprintln!("UI child {} (expected {marker})", output.status);
            return ExitCode::FAILURE;
        }
        let scenario = if heading { "P0 S01" } else { "native-ui" };
        println!("CheKakObs {scenario} passed on {}", env!("CK_BUILD_TARGET"));
        return ExitCode::SUCCESS;
    }
    let restart = args
        == [
            "--ignored",
            "--exact",
            "smoke::native_editor",
            "--nocapture",
        ];
    assert!(
        args == ["--isolated-native"] || args == ["--isolated-p0-heading"] || restart,
        "Unexpected native-ui arguments"
    );
    assert_eq!(restart, env::var_os("CK_TEST_BOARD_STAGE").is_some());
    let profile = std::path::PathBuf::from(env::var_os("LOCALAPPDATA").unwrap());
    assert!(profile.is_absolute());
    let root = env::temp_dir().canonicalize().unwrap();
    let isolated = profile.canonicalize().unwrap();
    assert!(isolated.starts_with(&root) && isolated != root);
    if args == ["--isolated-p0-heading"] {
        smoke::p0_heading::shorten_heading();
        return ExitCode::SUCCESS;
    }
    // Bound a stalled display backend and report the child stage even if no frame arrives.
    let stage = env::var("CK_TEST_BOARD_STAGE").unwrap_or_else(|_| "editor".into());
    eprintln!("Starting native-ui {stage}");
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(if restart {
            180
        } else {
            3600
        }));
        eprintln!("Timed out waiting for native-ui {stage}");
        std::process::exit(1);
    });
    smoke::native_editor();
    ExitCode::SUCCESS
}
