"""Check release notes against the native packages before linking an artifact set."""

from pathlib import Path
import re
import sys


def verify(version: str, folder: Path) -> None:
    notes = Path(__file__).resolve().parents[1] / "docs" / f"RELEASE-{version}.md"
    text = notes.read_text(encoding="utf-8")
    prefix = f"https://github.com/KosenkovPro/CheKakObs/releases/download/v{version}/"
    name = f"CheKakObs-v{version}"
    arch_version = version.replace("-rc.", "rc")
    platforms = {
        "Windows": f"{name}-windows-x64.zip",
        "Ubuntu": f"{name}-ubuntu-x64.deb",
        "Arch Linux": f"chekakobs-{arch_version}-1-x86_64.pkg.tar.zst",
        "macOS · Intel": f"{name}-macos-x64.tar.gz",
        "macOS · Apple Silicon": f"{name}-macos-arm64.tar.gz",
    }
    expected = {*platforms.values(), f"{name}-linux-x64.tar.gz", "SHA256SUMS.txt"}
    actual = set()
    for entry in folder.iterdir():
        if entry.is_symlink() or not entry.is_file() or entry.stat().st_size == 0:
            raise ValueError(f"Unexpected or empty release entry: {entry.name}")
        actual.add(entry.name)
    if expected != actual:
        raise ValueError(f"Unexpected release set difference: {sorted(expected ^ actual)}")
    sums = (folder / "SHA256SUMS.txt").read_text(encoding="ascii").splitlines()
    listed = set()
    for line in sums:
        match = re.fullmatch(r"[a-f0-9]{64}  ([A-Za-z0-9._+-]+)", line)
        if not match or match[1] in listed:
            raise ValueError("Malformed or duplicate package digest")
        listed.add(match[1])
    if listed != expected - {"SHA256SUMS.txt"}:
        raise ValueError("Package checksum inventory differs from the release table")
    links = re.findall(r"\[[^\]\n]+\]\(([^)\s]+)\)", text)
    for filename in expected:
        if links.count(prefix + filename) != 1:
            raise ValueError(f"Expected exactly one direct download for {filename}")
    for system, filename in platforms.items():
        rows = [line for line in text.splitlines() if line.startswith(f"| {system} ")]
        if len(rows) != 1 or not rows[0].endswith(f"]({prefix}{filename}) |"):
            raise ValueError(f"Wrong download in the {system} row")


if __name__ == "__main__":
    verify(sys.argv[1], Path(sys.argv[2]))
