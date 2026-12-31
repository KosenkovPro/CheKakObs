"""Probe a trusted, unpacked native release in a throwaway profile."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import stat
import struct
import subprocess
import sys
import tempfile
import tomllib

import release_set


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_tree(root, expected):
    actual = {}
    folders = {parent for name in expected for parent in Path(name).parents}

    def visit(folder):
        for path in folder.iterdir():
            info = path.lstat()
            if getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                raise ValueError(f"Unexpected reparse point: {path}")
            if stat.S_ISDIR(info.st_mode):
                if sys.platform == "win32" and path.relative_to(root) not in folders:
                    raise ValueError(f"Unexpected installation directory: {path}")
                visit(path)
            elif stat.S_ISREG(info.st_mode):
                key = path.relative_to(root).as_posix()
                if key not in expected:
                    raise ValueError(f"Unexpected file: {key}")
                actual[key] = digest(path)
            else:
                raise ValueError(f"Unexpected link or special file: {path}")

    visit(root)
    for key, value in expected.items():
        if actual.get(key) != value:
            raise ValueError(f"Missing or changed file: {key}")


def probe(programs, version, mcp_version, temp, windows):
    home = temp / "profile"
    home.mkdir()
    env = os.environ.copy()
    for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "XDG_DATA_HOME",
                "XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"):
        env[key] = str(home)
    env["CK_SECOND"] = "1"

    def run(name, *args, data=b""):
        return subprocess.run([programs[name], *args], cwd=temp, env=env, input=data,
                              stdout=subprocess.PIPE, timeout=30, check=True).stdout

    for name, value in (("ckobs", version), ("chekakobs-mcp", mcp_version)):
        if run(name, "--version").decode().strip() != f"{name} {value}":
            raise ValueError(f"Wrong version: {name}")

    # Invoke the actual desktop binary without opening a window.
    frame = run("CheKakObs", "--figure-stdio", data=b"\x00\x01x^2")
    width, height = struct.unpack_from("<II", frame)
    if len(frame) != 8 + 4 * width * height or not any(frame[11::4]):
        raise ValueError("Invalid formula image")

    vault = temp / "Вторая папка"
    vault.mkdir()
    note = vault / "День.md"
    source = "---\nid: 007\n---\n# План\n- [ ] Проверить #работа/тест"
    raw = source.replace("\n", "\r\n").encode("utf-8-sig")
    note.write_bytes(raw)
    for desktop in (False, True):
        extra = ["--desktop"] if desktop else []
        config = json.loads(run("ckobs", "--vault", vault, "mcp:config", *extra))
        server = config["mcpServers"]["chekakobs-window" if desktop else "chekakobs"]
        program = programs["CheKakObs" if desktop else "chekakobs-mcp"]
        args = ["--mcp-stdio", "--vault"] if desktop else ["--vault"]
        if (not Path(server["command"]).is_absolute() or not program.samefile(server["command"])
                or server["args"][:-1] != args or not vault.samefile(server["args"][-1])):
            raise ValueError("Incorrect MCP launch configuration")

    protocol = "2025-11-25"
    messages = [
        {"id": 1, "method": "initialize", "params": {"protocolVersion": protocol,
         "capabilities": {}, "clientInfo": {"name": "candidate", "version": version}}},
        {"method": "notifications/initialized", "params": {}},
        {"id": 2, "method": "tools/call", "params": {"name": "list_notes", "arguments": {}}},
        {"id": 3, "method": "tools/call", "params": {"name": "read_note",
         "arguments": {"path": note.name}}},
    ]
    data = "".join(json.dumps(dict(msg, jsonrpc="2.0")) + "\n" for msg in messages)
    output = run("chekakobs-mcp", "--vault", vault, data=data.encode())
    replies = [json.loads(line) for line in output.splitlines()]
    results = {reply["id"]: reply["result"] for reply in replies}
    if (len(replies) != 3 or results[1]["protocolVersion"] != protocol
            or results[2]["structuredContent"]["paths"] != [note.name]
            or results[3]["structuredContent"]["text"] != source
            or list(vault.iterdir()) != [note] or note.read_bytes() != raw):
        raise ValueError("MCP read-only round trip failed")

    if windows:
        check = subprocess.run([programs["ckobs"], "install:check", "format=json"], cwd=temp, env=env,
                               stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, timeout=180)
        if check.returncode:
            print(check.stdout.decode("utf-8", errors="replace"), file=sys.stderr)
            check.check_returncode()
        return json.loads(check.stdout)
    return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--local-windows", metavar="SHA256", help="Full ZIP digest from local Windows packaging")
    parser.add_argument("--target", required=True, choices=release_set.TARGETS.values())
    parser.add_argument("--windows-signer", help="Require this exact Authenticode certificate thumbprint")
    parser.add_argument("--notarized-team", help="Require notarization and this Developer ID team")
    for option in ("archive", "installed", "report"):
        parser.add_argument("--" + option, type=Path, required=True)
    args = parser.parse_args()
    host = release_set.require_native(args.target)
    system = host.split("-")[0]
    if ((args.windows_signer is not None and system != "windows")
            or (args.notarized_team is not None and system != "macos")):
        parser.error("Publisher requirement does not match the native platform")
    root = Path(__file__).resolve().parents[1]
    version = tomllib.loads((root / "apps/desktop/Cargo.toml").read_text("utf8"))["package"]["version"]
    mcp = tomllib.loads((root / "apps/mcp/Cargo.toml").read_text("utf8"))["package"]["version"]
    source = None
    if args.local_windows is not None and not args.local_windows:
        parser.error("Missing local ZIP digest")
    if args.local_windows:
        if host != "windows-x64":
            parser.error("--local-windows requires native Windows x64")
        import local_windows
        source = local_windows.fingerprint()
        head = None
    else:
        head = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
    archive = args.archive.resolve(strict=True)
    installed = args.installed.resolve(strict=True)
    checksum = digest(archive)
    if args.local_windows and checksum != args.local_windows.lower():
        parser.error("Local Windows ZIP differs from the original packaging digest")
    expected_name = (f"CheKakObs-{version}-local-{args.target}-{checksum[:16]}.zip"
                     if args.local_windows else release_set.filename(version, host))
    if archive.name != expected_name:
        parser.error("Wrong candidate archive name")
    manifest = {}
    files = {}
    identity = release_set.inspect(archive, host, version, verified_files=files,
                                   windows_signer=args.windows_signer, metadata=manifest, local_source=source)
    if identity != (source or head, digest(root / "Cargo.lock"), mcp):
        parser.error("Archive does not match release checkout")
    verify_tree(installed, files)
    programs = {Path(key).stem: installed / key for key in release_set.binaries(host)}
    probes = []
    publisher = None
    if system == "windows":
        import windows_signing
        from windows_runtime import inventory
        if inventory(installed, version, mcp) != json.loads((installed / "windows-runtime.json").read_bytes()):
            raise ValueError("Installed Windows imports differ from the packaged DLL inventory")
        publisher = manifest.get("windows_signer")
        windows_signing.verify(installed, publisher)
        probes.append("authenticode-timestamp" if publisher else "windows-unsigned")
    elif system == "macos":
        import mac_signing
        signature = manifest["macos_signature"]
        publisher = signature["team"]
        if args.notarized_team is not None and (signature["mode"] != "notarized"
                                                or publisher != args.notarized_team):
            parser.error("The Mac candidate does not declare notarization by the required team")
        mac_signing.verify(installed / "CheKakObs.app", signature["mode"], signature["team"])
        probes.append("codesign-" + signature["mode"])
        if signature["mode"] == "notarized":
            probes.extend(["stapler", "gatekeeper"])
    elif system == "linux":
        subprocess.run([sys.executable, "-I", "-B", installed / "linux-desktop.py", "doctor"],
                       check=True, timeout=110)
        probes.append("linux-runtime")
    with tempfile.TemporaryDirectory(prefix="CheKakObs candidate ") as temp:
        installation = probe(programs, version, mcp, Path(temp).resolve(), system == "windows")
    if system == "windows":
        release_set.check_windows_report(installation, files, manifest)
        probes.append("windows-install-check")
    verify_tree(installed, files)
    if digest(archive) != checksum:
        raise ValueError("Archive changed during probe")
    report = dict(platform=host, target=args.target, version=version, commit=head, publisher=publisher,
                  publisherPinned=args.windows_signer is not None or args.notarized_team is not None,
                  archive=archive.name, archiveSha256=checksum, mcpVersion=mcp,
                  binaries={key: files[key] for key in sorted(release_set.binaries(host))},
                  probes=probes + ["versions", "desktop-formula", "cli-config", "mcp-read-only"])
    if args.local_windows:
        report["localSourceSha256"] = source
    if installation is not None:
        report["installation"] = installation
    with args.report.open("x", encoding="utf8") as stream:
        json.dump(report, stream, indent=2)


if __name__ == "__main__":
    main()
