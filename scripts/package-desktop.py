"""Build a native local candidate. No installation, test execution or publication."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import platform
import plistlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile

from release_set import BINS, TARGETS, TLS_NOTICES, check_image, check_notices, filename

ROOT = Path(__file__).resolve().parents[1]
PACKAGES = ["-p", "chekakobs-desktop", "-p", "chekakobs-mcp"]
LOCAL = {"chekakobs-desktop", "chekakobs-mcp", "vault"}


def output(*args):
    return subprocess.check_output(args, cwd=ROOT, encoding="utf-8")


def sha(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def dependencies(target, offline):
    """Match the two selected products, excluding prototypes and dev dependencies."""
    flags = ["--locked", *offline]
    tree = output("cargo", "tree", *flags, *PACKAGES, "--target", target,
                  "--edges", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}|{l}")
    wanted = {}
    for row in tree.splitlines():
        if not row.strip():
            continue
        label, license_id = row.removesuffix(" (*)").rsplit("|", 1)
        name, version, *_ = label.split()
        if name not in LOCAL:
            wanted[name, version.removeprefix("v")] = license_id
    metadata = json.loads(output("cargo", "metadata", *flags, "--format-version", "1",
                                 "--filter-platform", target))
    for key in sorted(wanted):
        matches = [p for p in metadata["packages"] if (p["name"], p["version"]) == key]
        if len(matches) != 1:
            raise ValueError(f"Ambiguous or missing Cargo metadata for {key}")
        yield matches[0], wanted[key]


UPSTREAM = ROOT / "docs" / "upstream"


def notice_index():
    index = {}
    for entry in json.loads((UPSTREAM / "index.json").read_text("utf-8")):
        for folder in entry["packages"]:
            if folder in index:
                raise ValueError(f"Duplicate upstream notice for {folder}")
            index[folder] = entry
    return index


def supplement(entry, package, base, folder, destination, included):
    """Only reuse a reviewed upstream file for the exact published crate revision."""
    vcs = base / ".cargo_vcs_info.json"
    if (package["source"] != "registry+https://github.com/rust-lang/crates.io-index"
            or not vcs.is_file() or vcs.is_symlink()):
        return None
    git = json.loads(vcs.read_text("utf-8"))["git"]
    revision = entry["revision"]
    if git.get("dirty") or git["sha1"] != revision:
        return None
    repo = (package["repository"] or "").removesuffix(".git")
    prefix = repo.replace("https://github.com/", "https://raw.githubusercontent.com/")
    if not entry["source"].startswith(f"{prefix}/{revision}/"):
        raise ValueError(f"Unexpected notice origin for {folder}")
    license_id = entry["license"]
    if license_id and license_id not in re.split(r" OR |/", package["license"] or ""):
        raise ValueError(f"License mismatch for {folder}")
    source = UPSTREAM / entry["file"]
    if (source.is_symlink() or source.resolve().parent != UPSTREAM.resolve()
            or sha(source) != entry["sha256"]):
        raise ValueError(f"Invalid upstream notice for {folder}")
    relative = "upstream/" + source.name
    path = destination / folder / relative
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("xb") as stream:
        stream.write(source.read_bytes())
    included.append(relative)
    return {key: entry[key] for key in ("source", "revision", "license", "sha256")}


def notices(target, destination, offline):
    destination.mkdir(parents=True)
    index = notice_index()
    records, missing = [], []
    hashes = {}
    for package, license_id in dependencies(target, offline):
        base = Path(package["manifest_path"]).parent
        name, version = package["name"], package["version"]
        folder = f"{name}-{version}"
        paths = {p for p in base.iterdir()
                 if p.name.lower().startswith(("license", "licence", "notice", "copying",
                                               "copyright", "authors", "chekakobs.md"))}
        if package["license_file"]:
            paths.add(base / package["license_file"])
        for relative in TLS_NOTICES.get(folder, {}):
            paths.add(base / relative)
        files = set()
        for path in paths:
            if path.is_symlink() or not path.resolve().is_relative_to(base.resolve()):
                raise ValueError(f"Unexpected license path in {folder}")
            if path.is_dir():
                files.update(path.rglob("*"))
            else:
                files.add(path)
        included = []
        for source in sorted(files):
            if source.is_symlink() or not source.resolve().is_relative_to(base.resolve()):
                raise ValueError(f"Redirected license file in {folder}")
            if not source.is_file():
                continue
            relative = source.relative_to(base)
            dest = destination / folder / relative
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, dest)
            included.append(relative.as_posix())
        upstream = None
        has_license = any(re.search("licen[cs]e|copying", f, re.I) for f in included)
        if not has_license and folder in index:
            upstream = supplement(index[folder], package, base, folder, destination, included)
            has_license = bool(upstream and upstream["license"])
        if not license_id or not has_license:
            missing.append(folder)
        for relative in included:
            hashes[f"licenses/{folder}/{relative}"] = sha(destination / folder / relative)
        source_url = (f"https://crates.io/api/v1/crates/{name}/{version}/download"
                      if package["source"] == "registry+https://github.com/rust-lang/crates.io-index"
                      else None)
        records.append(dict(name=name, version=version, license=license_id,
                            repository=package["repository"], files=included,
                            source_url=source_url, upstream=upstream))
    check_notices(records, hashes)
    report = dict(target=target, manual_review=missing, packages=records)
    (destination / "dependencies.json").write_text(
        json.dumps(report, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n")
    print(f"{target}: {len(records)} dependencies, {len(missing)} need license text review")
    for item in missing:
        print("  Review", item)


def app_bundle(root, version):
    app = root / "CheKakObs.app"
    contents = app / "Contents"
    contents.mkdir(parents=True)
    numeric = version.split("+", 1)[0].split("-", 1)[0]
    info = dict(CFBundleName="CheKakObs", CFBundleDisplayName="CheKakObs",
                CFBundleExecutable="CheKakObs", CFBundlePackageType="APPL",
                CFBundleIdentifier="pro.kosenkov.chekakobs",
                CFBundleURLTypes=[dict(CFBundleURLName="pro.kosenkov.chekakobs",
                                       CFBundleURLSchemes=["chekakobs"], CFBundleTypeRole="Viewer")],
                CFBundleShortVersionString=numeric, CFBundleVersion=numeric,
                CFBundleInfoDictionaryVersion="6.0", NSHighResolutionCapable=True,
                NSMicrophoneUsageDescription="Запись аудио по команде пользователя для вставки в заметку.")
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    return contents / "MacOS"


def quick_start(root, bindir, version, host, windows, mac):
    """Use the actual staged paths, so the guide follows changes to the archive layout."""
    gui, cli, server = [
        (bindir / (name + (".exe" if windows else ""))).relative_to(root)
        for name in BINS
    ]
    mcp_version = tomllib.loads((ROOT / "apps/mcp/Cargo.toml").read_text("utf-8"))["package"]["version"]
    prefix = ".\\" if windows else "./"
    shell = "powershell" if windows else "sh"
    folder = r"'D:\Lab\Notes'" if windows else "'/absolute/path/to/notes'"
    launch = "CheKakObs.app" if mac else str(gui)
    preview = (
        "Для встроенного предпросмотра и печати нужен WebView2 Runtime." if windows else
        "Просмотр и печать используют системный WebKit. Для печати из окна просмотра нужна macOS 11 или новее." if mac else
        "Для запуска графического клиента нужны GTK 3 и WebKitGTK 4.1. Для сохранения PDF выберите печать в файл в системном диалоге."
    )
    uri_hint = (
        "Для регистрации ссылок chekakobs:// у текущего пользователя запустите в PowerShell .\\chekakobs-uri.ps1 -Action Register. Перед переносом папки выполните .\\chekakobs-uri.ps1 -Action Unregister." if windows else
        "Обработчик chekakobs:// объявлен в CheKakObs.app. Для открытия ссылки выберите хранилище в приложении." if mac else
        "Для ссылок chekakobs:// добавьте bin в PATH графической сессии и установите файл из share/applications по инструкции docs/AUTOMATION.md."
    )
    guide = f"""# CheKakObs {version}

Сборка {host}. Распакуйте весь архив в новую папку. Для запуска откройте {launch}.
Автосохранение включено. Используйте отдельную папку с тестовыми копиями заметок.
{preview}

{uri_hint}

## Командная строка

Откройте терминал в папке этого файла. Версия ckobs в комплекте — {version},
версия сервера MCP — {mcp_version}. Номера версий у них независимы.

~~~{shell}
{prefix}{cli} --version
{prefix}{server} --version
{prefix}{cli} --help
~~~

Замените путь в примере абсолютным путём к тестовой папке Markdown.

~~~{shell}
{prefix}{cli} --vault {folder} files total
{prefix}{cli} --vault {folder} mcp:config
~~~

Последняя команда выводит JSON. Проверьте путь к серверу и выбранную папку.
Перенесите запись chekakobs в настройки доверенного клиента MCP, сохранив другие записи.
Клиент сможет читать все доступные заметки в папке, включая закрытые для публикации.
При перемещении программ или папки повторно сформируйте конфигурацию.

[Команды](docs/AUTOMATION.md) · [MCP](docs/MCP.md) · [Ограничения](docs/KNOWN-ISSUES.md)
"""
    (root / "START.md").write_text(guide, encoding="utf-8", newline="\n")


def archive(root, dest, windows):
    files = sorted(p for p in root.rglob("*") if p.is_file())
    if windows:
        with zipfile.ZipFile(dest, mode="x", compression=zipfile.ZIP_DEFLATED) as z:
            for path in files:
                info = zipfile.ZipInfo(path.relative_to(root.parent).as_posix())
                info.compress_type = zipfile.ZIP_DEFLATED
                with path.open("rb") as src, z.open(info, "w") as out:
                    shutil.copyfileobj(src, out)
    else:
        with dest.open("xb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", mtime=0) as gz:
            with tarfile.open(fileobj=gz, mode="w") as tar:
                for path in files:
                    info = tar.gettarinfo(str(path), arcname=path.relative_to(root.parent).as_posix())
                    info.uid = info.gid = info.mtime = 0
                    info.uname = info.gname = ""
                    info.mode = 0o755 if path.stat().st_mode & 0o111 else 0o644
                    with path.open("rb") as stream:
                        tar.addfile(info, stream)


def release_revision():
    paths = ["Cargo.toml", "Cargo.lock", "apps", "crates", "vendor", "prototypes",
             "examples/extensions", "scripts/package-desktop.py", "scripts/release_set.py", "scripts/chekakobs-uri.ps1",
             "LICENSE", "README.md", "README.ru.md", "docs/upstream", "docs/*LICENSE*",
             "docs/DISTRIBUTION.md", "docs/EXTENSIONS.md", "docs/AUTOMATION.md",
             "docs/MCP.md", "docs/KNOWN-ISSUES.md"]
    changes = output("git", "status", "--porcelain", "--untracked-files=normal", "--", *paths)
    if changes:
        raise ValueError(f"Uncommitted release inputs. Use local mode for development:\n{changes}")
    return output("git", "rev-parse", "--verify", "HEAD").strip()


def require_native(key, host):
    target = TARGETS[key]
    os_name = {"win32": "windows", "linux": "linux", "darwin": "macos"}.get(sys.platform)
    machine = platform.machine().lower()
    cpu = {"amd64": "x86_64", "arm64": "aarch64"}.get(machine, machine)
    if host != target or key.split("-")[0] != os_name or cpu != target.split("-")[0]:
        raise ValueError(f"{key} requires native {target}, found {host} on {sys.platform}/{machine}")
    if sys.platform == "darwin":
        translated = output("/usr/sbin/sysctl", "-in", "sysctl.proc_translated").strip()
        if translated == "1":
            raise ValueError("Use native macOS hardware for this candidate, not Rosetta")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--release-target", choices=TARGETS,
                      help="Prepare a versioned archive for a native four-platform release set")
    mode.add_argument("--notices-only", metavar="TARGET", help="Only collect Cargo notices for this target")
    options = parser.parse_args()
    offline = ["--offline"] if options.offline else []
    rust = output("rustc", "-vV")
    host = re.search(r"^host: (\S+)$", rust, re.M)[1]
    target = options.notices_only or host
    if not re.fullmatch(r"[a-z0-9_]+-(?:unknown-linux-gnu|apple-darwin|pc-windows-msvc)", target):
        parser.error(f"Unsupported target: {target}")
    dist = ROOT / "target" / "candidates"
    dist.mkdir(exist_ok=True, parents=True)
    if options.notices_only:
        folder = Path(tempfile.mkdtemp(prefix=target+"-", dir=dist))
        notices(target, folder / "licenses", offline)
        print(folder)
        return
    version = tomllib.loads((ROOT / "apps/desktop/Cargo.toml").read_text("utf-8"))["package"]["version"]
    key = options.release_target
    if key:
        require_native(key, host)
        revision = release_revision()
    windows = sys.platform == "win32"
    mac = sys.platform == "darwin"
    name = f"CheKakObs-v{version}-{key}" if key else f"CheKakObs-{version}-local-{target}"
    suffix = ".zip" if windows else ".tar.gz"
    if key and (dist / filename(version, key)).exists():
        parser.error("Versioned candidate already exists. Preserve it separately before rebuilding.")
    build = ROOT / "target" / "candidate-build"
    subprocess.run(["cargo", "build", "--release", "--locked", *offline, *PACKAGES,
                    "--target", host, "--target-dir", build], cwd=ROOT, check=True)
    with tempfile.TemporaryDirectory(dir=dist) as work:
        root = Path(work) / name
        bindir = app_bundle(root, version) if mac else root if windows else root / "bin"
        bindir.mkdir(parents=True)
        for binary in BINS:
            exe = binary + (".exe" if windows else "")
            shutil.copyfile(build / host / "release" / exe, bindir / exe)
            (bindir / exe).chmod(0o755)
            if key:
                with (bindir / exe).open("rb") as stream:
                    check_image(stream, key, exe)
        if mac:
            for binary in BINS[1:]:
                subprocess.run(["codesign", "--force", "--sign", "-", bindir / binary], check=True)
            subprocess.run(["codesign", "--force", "--sign", "-", root / "CheKakObs.app"], check=True)
            for item in [*(bindir / binary for binary in BINS), root / "CheKakObs.app"]:
                subprocess.run(["codesign", "--verify", "--strict", "--verbose=2", item], check=True)
        elif windows:
            shutil.copyfile(ROOT / "scripts/chekakobs-uri.ps1", root / "chekakobs-uri.ps1")
        else:
            desktop = root / "share/applications/pro.kosenkov.chekakobs.desktop"
            desktop.parent.mkdir(parents=True)
            desktop.write_text("[Desktop Entry]\nType=Application\nName=CheKakObs\n"
                               "Exec=CheKakObs --open-uri %u\nTryExec=CheKakObs\nTerminal=false\n"
                               "StartupWMClass=pro.kosenkov.chekakobs\n"
                               "MimeType=x-scheme-handler/chekakobs;\n"
                               "Categories=Office;TextEditor;\n", encoding="utf-8")
        quick_start(root, bindir, version, host, windows, mac)
        for file in ("LICENSE", "Cargo.lock", "README.md", "README.ru.md", "docs/DISTRIBUTION.md",
                     "docs/upstream/index.json", "docs/EXTENSIONS.md", "docs/AUTOMATION.md", "docs/MCP.md", "docs/KNOWN-ISSUES.md"):
            (root / file).parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(ROOT / file, root / file)
        for path in (ROOT / "docs").glob("*LICENSE*"):
            shutil.copyfile(path, root / "docs" / path.name)
        for folder, files in [("apps/clipper", ["manifest.json", "popup.html", "popup.css", "popup.js", "README.md", "web-clip.md"]),
                              ("examples/extensions", ["review.json", "manifest.json", "schema.json"])]:
            (root / folder).mkdir(parents=True)
            for file in files:
                shutil.copyfile(ROOT / folder / file, root / folder / file)
        notices(host, root / "licenses", offline)
        (root / "BUILD.txt").write_text(rust + output("cargo", "-V"), encoding="utf-8", newline="\n")
        if key:
            if release_revision() != revision:
                raise ValueError("Source revision changed during packaging")
            mcp = tomllib.loads((ROOT / "apps/mcp/Cargo.toml").read_text("utf-8"))
            manifest = dict(version=version, target=target, commit=revision,
                            mcp_version=mcp["package"]["version"])
            (root / "CANDIDATE.json").write_text(
                json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
        sums = "".join(f"{sha(p)}  {p.relative_to(root).as_posix()}\n"
                       for p in sorted(root.rglob("*")) if p.is_file())
        (root / "SHA256SUMS").write_text(sums, encoding="utf-8", newline="\n")
        temp = Path(work) / (name + suffix)
        archive(root, temp, windows)
        digest = sha(temp)
        result = dist / (filename(version, key) if key else name + "-" + digest[:16] + suffix)
        if result.exists():
            if sha(result) != digest:
                raise ValueError("Existing archive has a different hash")
        else:
            result.hardlink_to(temp)
        print(result, digest)


if __name__ == "__main__":
    main()
