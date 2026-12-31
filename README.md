# CheKakObs

Local Markdown desktop editor by Kosenkov Ivan · [Русский](README.ru.md) · [CheKakStore](https://chekak.store/) · [MIT](LICENSE)

## Windows x64 preview

[Download v0.1.0-alpha.8](https://github.com/KosenkovPro/CheKakObs/releases/tag/v0.1.0-alpha.8) · [Known limitations](docs/KNOWN-ISSUES.md) · [Local MCP server](docs/MCP.md)

Extract the Windows ZIP into a new folder and run **CheKakObs.exe**. Use **copies of test notes only**. Autosave is enabled. Keep the optional read-only MCP executable alongside the app. It starts only when configured in an MCP client.

[Web Clipper for Chromium](apps/clipper/README.md) is included in the ZIP alongside the ckobs command-line client.

[Native packaging and platform limitations](docs/DISTRIBUTION.md)

## Build from source

The development build includes [ckobs, a Markdown CLI](docs/AUTOMATION.md). Creating notes, inserting text and updating tasks require a preview token. Run `ckobs --help` for commands. This tool is not included in alpha.1.

The main Windows client uses Rust, GPUI and gpui-component. Build from the repository root with the MSVC Rust toolchain. The default build needs no Node.js. The optional web viewer requires Microsoft Edge WebView2 Runtime. Use disposable UTF-8 test folders only. Autosave is enabled.

```powershell
cargo build --locked --release
$env:CK_SECOND='1'
target/release/CheKakObs.exe
```

CK_SECOND selects a secondary monitor for testing. Omit it on single-monitor systems. An optional first argument specifies the test directory.

[Testing](docs/TESTING.md) · [Limitations](docs/KNOWN-ISSUES.md) · [Migration plan](docs/PARITY.md) · [Contributing](CONTRIBUTING.md)

The Tauri prototype is retained for comparison. [Historical measurements](docs/benchmarks/RESULTS.md) predate the main client. Third-party dependencies retain their own licenses.
