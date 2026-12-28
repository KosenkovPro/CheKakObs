"""Stage four native CheKakObs archives locally without extracting or running them."""
import argparse
import configparser
import plistlib
import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile

TARGETS = {
    "windows-x64": "x86_64-pc-windows-msvc",
    "linux-x64": "x86_64-unknown-linux-gnu",
    "macos-x64": "x86_64-apple-darwin",
    "macos-arm64": "aarch64-apple-darwin",
}
BINS = ("CheKakObs", "ckobs", "chekakobs-mcp")

# Texts from the crates pinned in Cargo.lock. The binding and vendored C
# library have distinct notices, including a separate file for Fiat.
TLS_NOTICES = {
    "aws-lc-rs-1.19.0": {
        "LICENSE": "b50b376e7d24a0598488b730c3034ffcd0b58dd36c0913a24b9903a3cfd04bf7",
    },
    "aws-lc-sys-0.47.0": {
        "LICENSE": "728536b4160e051f86d7c9c388f704866b3d512cd7df97ac3516c65279523c4e",
        "aws-lc/LICENSE": "977c541bd25ffe36975dde25c028c0cd15ddf3d08243983b58e8a6a3d9447523",
        "aws-lc/third_party/fiat/LICENSE": "43e358d7b6eb109d0f51f7b3a090fd82607965767c25fadee39e922475de2061",
    },
}


def check_notices(records, hashes):
    seen = set()
    for record in records:
        folder = f"{record['name']}-{record['version']}"
        if folder in seen:
            raise ValueError(f"Duplicate notice record for {folder}")
        seen.add(folder)
        files = record["files"]
        if len(set(files)) != len(files):
            raise ValueError(f"Duplicate notice file for {folder}")
        for relative in files:
            if f"licenses/{folder}/{relative}" not in hashes:
                raise ValueError(f"Missing packaged notice: {folder}/{relative}")
        for relative, digest in TLS_NOTICES.get(folder, {}).items():
            if relative not in files or hashes.get(f"licenses/{folder}/{relative}") != digest:
                raise ValueError(f"Missing or changed TLS notice: {folder}/{relative}")
    if missing := TLS_NOTICES.keys() - seen:
        raise ValueError(f"Review TLS license inventory: {sorted(missing)}")


def filename(version, platform):
    suffix = ".zip" if platform == "windows-x64" else ".tar.gz"
    return f"CheKakObs-v{version}-{platform}{suffix}"


def binaries(platform):
    if platform == "windows-x64":
        return {name + ".exe" for name in BINS}
    prefix = "bin/" if platform == "linux-x64" else "CheKakObs.app/Contents/MacOS/"
    return {prefix + name for name in BINS}


def check_image(stream, platform, path):
    """Check native, single-architecture executables without invoking a loader."""
    header = stream.read(64)
    valid = False
    if len(header) == 64:
        if platform == "windows-x64" and header[:2] == b"MZ":
            offset = int.from_bytes(header[60:64], "little")
            if 64 <= offset <= 65536:
                stream.read(offset - 64)
                pe = stream.read(26)
                valid = (pe[:6] == b"PE\0\0\x64\x86" and pe[24:] == b"\x0b\x02"
                         and int.from_bytes(pe[22:24], "little") & 0x2002 == 2)
        elif platform == "linux-x64":
            valid = (header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\x3e\0"
                     and int.from_bytes(header[16:18], "little") in (2, 3))
        elif platform in ("macos-x64", "macos-arm64"):
            cpu = 0x01000007 if platform == "macos-x64" else 0x0100000C
            valid = (header[:4] == b"\xcf\xfa\xed\xfe"
                     and int.from_bytes(header[4:8], "little") == cpu
                     and int.from_bytes(header[12:16], "little") == 2)
    if not valid:
        raise ValueError(f"{path}: expected a native {platform} executable")


def entries(path, windows):
    if windows:
        with zipfile.ZipFile(path) as archive:
            for info in archive.infolist():
                if info.is_dir() or stat.S_ISLNK(info.external_attr >> 16):
                    raise ValueError(f"Unexpected ZIP entry: {info.filename}")
                with archive.open(info) as stream:
                    yield info.filename, stream, True
    else:
        with tarfile.open(path, "r|gz") as archive:
            for info in archive:
                if not info.isfile():
                    raise ValueError(f"Unexpected tar entry: {info.name}")
                with archive.extractfile(info) as stream:
                    yield info.name, stream, bool(info.mode & 0o111)


def uri_entry(platform):
    if platform.startswith("macos-"):
        return "CheKakObs.app/Contents/Info.plist"
    if platform == "linux-x64":
        return "share/applications/pro.kosenkov.chekakobs.desktop"
    return "chekakobs-uri.ps1"


def check_uri_entry(platform, data):
    """Check packaged handler declarations without installing or running them."""
    if platform.startswith("macos-"):
        info = plistlib.loads(data)
        expected = [{"CFBundleURLName": "pro.kosenkov.chekakobs",
                     "CFBundleURLSchemes": ["chekakobs"], "CFBundleTypeRole": "Viewer"}]
        if (info.get("CFBundleURLTypes") != expected
                or info.get("CFBundleExecutable") != "CheKakObs"
                or info.get("CFBundleIdentifier") != "pro.kosenkov.chekakobs"):
            raise ValueError(f"{platform}: unexpected bundle URL handler")
    elif platform == "linux-x64":
        ini = configparser.ConfigParser(interpolation=None)
        ini.optionxform = str
        ini.read_string(data.decode("utf-8"))
        entry = ini["Desktop Entry"]
        if (entry.get("Exec") != "CheKakObs --open-uri %u"
                or entry.get("MimeType") != "x-scheme-handler/chekakobs;"
                or entry.get("TryExec") != "CheKakObs"
                or entry.get("StartupWMClass") != "pro.kosenkov.chekakobs"
                or entry.get("Type") != "Application"):
            raise ValueError("Invalid Linux scheme handler")
    else:
        source = Path(__file__).with_name("chekakobs-uri.ps1").read_text("utf-8")
        if data.decode("utf-8").replace("\r\n", "\n") != source:
            raise ValueError("Packaged Windows registration script differs from release source")


def inspect(path, platform, version):
    prefix = f"CheKakObs-v{version}-{platform}/"
    programs = binaries(platform)
    hashes, docs = {}, {}
    limits = {"CANDIDATE.json": 16384, "SHA256SUMS": 8 << 20, "licenses/dependencies.json": 16 << 20}
    limits[uri_entry(platform)] = 64 << 10
    for name, stream, executable in entries(path, platform == "windows-x64"):
        key = name.removeprefix(prefix)
        if (key == name or not key or "\\" in key or ".." in PurePosixPath(key).parts
                or PurePosixPath(key).as_posix() != key or key.startswith("/") or key in hashes):
            raise ValueError(f"Unexpected archive path: {name}")
        if key in limits:
            data = stream.read(limits[key] + 1)
            if len(data) > limits[key]:
                raise ValueError(f"Oversized {key}")
            docs[key] = data
            hashes[key] = hashlib.sha256(data).hexdigest()
        else:
            digest = hashlib.sha256()
            if key in programs:
                if not executable:
                    raise ValueError(f"Missing execute permission: {name}")
                # Both the architecture check and hash refer to the same entry.
                head = stream.read(65536 + 26)
                check_image(io.BytesIO(head), platform, key)
                digest.update(head)
            while chunk := stream.read(1 << 20):
                digest.update(chunk)
            hashes[key] = digest.hexdigest()
    required = programs | limits.keys() | {"Cargo.lock", "LICENSE", "BUILD.txt", "START.md"}
    if missing := required - hashes.keys():
        raise ValueError(f"Missing {platform} files: {sorted(missing)}")
    check_uri_entry(platform, docs[uri_entry(platform)])
    hashes.pop("SHA256SUMS")
    expected = sorted(f"{digest}  {key}" for key, digest in hashes.items())
    if sorted(docs["SHA256SUMS"].decode().splitlines()) != expected:
        raise ValueError(f"{path}: internal checksums do not match")
    manifest = json.loads(docs["CANDIDATE.json"])
    notices = json.loads(docs["licenses/dependencies.json"])
    if (manifest["version"] != version or manifest["target"] != TARGETS[platform]
            or notices["target"] != TARGETS[platform] or not notices["packages"]
            or not re.fullmatch(r"(?:[a-f0-9]{40}|[a-f0-9]{64})", manifest["commit"])):
        raise ValueError(f"{path}: inconsistent candidate metadata")
    check_notices(notices["packages"], hashes)
    if notices["manual_review"]:
        print(f"{platform}: review license texts for {', '.join(notices['manual_review'])}")
    return manifest["commit"], hashes["Cargo.lock"], manifest["mcp_version"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="Desktop version without v")
    parser.add_argument("folder", type=Path, help="Directory containing all four native archives")
    parser.add_argument("--expected-commit", help="Require this full commit ID and match the local lockfile and package versions")
    options = parser.parse_args()
    version = options.version
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[a-zA-Z0-9.-]+)?", version):
        parser.error("Expected a version such as 1.0.0")
    root = Path(__file__).resolve().parents[1]
    if options.expected_commit is not None:
        if not re.fullmatch(r"(?:[a-f0-9]{40}|[a-f0-9]{64})", options.expected_commit):
            parser.error("Expected a full commit ID")
        head = subprocess.check_output(["git", "rev-parse", "--verify", "HEAD"], cwd=root, text=True).strip()
        if head != options.expected_commit:
            parser.error("Release checkout does not match the requested commit")
        desktop = tomllib.loads((root / "apps/desktop/Cargo.toml").read_text("utf-8"))
        if desktop["package"]["version"] != version:
            parser.error("Desktop version differs from the release checkout")
        mcp = tomllib.loads((root / "apps/mcp/Cargo.toml").read_text("utf-8"))
        lock = hashlib.sha256((root / "Cargo.lock").read_bytes()).hexdigest()
        expected = options.expected_commit, lock, mcp["package"]["version"]
    dest = root / "target" / "release-sets" / version
    if dest.exists():
        parser.error(f"Existing set will not be overwritten: {dest}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as work:
        stage = Path(work) / version
        stage.mkdir()
        common = set()
        sums = []
        for platform in TARGETS:
            path = stage / filename(version, platform)
            shutil.copyfile(options.folder / path.name, path)
            identity = inspect(path, platform, version)
            if options.expected_commit is not None and identity != expected:
                raise ValueError(f"{platform}: unexpected source revision, Cargo.lock or MCP version")
            common.add(identity)
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            sums.append(f"{digest}  {path.name}\n")
        if len(common) != 1:
            raise ValueError("Different source revisions, Cargo.lock or MCP versions")
        (stage / "SHA256SUMS.txt").write_text("".join(sorted(sums)), "utf-8", newline="\n")
        stage.rename(dest)
        print(f"Staged {dest} from {common.pop()[0]}. No tests or publication performed.")


if __name__ == "__main__":
    main()
