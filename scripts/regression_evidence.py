"""Offline comparison of native regression records with the selected release archives."""
import hashlib
import json
from pathlib import Path
import re

import release_set


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def read_log(path):
    with path.open("rb") as stream:
        bom = stream.read(2)
    encoding = "utf-16" if bom in (b"\xff\xfe", b"\xfe\xff") else "utf-8-sig"
    with path.open(encoding=encoding, errors="replace") as stream:
        for line in stream:
            yield line.rstrip("\r\n")


def validate_logs(directory, target, windows, receipt):
    runs = receipt["nativeRuns"]
    if type(runs) is not int or not 1 <= runs <= 100:
        raise ValueError(f"{directory}: invalid native run count")
    marker = ("test smoke::native_editor ... ok" if windows
              else f"CheKakObs native-ui passed on {target}")
    if receipt["nativeMarker"] != marker:
        raise ValueError(f"{directory}: native marker mismatch")
    required = {"rustc", "candidate", "npm-ci", "npm-build", "format", "format-desktop",
                "build", "lint", "vault", "mcp", "desktop", "restore-build"}
    if windows:
        required.add("accesskit")
    required.update(f"native-{i}" for i in range(1, runs + 1))
    logs = receipt["logs"]
    names = {name + ".log" for name in required}
    if set(logs) not in (names, names | {"session.log"}):
        raise ValueError(f"{directory}: missing or unexpected regression stages")
    for name, checksum in logs.items():
        path = directory / name
        if digest(path) != checksum.lower():
            raise ValueError(f"{path}: log digest mismatch")
        if name.startswith("native-") and not any(marker in line for line in read_log(path)):
            raise ValueError(f"{path}: no native completion marker")
    if f"host: {target}" not in read_log(directory / "rustc.log"):
        raise ValueError(f"{directory}: different Rust host")


def validate_record(options, key, archive, checksum, expected, files, manifest):
    directory = options.regression_logs / key
    receipt = json.loads((directory / "native-regression.json").read_bytes())
    candidate = directory / "candidate.json"
    package = json.loads(candidate.read_bytes())
    if (digest(candidate) != receipt["candidateReportSha256"].lower()
            or package != receipt["package"]):
        raise ValueError(f"{key}: candidate report differs from the completed run")
    windows = key == "windows-x64"
    target = release_set.TARGETS[key]
    binaries = release_set.binaries(key)
    expected_package = dict(platform=key, target=target, version=options.version,
                            commit=expected[0], archive=archive.name, archiveSha256=checksum,
                            mcpVersion=expected[2], binaries={p: files[p] for p in binaries})
    if any(package[field] != value for field, value in expected_package.items()):
        raise ValueError(f"{key}: regression used a different package, binary or revision")
    release_set.check_installation(package["installation"], key, options.version, files)
    if windows:
        publisher = manifest.get("windows_signer")
        probes = ["authenticode-timestamp" if publisher else "windows-unsigned", "windows-install-check"]
        release_set.check_windows_report(package["installation"], files, manifest)
        require_pin = options.windows_signer is not None
    elif key.startswith("macos-"):
        signature = manifest["macos_signature"]
        publisher = signature["team"]
        probes = ["codesign-" + signature["mode"]]
        if signature["mode"] == "notarized":
            probes.extend(["stapler", "gatekeeper"])
        require_pin = options.notarized_team is not None
    else:
        publisher, probes, require_pin = None, ["linux-runtime"], False
    if not windows:
        probes.append(key.split("-", 1)[0] + "-install-check")
    probes.extend(["versions", "desktop-formula", "cli-config", "mcp-read-only"])
    if (package["probes"] != probes or package["publisher"] != publisher
            or type(package["publisherPinned"]) is not bool
            or (require_pin and not package["publisherPinned"])
            or (package["publisherPinned"] and not publisher)):
        raise ValueError(f"{key}: inconsistent package probes or publisher checks")
    local = receipt["localBuild"]
    # Local Cargo executables need not match signed, packaged binaries.
    if (set(local) != {Path(p).name for p in binaries}
            or any(not re.fullmatch(r"[a-fA-F0-9]{64}", value) for value in local.values())):
        raise ValueError(f"{key}: incomplete local build record")
    validate_logs(directory, target, windows, receipt)
    print(f"{key}: matched {receipt['nativeRuns']} native run(s) to {archive.name} {checksum}")


def compare(options, expected):
    signatures = set()
    sums = []
    platforms = getattr(options, "platforms", tuple(release_set.TARGETS))
    for key in platforms:
        archive = options.folder / release_set.filename(options.version, key)
        files, manifest = {}, {}
        checksum = digest(archive)
        identity = release_set.inspect(archive, key, options.version, verified_files=files,
                                       mac_signatures=signatures, metadata=manifest,
                                       windows_signer=options.windows_signer)
        if identity != expected or digest(archive) != checksum:
            raise ValueError(f"{key}: archive or source mismatch")
        validate_record(options, key, archive, checksum, expected, files, manifest)
        sums.append(f"{checksum}  {archive.name}")
    if any(key.startswith("macos-") for key in platforms) and (
            len(signatures) != 1 or (options.notarized_team is not None and
                                     signatures != {("notarized", options.notarized_team)})):
        raise ValueError("Inconsistent macOS signing mode or team")
    if (options.folder / "SHA256SUMS.txt").read_text("utf8").splitlines() != sorted(sums):
        raise ValueError("Release set checksums differ from the selected regression archives")
    print(f"Matched automated records for {', '.join(platforms)}. Review installed UI, input and visual parity separately.")
