"""Build installable Linux packages from the same inspected GNU archive."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

VERSION = "1.0.1"
ARCH_VERSION = VERSION.replace("-rc.", "rc")
DEB_VERSION = VERSION.replace("-rc.", "~rc.")
ARCH_BUILDER = "archlinux:base-devel@sha256:5156130a76cb30d6ac51cf4eddc9973337d5f8cf07eb40cea830850fac016f69"
PREFIX = f"CheKakObs-v{VERSION}-linux-x64"
ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/release-sets" / VERSION
ARCHIVE = OUT / (PREFIX + ".tar.gz")
DEB = f"CheKakObs-v{VERSION}-ubuntu-x64.deb"
ARCH = f"chekakobs-{ARCH_VERSION}-1-x86_64.pkg.tar.zst"


def checksum(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest() + "  " + path.name + "\n"


def install_tree(work):
    with tarfile.open(ARCHIVE) as archive:
        archive.extractall(work, filter="data")
    tree = work / "tree"
    app = tree / "opt/chekakobs"
    app.parent.mkdir(parents=True)
    (work / PREFIX).rename(app)
    commands = tree / "usr/bin"
    commands.mkdir(parents=True)
    for name in ("CheKakObs", "ckobs", "chekakobs-mcp"):
        if not (app / "bin" / name).is_file():
            raise ValueError(f"Missing executable {name}")
        (commands / name).symlink_to("../../opt/chekakobs/bin/" + name)
    shutil.copytree(app / "share", tree / "usr/share")
    legal = tree / "usr/share/licenses/chekakobs"
    legal.mkdir(parents=True)
    shutil.copyfile(app / "LICENSE", legal / "LICENSE")
    return tree


def inventory(tree):
    files = {}
    for path in tree.rglob("*"):
        key = path.relative_to(tree).as_posix()
        if path.is_symlink():
            files[key] = ("link", path.readlink().as_posix())
        elif path.is_file():
            with path.open("rb") as stream:
                files[key] = ("file", bool(path.stat().st_mode & 0o111),
                              hashlib.file_digest(stream, "sha256").digest())
        elif not path.is_dir():
            raise ValueError(f"Unexpected staged entry: {key}")
    return files


def verify_payload(package, expected):
    # Compare installed files against the common tree, before either installer
    # can be moved to the release set. Never execute package scripts.
    arch = package.name == ARCH
    command = ["zstd", "-dc", package] if arch else ["dpkg-deb", "--fsys-tarfile", package]
    remaining = dict(expected)
    metadata = {".PKGINFO", ".BUILDINFO", ".MTREE"} if arch else set()
    with subprocess.Popen(command, stdout=subprocess.PIPE) as proc:
        with proc.stdout as pipe, tarfile.open(fileobj=pipe, mode="r|") as archive:
            for entry in archive:
                key = entry.name.removeprefix("./")
                if entry.isdir():
                    continue
                if key in metadata and entry.isfile():
                    metadata.remove(key)
                    continue
                if key not in remaining or entry.uid or entry.gid:
                    raise ValueError(f"Unexpected {package.name} entry or owner: {key}")
                if entry.issym():
                    record = ("link", entry.linkname)
                elif entry.isfile() and not entry.mode & 0o6022:
                    digest = hashlib.sha256()
                    with archive.extractfile(entry) as stream:
                        while chunk := stream.read(1024 * 1024):
                            digest.update(chunk)
                    record = ("file", bool(entry.mode & 0o111), digest.digest())
                else:
                    raise ValueError(f"Unexpected {package.name} file type or permissions: {key}")
                if record != remaining.pop(key):
                    raise ValueError(f"Changed {package.name} payload: {key}")
            # Drain trailing tar padding before checking decompressor status.
            while pipe.read(65536):
                pass
        if proc.wait():
            raise ValueError(f"Failed to read {package.name}")
    if remaining or metadata:
        raise ValueError(f"Missing {package.name} entries: {sorted(remaining.keys() | metadata)}")


def source_epoch(tree):
    # Derive the timestamp from the exact source of the inspected archive.
    manifest = json.loads((tree / "opt/chekakobs/CANDIDATE.json").read_text("utf-8"))
    commit = manifest["commit"]
    if not re.fullmatch(r"[a-f0-9]{40}(?:[a-f0-9]{24})?", commit):
        raise ValueError("Invalid candidate commit")
    epoch = subprocess.check_output(
        ["git", "show", "-s", "--format=%ct", commit, "--"], cwd=ROOT, text=True
    ).strip()
    if not re.fullmatch(r"[0-9]+", epoch):
        raise ValueError("Missing candidate timestamp")
    return epoch


def build_arch(work, epoch):
    # makepkg runs as an unprivileged user. No network or source checkout inside the builder.
    (work / "PKGBUILD").write_text(f"""pkgname=chekakobs
pkgver={ARCH_VERSION}
pkgrel=1
pkgdesc='Local Markdown workspace with Canvas, Bases and MCP'
arch=('x86_64')
url='https://github.com/KosenkovPro/CheKakObs'
license=('MIT')
depends=('glibc' 'gcc-libs' 'alsa-lib' 'ffmpeg' 'git' 'ca-certificates' 'fontconfig' 'freetype2' 'gtk3' 'webkit2gtk-4.1' 'wayland' 'libxkbcommon-x11' 'libxcb' 'libx11' 'vulkan-icd-loader' 'xdg-desktop-portal')
options=('!strip' '!debug')
package() {{
    cp -a "$startdir/tree/." "$pkgdir/"
}}
""")
    subprocess.run(["docker", "run", "--rm", "--network=none", "-v", f"{work}:/build",
                    "-e", f"SOURCE_DATE_EPOCH={epoch}", "-w", "/build", ARCH_BUILDER, "bash", "-ec",
                    'useradd -m -o -u "$(stat -c %u /build)" builder; '
                    'runuser -u builder -- env SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" TZ=UTC makepkg --nodeps --noconfirm'], check=True)


def build_deb(work, epoch):
    tree = work / "tree"
    control = tree / "DEBIAN"
    control.mkdir()
    (control / "control").write_text(f"""Package: chekakobs
Version: {DEB_VERSION}-1
Section: editors
Priority: optional
Architecture: amd64
Maintainer: CheKakObs <KosenkovPro@users.noreply.github.com>
Homepage: https://github.com/KosenkovPro/CheKakObs
Depends: libc6 (>= 2.39), libgcc-s1, libstdc++6, libasound2t64, ffmpeg, git, ca-certificates, libfontconfig1, libfreetype6, libgtk-3-0t64, libwebkit2gtk-4.1-0, libwayland-client0, libxkbcommon-x11-0, libx11-xcb1, libxcb-shape0, libxcb-xfixes0, libvulkan1, xdg-desktop-portal
Description: Local Markdown workspace with Canvas, Bases and MCP
""")
    subprocess.run(["dpkg-deb", "--root-owner-group", "-Zzstd", "-z6", "--build", tree, work / DEB],
                   env={**os.environ, "SOURCE_DATE_EPOCH": epoch, "TZ": "UTC"}, check=True)


def package(work, *, linux_only=False):
    sums = OUT / "SHA256SUMS.txt"
    original = sums.read_bytes()
    lines = original.decode("utf-8").splitlines(True)
    names = {f"CheKakObs-v{VERSION}-{suffix}" for suffix in (
        "windows-x64.zip", "macos-x64.tar.gz", "macos-arm64.tar.gz", "linux-x64.tar.gz"
    )}
    if linux_only:
        names = {ARCHIVE.name}
    if (len(lines) != len(names) or {line[66:].rstrip("\n") for line in lines} != names
            or any(not re.fullmatch(r"[a-f0-9]{64}  [A-Za-z0-9._+-]+\n", line) for line in lines)
            or checksum(ARCHIVE) not in lines
            or any(os.path.lexists(OUT / name) for name in (DEB, ARCH))):
        raise ValueError("Expected a fresh checked archive set without installers")
    arch = work / "arch"
    deb = work / "deb"
    arch.mkdir()
    deb.mkdir()
    tree = install_tree(arch)
    epoch = source_epoch(tree)
    expected = inventory(tree)
    # Keep DEBIAN/control out of makepkg's tree and the Docker mount.
    shutil.copytree(tree, deb / "tree", symlinks=True)

    def build_verified(builder, path):
        builder(path.parent, epoch)
        verify_payload(path, expected)
        return path

    # Start verification as soon as each package exists. Keep both in the
    # temporary directory until both independent comparisons have succeeded.
    with ThreadPoolExecutor(max_workers=2) as pool:
        arch_job = pool.submit(build_verified, build_arch, arch / ARCH)
        deb_job = pool.submit(build_verified, build_deb, deb / DEB)
        packages = (deb_job.result(), arch_job.result())
    # The temporary directory shares the output filesystem. Hard links
    # create each name exclusively, even with two concurrent packagers.
    staged = work / sums.name
    staged.write_text("".join(sorted([*lines, *(checksum(path) for path in packages)])),
                      encoding="utf-8", newline="\n")
    linked = []
    try:
        for path in packages:
            os.link(path, OUT / path.name)
            linked.append(path)
        if sums.read_bytes() != original:
            raise ValueError("Archive set changed during packaging")
        os.replace(staged, sums)
    except Exception:
        for path in linked:
            dest = OUT / path.name
            if dest.exists() and dest.samefile(path):
                dest.unlink()
        raise


if __name__ == "__main__":
    if sys.argv[1:] == ["--builder-image"]:
        print(ARCH_BUILDER)
        raise SystemExit(0)
    if sys.platform != "linux":
        raise SystemExit("Linux packaging requires a Linux host")
    if sys.argv[1:] not in ([], ["--linux-only"]):
        raise SystemExit("Expected --builder-image, --linux-only or no arguments")
    standalone = sys.argv[1:] == ["--linux-only"]
    if standalone:
        OUT = ROOT / "target/linux-sets" / VERSION
        ARCHIVE = OUT / (PREFIX + ".tar.gz")
    with tempfile.TemporaryDirectory(dir=OUT.parent) as temp:
        package(Path(temp), linux_only=standalone)
