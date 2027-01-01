"""Stage the four native CheKakObs archives or Windows alone locally without extracting or running them."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import configparser
import plistlib
import platform as native_platform
import sys
import hashlib
import io
import json
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import struct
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
TLS_NOTICES = json.loads(Path(__file__).with_name("tls-notices.json").read_text("utf-8"))


# opusic-sys statically builds the vendored Opus library for every target.
BUNDLED_NOTICES = {
    **TLS_NOTICES,
    "opusic-sys-0.7.9": {
        "opus/COPYING": "01e1167d54a096d123cf6dfbbeb19587278845c6481d2d66d545669846079551",
        "opus/AUTHORS": "f9fd849e652219ce98e008303370b352d37663d0ffb27b8dc514ad93c9c7438b",
    },
}


def require_native(target):
    """Check the Python process as well as the requested compiler target."""
    key = next((k for k, triple in TARGETS.items() if triple == target), None)
    if key is None:
        raise ValueError(f"Unsupported native desktop target {target}")
    system = {"win32": "windows", "linux": "linux", "darwin": "macos"}.get(sys.platform)
    machine = native_platform.machine().lower()
    cpu = {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine)
    if (system != key.split("-")[0] or cpu != target.split("-")[0]
            or struct.calcsize("P") != 8):
        raise ValueError(f"Expected native {target}, found {sys.platform}/{machine}")
    if system == "macos":
        # On Intel the optional key may be absent. Apple Silicon exposes 0 or 1.
        translated = subprocess.check_output(
            ["/usr/sbin/sysctl", "-in", "sysctl.proc_translated"], text=True
        ).strip()
        if translated not in ("", "0"):
            raise ValueError("Use native macOS hardware without Rosetta")
    elif system == "windows":
        import ctypes
        process, native = ctypes.c_ushort(), ctypes.c_ushort()
        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.GetCurrentProcess.restype = ctypes.c_void_p
        if not kernel.IsWow64Process2(ctypes.c_void_p(kernel.GetCurrentProcess()),
                                     ctypes.byref(process), ctypes.byref(native)):
            raise ctypes.WinError(ctypes.get_last_error())
        if process.value != 0 or native.value != 0x8664:
            raise ValueError("Windows x64 requires a native AMD64 host")
    return key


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
        for relative, digest in BUNDLED_NOTICES.get(folder, {}).items():
            if relative not in files or hashes.get(f"licenses/{folder}/{relative}") != digest:
                raise ValueError(f"Missing or changed bundled notice: {folder}/{relative}")
    if missing := BUNDLED_NOTICES.keys() - seen:
        raise ValueError(f"Review bundled license inventory: {sorted(missing)}")


def check_inventory(notices, hashes, required, platform):
    """Match the installed license inventory on every native target."""
    expected = {"licenses/dependencies.json"}
    if platform == "windows-x64":
        resources = Path(__file__).with_name("package-resources.txt").read_text("utf-8").splitlines()
        if not resources or len(set(resources)) != len(resources):
            raise ValueError("Invalid Windows resource inventory")
        expected.update((required - {"SHA256SUMS"}) | set(resources))
    else:
        hashes = {name: digest for name, digest in hashes.items() if name.startswith("licenses/")}
    packages = notices["packages"]
    if not 1 <= len(packages) <= 8192:
        raise ValueError("Invalid number of notice records")
    folders, manual = set(), set()
    upstream_index = Path(__file__).resolve().parents[1] / "docs/upstream/index.json"
    pins = {folder: entry for entry in json.loads(upstream_index.read_text("utf-8"))
            for folder in entry["packages"]}
    count = 0
    for package in packages:
        folder = f"{package['name']}-{package['version']}"
        folders.add(folder)
        files = package["files"]
        upstream = package.get("upstream")
        sources = [name for name in files if name.startswith("upstream/")]
        if upstream is not None or sources:
            pin = pins.get(folder)
            if (not pin or sources != ["upstream/" + pin["file"]]
                    or upstream != {k: pin[k] for k in ("source", "revision", "license", "sha256")}
                    or hashes[f"licenses/{folder}/{sources[0]}"] != pin["sha256"]):
                raise ValueError(f"{folder}: upstream notice differs from the reviewed source")
        has_text = any(re.search("licen[cs]e|copying", f, re.I) for f in files)
        if not (package.get("license") or "").strip() or not files or not (
                has_text or ((upstream or {}).get("license") or "").strip()):
            manual.add(folder)
        for relative in files:
            parts = relative.split("/")
            if len(relative) > 1024 or len(parts) > 12 or any(
                    not re.fullmatch(r"[a-zA-Z0-9._+ ()@-]{1,255}", part) for part in [folder, *parts]):
                raise ValueError(f"{folder}: unsupported notice path {relative!r}")
            expected.add(f"licenses/{folder}/{relative}")
            count += 1
    if count > 32768:
        raise ValueError("Too many notice files")
    declared = notices["manual_review"]
    if (not isinstance(declared, list) or len(declared) != len(set(declared))
            or not manual <= set(declared) <= folders):
        raise ValueError("Inconsistent license review list")
    if missing := expected - hashes.keys():
        raise ValueError(f"Missing package files: {sorted(missing)}")
    if extra := hashes.keys() - expected:
        raise ValueError(f"Unexpected package files: {sorted(extra)}")


def check_windows_report(report, files, manifest):
    """Match the installed CLI's inventory against the independently inspected ZIP."""
    directories = {parent for name in files for parent in PurePosixPath(name).parents}
    resources = Path(__file__).with_name("package-resources.txt").read_text("utf-8").splitlines()
    notices = [name for name in files if name.startswith("licenses/") and name != "licenses/dependencies.json"]
    candidate = None
    local_build = None
    if "source_sha256" in manifest:
        if "commit" in manifest:
            raise ValueError("Mixed local and release metadata")
        local_build = dict(version=manifest["version"], sourceSha256=manifest["source_sha256"],
                           target=manifest["target"], mcpVersion=manifest["mcp_version"],
                           declaredSigner=manifest.get("windows_signer"))
    if "commit" in manifest:
        candidate = dict(version=manifest["version"], commit=manifest["commit"], target=manifest["target"],
                         mcpVersion=manifest["mcp_version"], declaredSigner=manifest.get("windows_signer"))
    # Registration is optional. Only accept the redacted summary in evidence,
    # regardless of the account's choice of handler or access to the registry.
    associations = report.get("associations")
    states = ("absent", "current", "otherPath", "different", "unavailable")
    if (not isinstance(associations, dict) or set(associations) != {"uri", "openWith", "startMenu", "scope"}
            or any(associations[key] not in states for key in ("uri", "openWith", "startMenu"))
            or associations["scope"] not in (None, "markdown", "documents")
            or (associations["scope"] is not None) != (associations["openWith"] in ("current", "otherPath"))):
        raise ValueError("Invalid or unredacted Windows registration summary")
    if (report.get("consistent") is not True or report.get("issues") != []
            or report.get("windowsX64Images") != 3 or report.get("candidate") != candidate
            or report.get("localBuild") != local_build
            or report.get("notFoundInSystem32") != [] or report.get("systemDllCount") is None
            or report.get("resources") != dict(files=len(resources), matched=len(resources))
            or report.get("contents") != dict(complete=True, directories=len(directories), files=len(files),
                                               extraFiles=0, extraDirectories=0, extraBinaries=0)
            or report["licenses"]["complete"] is not True
            or report["licenses"]["matched"] != len(notices) or report["licenses"]["files"] != len(notices)):
        raise ValueError("Installed Windows inventory differs from the verified ZIP")


def check_installation(report, platform, version, files=None):
    """Common contract for the installed CLI, independent of the host running the audit."""
    scope = {"windows-x64": "windowsCoreNoticesAndResources",
             "linux-x64": "linuxPackage"}.get(platform, "macOSBundle")
    licenses = report.get("licenses") if isinstance(report, dict) else None
    if (not isinstance(licenses, dict) or licenses.get("complete") is not True
            or type(licenses.get("packages")) is not int or licenses["packages"] <= 0
            or type(licenses.get("files")) is not int or licenses["files"] <= 0
            or licenses.get("matched") != licenses["files"] or licenses.get("firstIssue") is not None
            or report.get("checkedScope") != scope
            or report.get("consistent") is not True or report.get("publisherVerified") is not False
            or report.get("target") != TARGETS[platform] or report.get("version") != version
            or report.get("nativeImages") != len(BINS) or report.get("missing") != []
            or report.get("problems") != [] or type(report.get("checkedFiles")) is not int
            or report["checkedFiles"] < len(BINS)):
        raise ValueError(f"{platform}: installed CLI did not confirm the expected native distribution")
    contents = report.get("contents")
    if (not isinstance(contents, dict) or contents.get("complete") is not True
            or any(type(contents.get(field)) is not int or contents[field] != 0
                   for field in ("extraFiles", "extraDirectories", "extraBinaries"))
            or type(contents.get("directories")) is not int or contents["directories"] <= 0
            or type(contents.get("files")) is not int or contents["files"] != report["checkedFiles"]):
        raise ValueError(f"{platform}: incomplete or unexpected installation contents")
    if files is not None:
        # The installed macOS product is the bundle. The archive also includes
        # documentation alongside it that does not move into Applications.
        prefix = "CheKakObs.app/Contents/" if platform.startswith("macos-") else ""
        members = {name[len(prefix):] for name in files if name.startswith(prefix)}
        folders = {parent for name in members for parent in PurePosixPath(name).parents}
        if contents["files"] != len(members) or contents["directories"] != len(folders):
            raise ValueError(f"{platform}: installed tree differs from the native archive")
        count = sum(name.startswith("licenses/") and name != "licenses/dependencies.json" for name in files)
        if licenses["matched"] != count:
            raise ValueError(f"{platform}: installed license count differs from the native archive")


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
                pe = stream.read(94)
                valid = (len(pe) == 94 and pe[:6] == b"PE\0\0\x64\x86" and pe[24:26] == b"\x0b\x02"
                         and int.from_bytes(pe[20:22], "little") >= 70
                         and int.from_bytes(pe[22:24], "little") & 0x2002 == 2)
                if valid:
                    gui = path == BINS[0] + ".exe"
                    # PE32+ Subsystem is at byte 68 of the optional header.
                    if int.from_bytes(pe[92:94], "little") != (2 if gui else 3):
                        raise ValueError(f"{path}: expected {'GUI' if gui else 'console'} subsystem")
                    return "gui" if gui else "console"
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


def mac_requirements(stream, platform, path, digest=None):
    """Read the deployment target and direct library paths from a thin Mach-O."""
    header = stream.read(32)
    if len(header) != 32:
        raise ValueError(f"{path}: truncated Mach-O header")
    count, size = struct.unpack_from("<II", header, 16)
    if size > 8 << 20 or count > size // 8:
        raise ValueError(f"{path}: invalid load command table")
    commands = stream.read(size)
    check_image(io.BytesIO(header + commands[:32]), platform, path)
    if len(commands) != size:
        raise ValueError(f"{path}: truncated load commands")
    if digest is not None:
        digest.update(header)
        digest.update(commands)
    offset = 0
    minimum = None
    runpaths, libraries = [], []
    for _ in range(count):
        if offset + 8 > size:
            raise ValueError(f"{path}: missing load command")
        kind, length = struct.unpack_from("<II", commands, offset)
        end = offset + length
        if length < 8 or length % 8 or end > size:
            raise ValueError(f"{path}: invalid load command length")
        if kind in (0x24, 0x32):  # LC_VERSION_MIN_MACOSX, LC_BUILD_VERSION
            if minimum is not None or length < (16 if kind == 0x24 else 24):
                raise ValueError(f"{path}: ambiguous or truncated deployment target")
            value = offset + 8
            if kind == 0x32:
                if struct.unpack_from("<I", commands, value)[0] != 1:
                    raise ValueError(f"{path}: expected macOS platform")
                value += 4
            packed = struct.unpack_from("<I", commands, value)[0]
            if not packed >> 16:
                raise ValueError(f"{path}: invalid macOS version")
            minimum = f"{packed >> 16}.{packed >> 8 & 255}.{packed & 255}"
        # The bundle ships no private dylibs. Optional weak imports may be absent.
        elif kind in (0xC, 0x8000001F, 0x80000023, 0x20, 0x8000001C):
            runpath = kind == 0x8000001C  # LC_RPATH
            fixed = 12 if runpath else 24
            if length < fixed:
                raise ValueError(f"{path}: truncated library command")
            start = struct.unpack_from("<I", commands, offset + 8)[0]
            library, terminator, _ = commands[offset + start:end].partition(b"\0")
            if start < fixed or not terminator or not library:
                raise ValueError(f"{path}: invalid library path")
            (runpaths if runpath else libraries).append(library)
        offset = end
    if offset != size or minimum is None:
        raise ValueError(f"{path}: inconsistent load commands or missing deployment target")
    system = (b"/usr/lib/", b"/System/Library/")
    system_search = any((directory.rstrip(b"/") + b"/").startswith(system)
                        and b".." not in directory.split(b"/") for directory in runpaths)
    for library in libraries:
        if (b".." in library.split(b"/") or not (library.startswith(system)
                or (library.startswith(b"@rpath/") and system_search))):
            raise ValueError(f"{path}: no system library path for {library!r}")
    return minimum


def check_windows_paths(names):
    """Reject ambiguous extraction targets before creating or reading the payload."""
    seen = {}
    programs = binaries("windows-x64")
    for name in names:
        parts = name.split("/")
        if len(parts) < 2:
            raise ValueError(f"Missing package directory: {name!r}")
        for index, part in enumerate(parts):
            stem = part.partition(".")[0].rstrip(" ").upper()
            if (not part or part.endswith((" ", "."))
                    or re.search(r'[<>:"\\|?*\x00-\x1f]', part)
                    or len(part.encode("utf-16-le")) > 510
                    or re.fullmatch(r"CON|PRN|AUX|NUL|CONIN\$|CONOUT\$|(?:COM|LPT)[1-9¹²³]", stem)):
                raise ValueError(f"Unsupported Windows component {part!r} in {name!r}")
            prefix = "/".join(parts[:index + 1])
            key = prefix.upper()
            directory = index < len(parts) - 1
            if key in seen and (not directory or seen[key] != (prefix, True)):
                raise ValueError(f"Windows path collision: {seen[key][0]!r}, {prefix!r}")
            seen[key] = (prefix, directory)
        relative = "/".join(parts[1:])
        if parts[-1].lower().endswith((".exe", ".dll", ".sys", ".com", ".scr", ".cpl", ".ocx")) and relative not in programs:
            raise ValueError(f"Unexpected Windows binary: {name!r}")


def check_windows_sizes(entries):
    """Reject payloads outside the local checker's read budgets before streaming."""
    limits = {"SHA256SUMS": 8 << 20, "CANDIDATE.json": 16384, "windows-runtime.json": 256 << 10}
    programs = binaries("windows-x64")
    resources = set(Path(__file__).with_name("package-resources.txt").read_text("utf-8").splitlines())
    license_bytes = resource_bytes = 0
    for i, (name, size) in enumerate(entries):
        if i > 65536 or size > limits.get(name, 2 << 30 if name in programs else 16 << 20):
            raise ValueError(f"Windows package limit exceeded at {name}")
        if name.startswith("licenses/") and name != "licenses/dependencies.json":
            license_bytes += size
        elif name in resources:
            resource_bytes += size
        if license_bytes > 256 << 20 or resource_bytes > 128 << 20:
            raise ValueError("Windows package exceeds the notice or resource size limit")


def entries(path, windows):
    if windows:
        with zipfile.ZipFile(path) as archive:
            check_windows_paths(info.orig_filename for info in archive.infolist())
            check_windows_sizes((info.orig_filename.partition("/")[2], info.file_size)
                                for info in archive.infolist())
            for info in archive.infolist():
                kind = stat.S_IFMT(info.external_attr >> 16)
                if (info.filename != info.orig_filename or info.is_dir()
                        or kind not in (0, stat.S_IFREG)
                        or info.external_attr & 0x410 or info.flag_bits & 1):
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


def check_uri_entry(platform, data, version):
    """Check packaged handler declarations without installing or running them."""
    if platform.startswith("macos-"):
        info = plistlib.loads(data)
        expected = [{"CFBundleURLName": "pro.kosenkov.chekakobs",
                     "CFBundleURLSchemes": ["chekakobs"], "CFBundleTypeRole": "Viewer"}]
        document = [{"CFBundleTypeName": "Markdown", "CFBundleTypeRole": "Editor",
                     "LSHandlerRank": "Alternate", "LSItemContentTypes": ["net.daringfireball.markdown"]}]
        imported = [{"UTTypeIdentifier": "net.daringfireball.markdown",
                     "UTTypeConformsTo": ["public.plain-text"],
                     "UTTypeTagSpecification": {"public.filename-extension": ["md"],
                                                "public.mime-type": ["text/markdown"]}}]
        imported.extend([
            {"UTTypeIdentifier": identifier, "UTTypeConformsTo": [parent],
             "UTTypeTagSpecification": {"public.filename-extension": [ext], "public.mime-type": mime}}
            for identifier, parent, ext, mime in [
                ("org.webmproject.webm", "public.audiovisual-content", "webm", ["video/webm", "audio/webm"]),
                ("org.matroska.mkv", "public.movie", "mkv", ["video/x-matroska"]),
                ("org.xiph.ogg-video", "public.movie", "ogv", ["video/ogg"]),
                ("org.xiph.ogg-audio", "public.audio", "ogg", ["audio/ogg"]),
                ("org.xiph.opus", "public.audio", "opus", ["audio/opus"]),
                ("org.xiph.flac", "public.audio", "flac", ["audio/flac"]),
            ]])
        document.extend([
            {"CFBundleTypeName": label, "CFBundleTypeRole": role, "LSHandlerRank": "Alternate",
             "LSItemContentTypes": [identifier]}
            for label, role, identifier in [("Canvas", "Editor", "pro.kosenkov.chekakobs.canvas"),
                                             ("Bases", "Editor", "pro.kosenkov.chekakobs.base"),
                                             ("PDF", "Viewer", "com.adobe.pdf")]])
        document.append({"CFBundleTypeName": "Image", "CFBundleTypeRole": "Viewer",
                         "LSHandlerRank": "Alternate",
                         "LSItemContentTypes": ["public.png", "public.jpeg", "com.microsoft.bmp",
                                                "com.compuserve.gif", "org.webmproject.webp", "public.svg-image"]})
        document.extend([
            {"CFBundleTypeName": "Audio", "CFBundleTypeRole": "Viewer", "LSHandlerRank": "Alternate",
             "LSItemContentTypes": ["public.mp3", "public.mpeg-4-audio", "com.microsoft.waveform-audio",
                                    "org.xiph.flac", "org.xiph.ogg-audio", "org.xiph.opus"]},
            {"CFBundleTypeName": "Video", "CFBundleTypeRole": "Viewer", "LSHandlerRank": "Alternate",
             "LSItemContentTypes": ["public.mpeg-4", "com.apple.quicktime-movie",
                                    "org.matroska.mkv", "org.xiph.ogg-video",
                                    "org.webmproject.webm", "public.3gpp"]}])
        types = [{"UTTypeIdentifier": f"pro.kosenkov.chekakobs.{ext}",
                  "UTTypeConformsTo": [parent], "UTTypeDescription": label,
                  "UTTypeTagSpecification": {"public.filename-extension": [ext]}}
                 for ext, parent, label in [("canvas", "public.json", "JSON Canvas"),
                                             ("base", "public.plain-text", "Bases")]]
        numeric = version.split("+", 1)[0].split("-", 1)[0]
        if (info.get("CFBundleVersion") != numeric
                or info.get("CFBundleShortVersionString") != numeric
                or info.get("CFBundlePackageType") != "APPL"
                or not info.get("NSMicrophoneUsageDescription", "").strip()
                or info.get("CFBundleURLTypes") != expected
                or info.get("CFBundleDocumentTypes") != document
                or info.get("UTImportedTypeDeclarations") != types + imported
                or info.get("CFBundleIconFile") != "CheKakObs.icns"
                or info.get("CFBundleExecutable") != "CheKakObs"
                or info.get("CFBundleIdentifier") != "pro.kosenkov.chekakobs"):
            raise ValueError(f"{platform}: inconsistent application bundle metadata")
    elif platform == "linux-x64":
        ini = configparser.ConfigParser(interpolation=None)
        ini.optionxform = str
        ini.read_string(data.decode("utf-8"))
        entry = ini["Desktop Entry"]
        if (entry.get("Exec") != "CheKakObs --open-item %U"
                or entry.get("MimeType") != "x-scheme-handler/chekakobs;text/markdown;application/pdf;application/x-chekakobs-canvas;application/x-chekakobs-base;image/png;image/jpeg;image/bmp;image/gif;image/webp;image/svg+xml;audio/x-wav;audio/mpeg;audio/flac;audio/ogg;audio/opus;audio/x-opus+ogg;audio/mp4;audio/webm;audio/3gpp;video/webm;video/3gpp;video/mp4;video/quicktime;video/x-matroska;video/ogg;"
                or entry.get("TryExec") != "CheKakObs"
                or entry.get("Icon") != "pro.kosenkov.chekakobs"
                or entry.get("StartupWMClass") != "pro.kosenkov.chekakobs"
                or entry.get("Type") != "Application"):
            raise ValueError("Invalid Linux scheme handler")
    else:
        source = Path(__file__).with_name("chekakobs-uri.ps1").read_text("utf-8")
        if data.decode("utf-8").replace("\r\n", "\n") != source:
            raise ValueError("Packaged Windows registration script differs from release source")


def inspect(path, platform, version, *, verified_files=None, mac_signatures=None, windows_signer=None, metadata=None, local_source=None):
    prefix = f"CheKakObs-v{version}-{platform}/"
    programs = binaries(platform)
    hashes, docs = {}, {}
    mac_minimum = {}
    windows_subsystems = {}
    limits = {"CANDIDATE.json": 16384, "SHA256SUMS": 8 << 20, "licenses/dependencies.json": 16 << 20}
    if local_source is not None:
        if platform != "windows-x64" or not re.fullmatch(r"[a-f0-9]{64}", local_source):
            raise ValueError("Expected a Windows working-tree SHA256")
        prefix = f"CheKakObs-{version}-local-{TARGETS[platform]}/"
        limits["BUILD.txt"] = limits.pop("CANDIDATE.json")
    limits[uri_entry(platform)] = 64 << 10
    mac_icon = "CheKakObs.app/Contents/Resources/CheKakObs.icns"
    linux_types = "share/mime/packages/pro.kosenkov.chekakobs.xml"
    linux_icon = "share/icons/hicolor/scalable/apps/pro.kosenkov.chekakobs.svg"
    if platform == "windows-x64":
        limits["windows-runtime.json"] = 256 << 10
        limits["BUILD.txt"] = 16384
    elif platform.startswith("macos-"):
        limits[mac_icon] = 8 << 20
    elif platform == "linux-x64":
        limits[linux_icon] = 128 << 10
        limits[linux_types] = 64 << 10
        limits["linux-desktop.py"] = 64 << 10
        limits["linux-runtime.json"] = 256 << 10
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
                if platform.startswith("macos-"):
                    mac_minimum[PurePosixPath(key).name] = mac_requirements(stream, platform, key, digest)
                else:
                    head = stream.read(65536 + 94)
                    subsystem = check_image(io.BytesIO(head), platform, key)
                    if platform == "windows-x64":
                        windows_subsystems[key] = subsystem
                    digest.update(head)
            while chunk := stream.read(1 << 20):
                digest.update(chunk)
            hashes[key] = digest.hexdigest()
    required = programs | limits.keys() | {"Cargo.lock", "LICENSE", "BUILD.txt", "START.md"}
    if missing := required - hashes.keys():
        raise ValueError(f"Missing {platform} files: {sorted(missing)}")
    check_uri_entry(platform, docs[uri_entry(platform)], version)
    if platform == "windows-x64":
        runtime = json.loads(docs["windows-runtime.json"])
        if not isinstance(runtime, dict) or set(runtime) != set(BINS):
            raise ValueError("Incomplete Windows runtime inventory")
        for binary, record in runtime.items():
            exe = binary + ".exe"
            libraries = record.get("dependencies") if isinstance(record, dict) else None
            if (not isinstance(libraries, list) or not libraries
                    or any(not isinstance(lib, str) or not re.fullmatch(r"[a-z0-9_.+-]+\.dll", lib)
                           for lib in libraries)
                    or libraries != sorted(set(libraries))
                    or record.get("sha256") != hashes[exe]
                    or record.get("subsystem") != windows_subsystems[exe]):
                raise ValueError(f"{binary}: invalid Windows runtime inventory")
    if mac_icon in docs:
        info = plistlib.loads(docs[uri_entry(platform)])
        if info.get("LSMinimumSystemVersion") != mac_minimum[BINS[0]]:
            raise ValueError(f"{platform}: Info.plist differs from desktop deployment target")
        contents = "CheKakObs.app/Contents/"
        if contents + "_CodeSignature/CodeResources" not in hashes:
            raise ValueError(f"{platform}: missing signed resource manifest")
        legal = contents + "Resources/Legal/"
        bundled = {key.removeprefix(legal): digest for key, digest in hashes.items()
                   if key.startswith(legal)}
        distributed = {key: digest for key, digest in hashes.items()
                       if key == "LICENSE" or key.startswith("licenses/")
                       or (key.startswith("docs/") and "LICENSE" in key)}
        if bundled != distributed:
            raise ValueError(f"{platform}: application notices differ from archive notices")
        icon = docs[mac_icon]
        if len(icon) <= 16 or icon[:4] != b"icns" or int.from_bytes(icon[4:8], "big") != len(icon):
            raise ValueError(f"{platform}: invalid icon container")
    if "linux-desktop.py" in docs:
        runtime = json.loads(docs["linux-runtime.json"])
        if not isinstance(runtime, dict) or set(runtime) != set(BINS):
            raise ValueError("Incomplete Linux runtime inventory")
        for binary, record in runtime.items():
            if (not isinstance(record, dict) or record.get("sha256") != hashes["bin/" + binary]
                    or not isinstance(record.get("interpreter"), str)
                    or not record["interpreter"].startswith("/")
                    or not isinstance(record.get("needed"), list) or not record["needed"]
                    or any(not isinstance(lib, str) or not lib or "/" in lib for lib in record["needed"])
                    or (record.get("glibc") is not None
                        and not re.fullmatch(r"[0-9]+(?:\.[0-9]+)+", str(record["glibc"])))):
                raise ValueError(f"{binary}: invalid Linux runtime inventory")
        source = Path(__file__).with_name("linux-desktop.py")
        if docs["linux-desktop.py"].decode("utf-8").replace("\r\n", "\n") != source.read_text("utf-8"):
            raise ValueError("Linux desktop registration script differs from release source")
    if linux_types in docs:
        source = Path(__file__).resolve().parents[1] / "apps/desktop/documents.xml"
        if docs[linux_types].decode("utf-8").replace("\r\n", "\n") != source.read_text("utf-8"):
            raise ValueError("Linux document types differ from release source")
    if linux_icon in docs:
        source = Path(__file__).resolve().parents[1] / "apps/desktop/app-icon.svg"
        if docs[linux_icon].decode("utf-8").replace("\r\n", "\n") != source.read_text("utf-8"):
            raise ValueError("Linux launcher icon differs from release source")
    sums_digest = hashes.pop("SHA256SUMS")
    expected = sorted(f"{digest}  {key}" for key, digest in hashes.items())
    if sorted(docs["SHA256SUMS"].decode().splitlines()) != expected:
        raise ValueError(f"{path}: internal checksums do not match")
    local_records = [line for line in docs.get("BUILD.txt", b"").decode().splitlines()
                     if line.startswith("CheKakObs-local-")]
    if local_source is None:
        if local_records:
            raise ValueError("A release candidate cannot also be a local Windows build")
        manifest = json.loads(docs["CANDIDATE.json"])
        revision = manifest["commit"]
        if not re.fullmatch(r"(?:[a-f0-9]{40}|[a-f0-9]{64})", revision):
            raise ValueError(f"{path}: invalid release commit")
    else:
        from local_windows import MARKER
        if (len(local_records) != 1 or not local_records[0].startswith(MARKER)
                or "CANDIDATE.json" in hashes):
            raise ValueError("Expected a local Windows build without release metadata")
        manifest = json.loads(local_records[0][len(MARKER):])
        if (not isinstance(manifest, dict)
                or set(manifest) != {"version", "target", "source_sha256", "mcp_version", "windows_signer"}
                or manifest["source_sha256"] != local_source):
            raise ValueError("Local ZIP differs from current Windows source inventory")
        revision = local_source
    if platform == "windows-x64":
        signer = manifest.get("windows_signer")
        if signer is not None and (not isinstance(signer, str) or not re.fullmatch(r"[A-F0-9]{40}", signer)):
            raise ValueError("Invalid Windows signer thumbprint")
        if windows_signer is not None and signer != windows_signer.upper():
            raise ValueError("Windows candidate does not declare the requested signing certificate")
    if mac_minimum and manifest.get("macos_minimum") != mac_minimum:
        raise ValueError(f"{platform}: candidate deployment targets differ from signed executables")
    if mac_minimum:
        signature = manifest.get("macos_signature")
        if not isinstance(signature, dict) or set(signature) != {"mode", "team"}:
            raise ValueError(f"{platform}: missing signing metadata")
        mode, team = signature["mode"], signature["team"]
        if mode == "adhoc":
            if team is not None:
                raise ValueError(f"{platform}: local signing must omit team identity")
        elif (mode not in ("developer-id", "notarized") or not isinstance(team, str)
              or not re.fullmatch(r"[A-Z0-9]{10}", team)):
            raise ValueError(f"{platform}: unexpected macOS signature metadata")
        if mac_signatures is not None:
            mac_signatures.add((mode, team))
    notices = json.loads(docs["licenses/dependencies.json"])
    if (manifest["version"] != version or manifest["target"] != TARGETS[platform]
            or notices["target"] != TARGETS[platform] or not notices["packages"]):
        raise ValueError(f"{path}: inconsistent candidate metadata")
    check_notices(notices["packages"], hashes)
    check_inventory(notices, hashes, required, platform)
    if notices["manual_review"]:
        print(f"{platform}: review license texts for {', '.join(notices['manual_review'])}")
    if metadata is not None:
        metadata.update(manifest)
    if verified_files is not None:
        verified_files.update(hashes, SHA256SUMS=sums_digest)
    return revision, hashes["Cargo.lock"], manifest["mcp_version"]


def verify_shared_resources(root, platform, files):
    paths = (root / "scripts/package-resources.txt").read_text("utf-8").splitlines()
    for name in ["LICENSE", *paths]:
        data = (root / name).read_bytes()
        # Git on Windows can materialize CRLF for text resources.
        lf = data.replace(b"\r\n", b"\n")
        accepted = {hashlib.sha256(data).hexdigest()}
        if b"\0" not in data:
            accepted.update(hashlib.sha256(value).hexdigest()
                            for value in (lf, lf.replace(b"\n", b"\r\n")))
        if files.get(name) not in accepted:
            raise ValueError(f"{platform}: missing or modified shared resource {name}")
        if platform.startswith("macos-") and name.startswith(("apps/clipper/", "examples/extensions/")):
            if files.get("CheKakObs.app/Contents/Resources/" + name) != files[name]:
                raise ValueError(f"{platform}: app bundle differs from archive for {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("version", help="Desktop version without v")
    parser.add_argument("folder", type=Path, help="Directory containing the selected native archives")
    parser.add_argument("--windows-only", action="store_true",
                        help="Stage or compare just Windows x64, separate from a four-platform set")
    parser.add_argument("--expected-commit", help="Require this full commit ID and match the local lockfile and package versions")
    parser.add_argument("--notarized-team", help="Require both Mac manifests to declare notarization by this Team ID")
    parser.add_argument("--windows-signer", help="Require this certificate thumbprint in the Windows manifest")
    parser.add_argument("--regression-logs", type=Path,
                        help="Cross-check an existing release set against matching check.ps1 log directories without staging")
    options = parser.parse_args()
    if options.windows_only and options.notarized_team is not None:
        parser.error("--notarized-team requires a set including macOS")
    options.platforms = ("windows-x64",) if options.windows_only else tuple(TARGETS)
    if options.regression_logs is not None and options.expected_commit is None:
        parser.error("--regression-logs requires --expected-commit")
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
    if options.regression_logs is not None:
        from regression_evidence import compare
        compare(options, expected)
        return
    kind = "windows-sets" if options.windows_only else "release-sets"
    dest = root / "target" / kind / version
    if dest.exists():
        parser.error(f"Existing set will not be overwritten: {dest}")
    dest.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=dest.parent) as work:
        stage = Path(work) / version
        stage.mkdir()
        common = set()
        mac_signatures = set()
        sums = []

        def stage_archive(platform):
            signatures = set()
            path = stage / filename(version, platform)
            shutil.copyfile(options.folder / path.name, path)
            files = {}
            identity = inspect(path, platform, version, mac_signatures=signatures,
                               windows_signer=options.windows_signer, verified_files=files)
            if options.expected_commit is not None:
                verify_shared_resources(root, platform, files)
            if options.expected_commit is not None and identity != expected:
                raise ValueError(f"{platform}: unexpected source revision, Cargo.lock or MCP version")
            with path.open("rb") as stream:
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
            return identity, signatures, f"{digest}  {path.name}\n"

        # Keep archive readers independent. Join all workers before cleanup or rename.
        with ThreadPoolExecutor(max_workers=2) as pool:
            for identity, signatures, checksum in pool.map(stage_archive, options.platforms):
                common.add(identity)
                mac_signatures.update(signatures)
                sums.append(checksum)
        if len(common) != 1:
            raise ValueError("Different source revisions, Cargo.lock or MCP versions")
        if not options.windows_only and len(mac_signatures) != 1:
            raise ValueError("Different macOS signing modes or teams")
        if options.notarized_team is not None and mac_signatures != {("notarized", options.notarized_team)}:
            raise ValueError("Expected notarization by the specified macOS team")
        if not options.windows_only:
            print("macOS manifest signing mode and team:", mac_signatures.pop())
        (stage / "SHA256SUMS.txt").write_text("".join(sorted(sums)), "utf-8", newline="\n")
        stage.rename(dest)
        print(f"Staged {dest} from {common.pop()[0]}. No tests or publication performed.")


if __name__ == "__main__":
    main()
