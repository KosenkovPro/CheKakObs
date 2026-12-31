"""Identify a Windows working-tree package without claiming a release commit."""
import hashlib
import json
import shutil
from pathlib import Path
import stat
import subprocess

ROOT = Path(__file__).resolve().parents[1]
MARKER = "CheKakObs-local-v1 "


def fingerprint():
    resources = (ROOT / "scripts/package-resources.txt").read_text("utf-8").splitlines()
    scope = ["Cargo.toml", "Cargo.lock", ".cargo", "rust-toolchain*", "apps", "crates",
             "vendor", "prototypes", "scripts", "docs/upstream", "LICENSE", *resources]
    raw = subprocess.check_output(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", *scope],
        cwd=ROOT)
    names = set(raw.decode("utf-8").split("\0")) - {""}
    if not {"Cargo.toml", "Cargo.lock", "apps/desktop/Cargo.toml", "apps/mcp/Cargo.toml",
            "scripts/local_windows.py", *resources} <= names:
        raise ValueError("Incomplete local Windows source inventory")
    digest = hashlib.sha256(MARKER.encode())
    directories = {ROOT}
    for name in sorted(names):
        path = ROOT / name
        try:
            for parent in reversed(path.parents):
                if parent in directories or ROOT not in parent.parents:
                    continue
                info = parent.lstat()
                if not stat.S_ISDIR(info.st_mode) or info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                    raise ValueError(f"Unexpected source directory: {name}")
                directories.add(parent)
            info = path.lstat()
        except FileNotFoundError:
            # A tracked file deleted from the worktree is absent from the build.
            continue
        if not stat.S_ISREG(info.st_mode) or info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
            raise ValueError(f"Unexpected source entry: {name}")
        digest.update(name.encode("utf-8") + b"\0")
        with path.open("rb") as stream:
            digest.update(hashlib.file_digest(stream, "sha256").digest())
    return digest.hexdigest()


def unpack_candidate(work, archive, digest, source, prefix, verified):
    """Stage only the files inspected during this packaging invocation."""
    from release_set import entries

    stage = work / "staging"
    stage.mkdir()
    installed = stage / "app"
    installed.mkdir()
    pending = dict(verified)
    for name, stream, _ in entries(archive, True):
        key = name.removeprefix(prefix + "/")
        if key == name or key not in pending:
            raise ValueError(f"Unverified Windows ZIP entry: {name}")
        path = installed / key
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open("xb") as dest:
            shutil.copyfileobj(stream, dest)
        with path.open("rb") as extracted:
            if hashlib.file_digest(extracted, "sha256").hexdigest() != pending.pop(key):
                raise ValueError(f"Extracted file differs from inspected archive: {key}")
    if pending:
        raise ValueError("Incomplete Windows candidate")
    with archive.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != digest:
            raise ValueError("Windows ZIP changed during extraction")

    # Publish both paths together. Never reuse an earlier installation directory.
    result = archive.parent / f"win-{digest[:12]}-{work.name}"
    receipt = dict(archive=str(archive), candidate=str(result / "app"),
                   archiveSha256=digest, sourceSha256=source)
    with (stage / "package.json").open("x", encoding="utf-8") as out:
        json.dump(receipt, out, indent=2)
    stage.rename(result)
    return result / "package.json"


if __name__ == "__main__":
    print(fingerprint())
