"""Build installable Linux packages from the same inspected GNU archive."""
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile

VERSION = "1.0.0"
PREFIX = f"CheKakObs-v{VERSION}-linux-x64"
ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/release-sets" / VERSION
ARCHIVE = OUT / (PREFIX + ".tar.gz")
DEB = f"CheKakObs-v{VERSION}-ubuntu-x64.deb"
ARCH = f"chekakobs-{VERSION}-1-x86_64.pkg.tar.zst"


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


def package(work):
    tree = install_tree(work)
    # makepkg runs as an unprivileged user. No network or source checkout inside the builder.
    (work / "PKGBUILD").write_text(f"""pkgname=chekakobs
pkgver={VERSION}
pkgrel=1
pkgdesc='Local Markdown workspace with Canvas, Bases and MCP'
arch=('x86_64')
url='https://github.com/KosenkovPro/CheKakObs'
license=('MIT')
depends=('glibc' 'gcc-libs' 'alsa-lib' 'fontconfig' 'freetype2' 'gtk3' 'webkit2gtk-4.1' 'wayland' 'libxkbcommon-x11' 'libxcb' 'libx11' 'vulkan-icd-loader' 'xdg-desktop-portal')
options=('!strip' '!debug')
package() {{
    cp -a "$startdir/tree/." "$pkgdir/"
}}
""")
    subprocess.run(["docker", "run", "--rm", "--network=none", "-v", f"{work}:/build",
                    "-w", "/build", "archlinux:base-devel@sha256:5156130a76cb30d6ac51cf4eddc9973337d5f8cf07eb40cea830850fac016f69", "bash", "-ec",
                    'useradd -m -o -u "$(stat -c %u /build)" builder; '
                    'runuser -u builder -- makepkg --nodeps --noconfirm'], check=True)
    control = tree / "DEBIAN"
    control.mkdir()
    (control / "control").write_text(f"""Package: chekakobs
Version: {VERSION}-1
Section: editors
Priority: optional
Architecture: amd64
Maintainer: CheKakObs <KosenkovPro@users.noreply.github.com>
Homepage: https://github.com/KosenkovPro/CheKakObs
Depends: libc6 (>= 2.39), libgcc-s1, libstdc++6, libasound2t64, libfontconfig1, libfreetype6, libgtk-3-0t64, libwebkit2gtk-4.1-0, libwayland-client0, libxkbcommon-x11-0, libx11-xcb1, libxcb-shape0, libxcb-xfixes0, libvulkan1, xdg-desktop-portal
Description: Local Markdown workspace with Canvas, Bases and MCP
""")
    subprocess.run(["dpkg-deb", "--root-owner-group", "--build", tree, work / DEB], check=True)
    for name in (DEB, ARCH):
        shutil.move(work / name, OUT / name)
    sums = OUT / "SHA256SUMS.txt"
    sums.write_text("".join(sorted([*sums.read_text().splitlines(True), checksum(OUT / DEB),
                                    checksum(OUT / ARCH)])))


if __name__ == "__main__":
    if sys.platform != "linux" or checksum(ARCHIVE) not in (OUT / "SHA256SUMS.txt").read_text().splitlines(True):
        raise SystemExit("Require the staged Linux x64 package and matching digest")
    with tempfile.TemporaryDirectory(dir=OUT.parent) as temp:
        package(Path(temp))
