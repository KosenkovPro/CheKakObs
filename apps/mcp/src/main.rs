use std::path::Path;
use vault::VaultReader;
fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() == 1 && args[0] == "--version" {
        println!("chekakobs-mcp {}", env!("CARGO_PKG_VERSION"));
        return std::process::ExitCode::SUCCESS;
    }
    if args.len() == 1 && args[0] == "--help" {
        eprintln!(
            "chekakobs-mcp --vault <absolute directory> [--allow-body-edits]  ·  read-only by default"
        );
        return std::process::ExitCode::SUCCESS;
    }
    let write = args.len() == 3 && args[2] == "--allow-body-edits";
    let config = if write { &args[..2] } else { args.as_slice() };
    if let [option, path] = config
        && option == "--vault"
        && let Ok(v) = VaultReader::open(Path::new(path))
    {
        let editor = if write {
            let Ok(editor) = vault::BodyEditor::open(Path::new(path), &v) else {
                eprintln!("Cannot enable editing for this folder");
                return std::process::ExitCode::FAILURE;
            };
            Some(editor)
        } else {
            None
        };
        if chekakobs_mcp::run(v, editor, None).is_ok() {
            return std::process::ExitCode::SUCCESS;
        }
        eprintln!("MCP stream closed unexpectedly");
    } else {
        eprintln!(
            "Specify one accessible local folder: chekakobs-mcp --vault <absolute directory>"
        );
    }
    std::process::ExitCode::FAILURE
}
