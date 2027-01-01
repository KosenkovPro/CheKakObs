"""Register an unpacked CheKakObs Linux release for the current desktop user."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


ROOT = Path(__file__).resolve().parent
APP = "pro.kosenkov.chekakobs"
LAUNCHER = Path(f"applications/{APP}.desktop")
MIME = Path(f"mime/packages/{APP}.xml")
ICON = Path(f"icons/hicolor/scalable/apps/{APP}.svg")
COMPONENTS = {"gui": "CheKakObs", "cli": "ckobs", "mcp": "chekakobs-mcp"}


def diagnose(binary, record):
    path = ROOT / "bin" / binary
    if path.is_symlink() or not path.is_file() or not os.access(path, os.X_OK):
        raise ValueError(f"Missing file or execute permission: {path}")
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(block)
    if not isinstance(record, dict) or record.get("sha256") != digest.hexdigest():
        raise ValueError("File differs from linux-runtime.json. Extract the trusted archive again.")
    loader = Path(record.get("interpreter") or "")
    if not loader.is_absolute() or not loader.is_file() or not os.access(loader, os.X_OK):
        raise ValueError(f"Missing ELF interpreter: {loader}")
    print(f"{binary}: {loader}, GLIBC_{record.get('glibc') or 'unknown'}")
    tool = next((p for p in ("/usr/bin/ldd", "/bin/ldd") if os.access(p, os.X_OK)), None)
    if not tool:
        raise ValueError("ldd unavailable. See linux-runtime.json for direct dependencies.")
    result = subprocess.run([tool, str(path)], cwd=ROOT, timeout=30,
                            env={**os.environ, "LC_ALL": "C", "PATH": "/usr/bin:/bin"},
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            encoding="utf-8", errors="replace", check=False)
    missing = [line.strip() for line in result.stdout.splitlines() if "not found" in line]
    if result.returncode or missing:
        raise ValueError("\n".join(missing) or result.stdout.strip() or f"ldd exited {result.returncode}")
    print(f"{binary}: shared libraries resolved")


def doctor(component):
    records = json.loads((ROOT / "linux-runtime.json").read_text(encoding="utf-8"))
    if not isinstance(records, dict):
        raise ValueError("Invalid linux-runtime.json")
    failed = False
    for binary in ([COMPONENTS[component]] if component else COMPONENTS.values()):
        try:
            diagnose(binary, records.get(binary))
        except (OSError, ValueError, subprocess.TimeoutExpired) as error:
            print(f"{binary}: {error}", file=sys.stderr)
            failed = True
    return int(failed)


def desktop_entry(binary):
    # Desktop Entry Specification, Exec. String escapes are decoded before
    # argument quotes. Keep the URL field code outside the quoted program.
    path = str(binary)
    if "=" in path or any(not c.isprintable() for c in path):
        raise ValueError("Move the package to a printable path without '='")
    quoted = "".join("\\" + c if c in '"$\\\x60' else c for c in path)
    quoted = quoted.replace("\\", "\\\\").replace("%", "%%")
    template = (ROOT / "share" / LAUNCHER).read_text(encoding="utf-8")
    lines = template.splitlines()
    old = "Exec=CheKakObs --open-item %U"
    if lines.count(old) != 1 or lines.count("TryExec=CheKakObs") != 1:
        raise ValueError("Unexpected desktop entry template")
    lines[lines.index(old)] = f'Exec="{quoted}" --open-item %U'
    lines[lines.index("TryExec=CheKakObs")] = "TryExec=" + path.replace("\\", "\\\\")
    lines.append("X-CheKakObs-Managed=true")
    return ("\n".join(lines) + "\n").encode()


def state(target, expected):
    if target.is_symlink():
        return "registered" if isinstance(expected, Path) and target.readlink() == expected else "conflict"
    if not target.exists():
        return "absent"
    if isinstance(expected, bytes) and target.is_file() and target.stat().st_size == len(expected):
        if target.read_bytes() == expected:
            return "registered"
    return "conflict"


def create(target, expected):
    target.parent.mkdir(parents=True, exist_ok=True)
    if isinstance(expected, Path):
        target.symlink_to(expected)
        return
    # Publish a complete launcher without replacing any concurrent installation.
    with tempfile.NamedTemporaryFile(dir=target.parent) as temp:
        temp.write(expected)
        temp.flush()
        os.fchmod(temp.fileno(), 0o644)
        os.link(temp.name, target)


def refresh(data):
    for name, folder in (("update-mime-database", "mime"),
                         ("update-desktop-database", "applications")):
        if not (data / folder).is_dir():
            continue
        tool = shutil.which(name)
        if not tool or subprocess.run([tool, str(data / folder)], check=False).returncode:
            print(f"Could not refresh {folder}. Run {name} for {data / folder}.", file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("status", "install", "uninstall", "doctor"),
                        help="Use doctor only on a trusted package. It invokes ldd.")
    parser.add_argument("--component", choices=COMPONENTS, help="Limit doctor to one executable")
    args = parser.parse_args()
    if sys.platform != "linux" or os.geteuid() == 0:
        parser.error("Run as a regular Linux desktop user without sudo")
    if args.action == "doctor":
        return doctor(args.component)
    if args.component:
        parser.error("--component requires doctor")
    data = Path(os.environ.get("XDG_DATA_HOME", ""))
    if not data.is_absolute():
        data = Path.home() / ".local/share"
    binary = ROOT / "bin/CheKakObs"
    entries = [(data / ICON, ROOT / "share" / ICON),
               (data / MIME, ROOT / "share" / MIME),
               (data / LAUNCHER, desktop_entry(binary))]
    if args.action != "uninstall":
        if not binary.is_file() or not os.access(binary, os.X_OK):
            raise ValueError(f"Missing executable: {binary}")
        for _, source in entries[:2]:
            if not source.is_file():
                raise ValueError(f"Missing packaged file: {source}")
    states = [state(*entry) for entry in entries]
    for (target, _), status in zip(entries, states):
        print(f"{status:10} {target}")
    if args.action == "status":
        return 0 if all(s == "registered" for s in states) else 1
    if "conflict" in states:
        raise ValueError("Conflicting desktop files. No changes made. Check the previous installation.")
    if args.action == "install":
        created = []
        try:
            for entry, status in zip(entries, states):
                if status == "absent":
                    create(*entry)
                    created.append(entry)
        except OSError:
            for target, expected in reversed(created):
                if state(target, expected) == "registered":
                    target.unlink()
            raise
    else:
        for target, expected in reversed(entries):
            if state(target, expected) == "registered":
                target.unlink()
    refresh(data)
    print("Desktop registration complete." if args.action == "install" else "Desktop registration removed.")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError) as error:
        sys.exit(str(error))
