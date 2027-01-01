"""Build a native local candidate. No installation, test execution or publication."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import gzip
import hashlib
import json
import os
from pathlib import Path
import plistlib
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
import zipfile

from release_set import check_installation, require_native, BINS, TARGETS, BUNDLED_NOTICES, check_image, check_notices, filename, mac_requirements, check_windows_paths, check_windows_sizes

ROOT = Path(__file__).resolve().parents[1]
PACKAGES = ["-p", "chekakobs-desktop", "-p", "chekakobs-mcp"]
LOCAL = {"chekakobs-desktop", "chekakobs-mcp", "chekakobs-drop", "vault"}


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
        for relative in BUNDLED_NOTICES.get(folder, {}):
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


def build_native(build, host, offline, mac):
    command = ["cargo", "build", "--release", "--locked", *offline, *PACKAGES,
               "--target", host, "--target-dir", build]
    if not mac:
        subprocess.run(command, cwd=ROOT, check=True)
        return None
    # Cargo reports the active OUT_DIR even when the build script is cached.
    # Never pick an iconset by globbing older builds in the target directory.
    desktop = output("cargo", "pkgid", "--locked", *offline, "-p", "chekakobs-desktop").strip()
    messages = output(*command, "--message-format=json-render-diagnostics")
    dirs = {Path(msg["out_dir"]) for msg in map(json.loads, messages.splitlines())
            if msg.get("reason") == "build-script-executed" and msg["package_id"] == desktop}
    if len(dirs) != 1:
        raise ValueError("Missing or ambiguous desktop build directory for macOS icon")
    return dirs.pop() / "CheKakObs.iconset"


def app_bundle(root, version, iconset, minimum):
    app = root / "CheKakObs.app"
    contents = app / "Contents"
    resources = contents / "Resources"
    resources.mkdir(parents=True)
    subprocess.run(["iconutil", "-c", "icns", "-o", resources / "CheKakObs.icns", iconset], check=True)
    numeric = version.split("+", 1)[0].split("-", 1)[0]
    info = dict(CFBundleName="CheKakObs", CFBundleDisplayName="CheKakObs",
                CFBundleIconFile="CheKakObs.icns", LSMinimumSystemVersion=minimum,
                CFBundleExecutable="CheKakObs", CFBundlePackageType="APPL",
                CFBundleIdentifier="pro.kosenkov.chekakobs",
                CFBundleDocumentTypes=[dict(CFBundleTypeName="Markdown",
                                             CFBundleTypeRole="Editor",
                                             LSHandlerRank="Alternate",
                                             LSItemContentTypes=["net.daringfireball.markdown"]),
                                       dict(CFBundleTypeName="Canvas", CFBundleTypeRole="Editor",
                                            LSHandlerRank="Alternate", LSItemContentTypes=["pro.kosenkov.chekakobs.canvas"]),
                                       dict(CFBundleTypeName="Bases", CFBundleTypeRole="Editor",
                                            LSHandlerRank="Alternate", LSItemContentTypes=["pro.kosenkov.chekakobs.base"]),
                                       dict(CFBundleTypeName="PDF", CFBundleTypeRole="Viewer",
                                            LSHandlerRank="Alternate", LSItemContentTypes=["com.adobe.pdf"]),
                                       dict(CFBundleTypeName="Image", CFBundleTypeRole="Viewer",
                                            LSHandlerRank="Alternate",
                                            LSItemContentTypes=["public.png", "public.jpeg", "com.microsoft.bmp",
                                                                "com.compuserve.gif", "org.webmproject.webp",
                                                                "public.svg-image"]),
                                       dict(CFBundleTypeName="Audio", CFBundleTypeRole="Viewer",
                                            LSHandlerRank="Alternate",
                                            LSItemContentTypes=["public.mp3", "public.mpeg-4-audio",
                                                                "com.microsoft.waveform-audio", "org.xiph.flac",
                                                                "org.xiph.ogg-audio", "org.xiph.opus"]),
                                       dict(CFBundleTypeName="Video", CFBundleTypeRole="Viewer",
                                            LSHandlerRank="Alternate",
                                            LSItemContentTypes=["public.mpeg-4", "com.apple.quicktime-movie",
                                                                "org.matroska.mkv", "org.xiph.ogg-video",
                                                                "org.webmproject.webm", "public.3gpp"])],
                UTImportedTypeDeclarations=[
                    dict(UTTypeIdentifier=f"pro.kosenkov.chekakobs.{ext}", UTTypeConformsTo=[parent],
                         UTTypeDescription=label, UTTypeTagSpecification={"public.filename-extension": [ext]})
                    for ext, parent, label in [("canvas", "public.json", "JSON Canvas"),
                                               ("base", "public.plain-text", "Bases")]]
                + [dict(UTTypeIdentifier="net.daringfireball.markdown",
                        UTTypeConformsTo=["public.plain-text"],
                        UTTypeTagSpecification={"public.filename-extension": ["md"],
                                                "public.mime-type": ["text/markdown"]})]
                + [dict(UTTypeIdentifier=identifier, UTTypeConformsTo=[parent],
                        UTTypeTagSpecification={"public.filename-extension": [ext],
                                                "public.mime-type": mime})
                   for identifier, parent, ext, mime in [
                       ("org.webmproject.webm", "public.audiovisual-content", "webm", ["video/webm", "audio/webm"]),
                       ("org.matroska.mkv", "public.movie", "mkv", ["video/x-matroska"]),
                       ("org.xiph.ogg-video", "public.movie", "ogv", ["video/ogg"]),
                       ("org.xiph.ogg-audio", "public.audio", "ogg", ["audio/ogg"]),
                       ("org.xiph.opus", "public.audio", "opus", ["audio/opus"]),
                       ("org.xiph.flac", "public.audio", "flac", ["audio/flac"]),
                   ]],
                CFBundleURLTypes=[dict(CFBundleURLName="pro.kosenkov.chekakobs",
                                       CFBundleURLSchemes=["chekakobs"], CFBundleTypeRole="Viewer")],
                CFBundleShortVersionString=numeric, CFBundleVersion=numeric,
                CFBundleInfoDictionaryVersion="6.0", NSHighResolutionCapable=True,
                NSMicrophoneUsageDescription="Запись аудио по команде пользователя для вставки в заметку.")
    (contents / "Info.plist").write_bytes(plistlib.dumps(info))
    return contents / "MacOS"


def finish_mac_bundle(root, identity, profile):
    """Keep redistributable notices with the installed app, then seal its resources."""
    app = root / "CheKakObs.app"
    legal = app / "Contents/Resources/Legal"
    legal.mkdir()
    # Keep browser and extension resources after dragging just the .app to Applications.
    for folder in ("apps/clipper", "examples/extensions"):
        shutil.copytree(root / folder, legal.parent / folder)
    shutil.copyfile(root / "LICENSE", legal / "LICENSE")
    shutil.copytree(root / "licenses", legal / "licenses")
    (legal / "docs").mkdir()
    for path in (root / "docs").glob("*LICENSE*"):
        shutil.copyfile(path, legal / "docs" / path.name)
    import mac_signing
    return mac_signing.sign(app, identity, profile)


def windows_requirements(root, bindir, version, mcp_version):
    from windows_runtime import inventory
    records = inventory(bindir, version, mcp_version)
    (root / "windows-runtime.json").write_text(
        json.dumps(records, indent=2) + "\n", encoding="utf-8", newline="\n")


def linux_requirements(root, bindir):
    """Report direct requirements of each shipped ELF without loading it."""
    records = {}
    for binary in BINS:
        path = bindir / binary
        report = subprocess.check_output(
            ["readelf", "--wide", "--program-headers", "--dynamic", "--version-info", path],
            env={**os.environ, "LC_ALL": "C"}, encoding="utf-8", errors="replace")
        loader = re.search(r"Requesting program interpreter: ([^\]]+)\]", report)
        needed = sorted(set(re.findall(r"\(NEEDED\).*?\[([^\]]+)\]", report)))
        if not loader or not needed:
            raise ValueError(f"{binary}: missing ELF interpreter or shared library metadata")
        if any("/" in name for name in needed):
            raise ValueError(f"{binary}: non-portable shared library path in {needed}")
        versions = {tuple(map(int, v.split("."))) for v in
                    re.findall(r"Name: GLIBC_(\d+(?:\.\d+)+)\b", report)}
        records[binary] = dict(sha256=sha(path), interpreter=loader[1], needed=needed,
                               glibc=".".join(map(str, max(versions))) if versions else None)
    (root / "linux-runtime.json").write_text(
        json.dumps(records, indent=2) + "\n", encoding="utf-8", newline="\n")
    return records


def quick_start(root, bindir, version, host, windows, mac, minimum):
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
        "Для запуска графического клиента нужны GTK 3 и WebKitGTK 4.1."
    )
    if windows:
        preview += (" При ошибке кодека WebView2 для локального видео используется "
                    r"FFmpeg с поддержкой fd из системного каталога Program Files\FFmpeg\bin. "
                    "Для явного выбора декодера задайте абсолютные пути CK_FFMPEG и CK_FFPROBE.")
    else:
        preview += (" Для MP4, MOV и 3GP с системными кодеками используется AVFoundation. "
                    "Для остальных контейнеров и кодеков установите FFmpeg с поддержкой fd. " if mac else
                    " Для локального видео необходим FFmpeg с поддержкой протокола fd. ")
        preview += ("Приложение ищет его в /usr/bin, /opt/homebrew/bin и /usr/local/bin. "
                    "Другой абсолютный путь к исполняемому файлу можно задать в CK_FFMPEG.")
    if mac:
        preview += "\n\nМинимальная версия macOS по данным сборки для каждого компонента\n\n"
        preview += "\n".join(f"- {name} — macOS {minimum[name]}" for name in BINS)
    elif windows and host == TARGETS["windows-x64"]:
        windows_requirements(root, bindir, version, mcp_version)
        preview += ("\n\nВ windows-runtime.json для каждой программы указаны подсистема, SHA-256 "
                    "и имена DLL из отчёта MSVC. При ошибке запуска сверяйте имя недостающей "
                    "библиотеки со списком dependencies нужной программы. Системные компоненты, "
                    "загружаемые во время работы, могут отсутствовать в этом списке."
                    "\n\nВ доверенной распакованной папке выполните в 64-разрядном PowerShell"
                    " перед первым запуском или после обновления.\n\n"
                    "~~~powershell\n.\\chekakobs-uri.ps1 -Action Doctor\n~~~\n\n"
                    "Команда сверяет файлы с SHA256SUMS, заголовки x64 и подсистемы трёх программ. "
                    "Поле ProductVersion показывает версию из свойств EXE. Версия MCP независима от версии приложения. "
                    "Она не устанавливает подлинность архива. "
                    "NotFoundInSystem32 показывает зависимости, не найденные в системной папке. "
                    "Контракты API пропускаются. Команда не запускает программы и не меняет реестр."
                    "\n\nДля быстрой сверки после запуска откройте «Настройки → Обновления → "
                    "Файлы установки Windows → Сверить файлы». Приложение сверит девять "
                    "основных файлов, сведения о кандидате при их наличии, перечень и файлы лицензий, "
                    "ресурсы и архитектуру трёх программ. Сверка состава папок выявляет "
                    "посторонние файлы и папки без чтения их содержимого. "
                    "Распаковывайте каждую версию в отдельную пустую папку.")
    elif not windows:
        records = linux_requirements(root, bindir)
        preview += "\n\nВерсии символов glibc, требуемые программами в комплекте\n\n"
        preview += "\n".join(f"- {name} — {record['glibc'] or 'не определено'}"
                             for name, record in records.items())
        preview += ("\n\nПрямые зависимости перечислены в linux-runtime.json. "
                    "Для диагностики в доверенной распакованной сборке выполните "
                    "python3 linux-desktop.py doctor или python3 linux-desktop.py doctor --component mcp. "
                    "Доступны gui, cli и mcp. Команда использует ldd без sudo и не меняет регистрацию.")
    uri_hint = (
        "Перед регистрацией скрипт автоматически проверит комплект и наличие перечисленных системных DLL, "
        "кроме контрактов API. При ошибке проверьте вывод Doctor. Для просмотра текущих привязок откройте "
        "«Настройки → Обновления → Сверить файлы». "
        "Для ярлыка в меню «Пуск» выполните в PowerShell из папки архива после распаковки следующую команду.\n\n"
        "~~~powershell\n.\\chekakobs-uri.ps1 -StartMenu -Action Register\n~~~\n\n"
        "Для добавления приложения в меню «Открыть с помощью» замените -StartMenu на -Documents. "
        "Для регистрации ссылок chekakobs:// запустите сценарий с -Action Register без этих параметров. "
        "Перед переносом папки для каждого выбранного варианта повторите его команду с -Action Unregister. "
        "\n\n### Upgrade · Переход на новую версию Windows\n\n"
        "Распакуйте доверенный ZIP в новую пустую папку. Сохраните прежнюю папку до завершения перехода. "
        "Сначала проверьте новую версию. В 64-разрядном PowerShell из новой папки укажите прежнюю папку приложения. "
        "Для переноса ранее зарегистрированных ссылок chekakobs:// выполните предварительный просмотр.\n\n"
        "~~~powershell\n.\\chekakobs-uri.ps1 -Action Upgrade -PreviousDirectory 'D:\\Apps\\CheKakObs-old' -WhatIf\n~~~\n\n"
        "Для ярлыка добавьте -StartMenu. Для «Открыть с помощью» добавьте -Documents либо -Markdown согласно прежней регистрации. "
        "Каждый вариант запускается отдельно. Проверьте указанные пути и повторите выбранную команду без -WhatIf. "
        "Absent означает, что регистрация отсутствует. Проверьте результат через -Action Status с тем же вариантом "
        "без -PreviousDirectory. Настройки MCP с абсолютным путём обновите отдельно.\n\n"
        "### Rollback · Возврат прежней привязки Windows\n\n"
        "Закройте приложение. Запускайте возврат из той же новой папки, оставив прежний путь. "
        "Сначала проверьте направление переключения.\n\n"
        "~~~powershell\n.\\chekakobs-uri.ps1 -Action Rollback -PreviousDirectory 'D:\\Apps\\CheKakObs-old' -WhatIf\n~~~\n\n"
        "Повторите без -WhatIf для выбранной привязки. Для ярлыка и «Открыть с помощью» используйте тот же "
        "параметр, что при Upgrade. Для старого комплекта без windows-runtime.json доступен только возврат "
        "chekakobs://. Проверьте Status из прежней папки. Профиль и хранилища остаются на месте." if windows else
        "Переносите CheKakObs.app целиком. Внутри пакета находятся утилиты CLI и MCP в Contents/MacOS и лицензии в Contents/Resources/Legal. "
        "Перед загрузкой Web Clipper в браузер скопируйте Contents/Resources/apps/clipper из пакета в отдельную папку пользователя. "
        "Примеры расширений находятся в Contents/Resources/examples/extensions. "
        "Обработчик chekakobs:// объявлен в CheKakObs.app. Для открытия ссылки выберите хранилище в приложении. "
        "После переноса приложения выполняйте приведённые ниже команды из папки, где теперь находится CheKakObs.app." if mac else
        "Для добавления приложения в меню Linux выполните python3 linux-desktop.py install из корня распакованного архива без sudo. "
        "Перед переносом папки выполните python3 linux-desktop.py uninstall. Настройка ссылок chekakobs:// описана в docs/AUTOMATION.md."
    )
    limits = ("Перед переносом данных прочитайте [ограничения Windows](docs/WINDOWS-LIMITATIONS.md)."
              if windows else "")
    guide = f"""# CheKakObs {version}

Сборка {host}. Распакуйте весь архив в новую папку. Для запуска откройте {launch}.
Автосохранение включено. Используйте отдельную папку с тестовыми копиями заметок.
{limits}

## Первое знакомство

1. На стартовом экране нажмите «Создать хранилище…». Если папка уже открыта, используйте меню хранилища.
2. Укажите свободное имя, например «Моя прогулка». Выберите расположение вне папки программы.
3. Отметьте «Добавить учебные материалы» и нажмите «Создать и открыть».
4. Откройте «01 Начало». Перейдите к заметке о прогулке, отметьте задачу и вернитесь к первой заметке.
5. По ссылкам откройте холст «Маршрут» и таблицу «Заметки».

С английским интерфейсом первая заметка называется «01 Start here». Примеры сохраняются на диске как обычные файлы. Без отметки создаётся пустая папка.

## Открытие файлов

Для открытия файла .md, .canvas, .base, .pdf, изображения, аудио или видео через системное меню «Открыть с помощью» выберите папку хранилища, содержащего этот файл. Настройка описана в docs/AUTOMATION.md.
{preview}

{uri_hint}

## Командная строка

Откройте терминал в папке {'с CheKakObs.app' if mac else 'этого файла'}. Версия ckobs в комплекте — {version},
версия сервера MCP — {mcp_version}. Номера версий у них независимы.

~~~{shell}
{prefix}{cli} --version
{prefix}{server} --version
{prefix}{cli} --help
{prefix}{cli} install:check format=text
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

## Управление отдельным окном через MCP

Только для доверенного клиента. При подключении он сможет изменять файлы и настройки,
читать и менять буфер обмена и открывать внешние приложения. Выбранная папка
не ограничивает эти права. Включите подтверждение действий в клиенте.

~~~{shell}
{prefix}{cli} --vault {folder} mcp:config --desktop
~~~

Команда выводит JSON с записью chekakobs-window. Клиент запускает {gui} в отдельном
окне с управлением через stdio. Для доступа только на чтение используйте предыдущую команду без --desktop.

[CheKak Store](https://chekak.store/) · [Установка Web Clipper для Chrome и Edge](apps/clipper/README.md)

[Команды](docs/AUTOMATION.md) · [MCP](docs/MCP.md) · [Действия Windows](docs/WINDOWS-MCP.md) · [Сервер синхронизации](docs/SYNC-SERVER.md) · [Шифрование](docs/SYNC-ENCRYPTION.md) · [Публикация](docs/PUBLISH.md) · [Ограничения](docs/KNOWN-ISSUES.md)
"""
    (root / "START.md").write_text(guide, encoding="utf-8", newline="\n")


def archive(root, dest, windows):
    files = sorted(p for p in root.rglob("*") if p.is_file())
    if windows:
        check_windows_paths(path.relative_to(root.parent).as_posix() for path in files)
        check_windows_sizes((path.relative_to(root).as_posix(), path.stat().st_size) for path in files)
        with zipfile.ZipFile(dest, mode="x", compression=zipfile.ZIP_DEFLATED) as z:
            for path in files:
                info = zipfile.ZipInfo(path.relative_to(root.parent).as_posix())
                info.compress_type = zipfile.ZIP_DEFLATED
                with path.open("rb") as src, z.open(info, "w") as out:
                    shutil.copyfileobj(src, out)
    else:
        with dest.open("xb") as raw, gzip.GzipFile(filename="", fileobj=raw, mode="wb", compresslevel=6, mtime=0) as gz:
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
             "examples/extensions", "scripts/linux-packages.py", "scripts/release_links.py",
             ".github/workflows/native-candidates.yml", "scripts/package-resources.txt", "scripts/local_windows.py", "scripts/windows_runtime.py", "scripts/package-desktop.py", "scripts/release_set.py", "scripts/tls-notices.json", "scripts/mac_signing.py",
             "scripts/chekakobs-uri.ps1", "scripts/linux-desktop.py", "scripts/windows_signing.py",
             "LICENSE", "README.md", "README.ru.md", "docs/upstream", "docs/*LICENSE*",
             "docs/DISTRIBUTION.md", "docs/EXTENSIONS.md", "docs/AUTOMATION.md",
             "docs/MCP.md", "docs/KNOWN-ISSUES.md", "docs/SYNC-SERVER.md", "docs/GIT-SYNC.md", "docs/S3-SYNC.md", "docs/SYNC-ENCRYPTION.md", "docs/PUBLISH.md"]
    paths.extend((ROOT / "scripts/package-resources.txt").read_text("utf-8").splitlines())
    changes = output("git", "status", "--porcelain", "--untracked-files=normal", "--", *paths)
    if changes:
        raise ValueError(f"Uncommitted release inputs. Use local mode for development:\n{changes}")
    return output("git", "rev-parse", "--verify", "HEAD").strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--windows-signer", help="Current user signing certificate thumbprint (40 hex digits)")
    parser.add_argument("--windows-timestamp", help="HTTPS RFC 3161 timestamp service for Windows signing")
    parser.add_argument("--developer-id", help="macOS full Developer ID Application identity. Contacts Apple for timestamps.")
    parser.add_argument("--notary-profile", help="Upload the signed app to Apple using this Keychain profile and staple the ticket")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--local-windows", action="store_true",
                      help="Bind a local Windows x64 ZIP to current working files for regression")
    mode.add_argument("--release-target", choices=TARGETS,
                      help="Prepare one versioned native archive for the selected target")
    mode.add_argument("--notices-only", metavar="TARGET", help="Only collect Cargo notices for this target")
    parser.add_argument("--unpack-local", action="store_true",
                        help="Also stage a fresh Windows app directory and package.json for Win19")
    options = parser.parse_args()
    if options.unpack_local and not options.local_windows:
        parser.error("--unpack-local requires --local-windows")
    win_options = None
    if options.windows_signer is not None or options.windows_timestamp is not None:
        if sys.platform != "win32" or options.notices_only or options.offline:
            parser.error("Authenticode requires online Windows packaging")
        import windows_signing
        win_options = windows_signing.signing_options(options.windows_signer, options.windows_timestamp)
    if options.developer_id is not None or options.notary_profile is not None:
        if sys.platform != "darwin" or options.notices_only or options.offline:
            parser.error("Developer ID requires online macOS packaging")
        if not options.developer_id or options.notary_profile == "":
            parser.error("Supply --developer-id and omit --notary-profile unless using a named profile")
        import mac_signing
        mac_signing.team_id(options.developer_id)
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
    if options.local_windows:
        if require_native(host) != "windows-x64":
            parser.error("--local-windows requires native Windows x64")
        import local_windows
        source = local_windows.fingerprint()
    version = tomllib.loads((ROOT / "apps/desktop/Cargo.toml").read_text("utf-8"))["package"]["version"]
    key = options.release_target
    if key:
        if require_native(host) != key:
            parser.error(f"{key} requires native {TARGETS[key]}, found {host}")
        revision = release_revision()
    windows = sys.platform == "win32"
    mac = sys.platform == "darwin"
    name = f"CheKakObs-v{version}-{key}" if key else f"CheKakObs-{version}-local-{target}"
    suffix = ".zip" if windows else ".tar.gz"
    if key and (dist / filename(version, key)).exists():
        parser.error("Versioned candidate already exists. Preserve it separately before rebuilding.")
    custom_cache = os.environ.get("CK_CANDIDATE_BUILD_DIR")
    build = Path(custom_cache) if custom_cache else ROOT / "target" / "candidate-build"
    if not build.is_absolute():
        parser.error("CK_CANDIDATE_BUILD_DIR must be an absolute path")
    with tempfile.TemporaryDirectory(dir=dist) as work:
        root = Path(work) / name
        # The dependency inventory uses the locked source tree, never the built binaries.
        # Join before signing and keep partial notices outside the candidate.
        legal = Path(work) / "dependency-notices"
        with ThreadPoolExecutor(max_workers=1) as pool:
            inventory = pool.submit(notices, host, legal, offline)
            iconset = build_native(build, host, offline, mac)
            inventory.result()
        minimum = {}
        if mac:
            platform_key = next(k for k, triple in TARGETS.items() if triple == host)
            for binary in BINS:
                with (build / host / "release" / binary).open("rb") as stream:
                    minimum[binary] = mac_requirements(stream, platform_key, binary)
            bindir = app_bundle(root, version, iconset, minimum[BINS[0]])
        else:
            bindir = root if windows else root / "bin"
        bindir.mkdir(parents=True)
        for binary in BINS:
            exe = binary + (".exe" if windows else "")
            shutil.copyfile(build / host / "release" / exe, bindir / exe)
            (bindir / exe).chmod(0o755)
            if key:
                with (bindir / exe).open("rb") as stream:
                    check_image(stream, key, exe)
        if windows:
            # Sign copies before quick_start records the executable hashes.
            signer = windows_signing.sign(bindir, win_options) if win_options else None
            shutil.copyfile(ROOT / "scripts/chekakobs-uri.ps1", root / "chekakobs-uri.ps1")
        elif not mac:
            shutil.copyfile(ROOT / "scripts/linux-desktop.py", root / "linux-desktop.py")
            icon = root / "share/icons/hicolor/scalable/apps/pro.kosenkov.chekakobs.svg"
            icon.parent.mkdir(parents=True)
            shutil.copyfile(ROOT / "apps/desktop/app-icon.svg", icon)
            mime = root / "share/mime/packages/pro.kosenkov.chekakobs.xml"
            mime.parent.mkdir(parents=True)
            shutil.copyfile(ROOT / "apps/desktop/documents.xml", mime)
            desktop = root / "share/applications/pro.kosenkov.chekakobs.desktop"
            desktop.parent.mkdir(parents=True)
            desktop.write_text("[Desktop Entry]\nType=Application\nName=CheKakObs\n"
                               "Exec=CheKakObs --open-item %U\nTryExec=CheKakObs\nTerminal=false\n"
                               "Icon=pro.kosenkov.chekakobs\n"
                               "StartupWMClass=pro.kosenkov.chekakobs\n"
                               "MimeType=x-scheme-handler/chekakobs;text/markdown;application/pdf;application/x-chekakobs-canvas;application/x-chekakobs-base;image/png;image/jpeg;image/bmp;image/gif;image/webp;image/svg+xml;audio/x-wav;audio/mpeg;audio/flac;audio/ogg;audio/opus;audio/x-opus+ogg;audio/mp4;audio/webm;audio/3gpp;video/webm;video/3gpp;video/mp4;video/quicktime;video/x-matroska;video/ogg;\n"
                               "Categories=Office;TextEditor;\n", encoding="utf-8")
        quick_start(root, bindir, version, host, windows, mac, minimum)
        resources = (ROOT / "scripts/package-resources.txt").read_text("utf-8").splitlines()
        missing = {f"docs/{p.name}" for p in (ROOT / "docs").glob("*LICENSE*")} - set(resources)
        if missing:
            raise ValueError(f"Add license documents to package-resources.txt: {sorted(missing)}")
        for file in ["LICENSE", "Cargo.lock", *resources]:
            if not file or any(part in ("", ".", "..") for part in file.split("/")) or ":" in file or "\\" in file:
                raise ValueError(f"Invalid resource path: {file}")
            (root / file).parent.mkdir(exist_ok=True, parents=True)
            shutil.copyfile(ROOT / file, root / file)
        legal.rename(root / "licenses")
        if mac:
            signature = finish_mac_bundle(root, options.developer_id, options.notary_profile)
        build_info = rust + output("cargo", "-V")
        if options.local_windows:
            mcp = tomllib.loads((ROOT / "apps/mcp/Cargo.toml").read_text("utf-8"))
            manifest = dict(version=version, target=target, source_sha256=source,
                            mcp_version=mcp["package"]["version"], windows_signer=signer)
            build_info += "\n" + local_windows.MARKER + json.dumps(manifest, sort_keys=True) + "\n"
        (root / "BUILD.txt").write_text(build_info, encoding="utf-8", newline="\n")
        if key:
            if release_revision() != revision:
                raise ValueError("Source revision changed during packaging")
            mcp = tomllib.loads((ROOT / "apps/mcp/Cargo.toml").read_text("utf-8"))
            manifest = dict(version=version, target=target, commit=revision,
                            mcp_version=mcp["package"]["version"])
            if windows:
                manifest["windows_signer"] = signer
            if mac:
                manifest["macos_minimum"] = minimum
                manifest["macos_signature"] = signature
            (root / "CANDIDATE.json").write_text(
                json.dumps(manifest, indent=2) + "\n", encoding="utf-8", newline="\n")
        sums = "".join(f"{sha(p)}  {p.relative_to(root).as_posix()}\n"
                       for p in sorted(root.rglob("*")) if p.is_file())
        (root / "SHA256SUMS").write_text(sums, encoding="utf-8", newline="\n")
        if key:
            # Exercise the actual staged CLI against the signed bundle or
            # finalized Linux tree. Leave the JSON in the job log on failure.
            inspection = subprocess.run(
                [bindir / ("ckobs.exe" if windows else "ckobs"), "install:check", "format=json"],
                cwd=ROOT, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                timeout=180, encoding="utf-8", check=False)
            print(inspection.stdout, flush=True)
            inspection.check_returncode()
            report = json.loads(inspection.stdout)
            members = [p.relative_to(root).as_posix() for p in root.rglob("*") if p.is_file()]
            check_installation(report, key, version, members)
        temp = Path(work) / (name + suffix)
        archive(root, temp, windows)
        if options.local_windows:
            from release_set import inspect
            verified = {} if options.unpack_local else None
            identity = inspect(temp, "windows-x64", version, local_source=source, verified_files=verified)
            if identity != (source, sha(ROOT / "Cargo.lock"), manifest["mcp_version"]) or local_windows.fingerprint() != source:
                raise ValueError("Local Windows inputs changed during packaging")
        digest = sha(temp)
        result = dist / (filename(version, key) if key else name + "-" + digest[:16] + suffix)
        if result.exists():
            if sha(result) != digest:
                raise ValueError("Existing archive has a different hash")
        else:
            result.hardlink_to(temp)
        if options.unpack_local:
            receipt = local_windows.unpack_candidate(Path(work), result, digest, source, name, verified)
            print("Windows package receipt:", receipt)
        print(result, digest)


if __name__ == "__main__":
    main()
