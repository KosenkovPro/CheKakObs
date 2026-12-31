"""Read the Windows runtime inventory with native MSVC tools."""
import hashlib
import os
from pathlib import Path
import re
import subprocess

from release_set import BINS, check_image


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def windows_dumpbin():
    """Resolve the x64 MSVC tool in Developer PowerShell or on a clean runner."""
    tools = os.environ.get("VCToolsInstallDir")
    if tools:
        candidate = Path(tools) / "bin/Hostx64/x64/dumpbin.exe"
        if candidate.is_file():
            return candidate
    installer = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer"
    locator = installer / "vswhere.exe"
    if locator.is_file():
        found = subprocess.check_output(
            [locator, "-latest", "-products", "*", "-requires",
             "Microsoft.VisualStudio.Component.VC.Tools.x86.x64", "-utf8", "-find",
             r"VC\Tools\MSVC\**\bin\Hostx64\x64\dumpbin.exe"], encoding="utf-8-sig")
        candidates = [Path(line) for line in found.splitlines() if line.strip()]
        if candidates:
            return max(candidates, key=lambda p: tuple(int(n) for n in re.findall(r"\d+", p.parents[3].name)))
    raise ValueError("Missing MSVC x64 dumpbin.exe. Use Developer PowerShell for Visual Studio.")


def check_version_info(path, binary, expected):
    """Read the fixed English Unicode resource as data, without loading the EXE."""
    import ctypes as c
    from ctypes import wintypes as w

    api = c.WinDLL("version.dll", winmode=0x800, use_last_error=True)  # System32 only
    size_of = api.GetFileVersionInfoSizeW
    size_of.argtypes = [w.LPCWSTR, c.POINTER(w.DWORD)]
    size_of.restype = w.DWORD
    read = api.GetFileVersionInfoW
    read.argtypes = [w.LPCWSTR, w.DWORD, w.DWORD, c.c_void_p]
    read.restype = w.BOOL
    query = api.VerQueryValueW
    query.argtypes = [c.c_void_p, w.LPCWSTR, c.POINTER(c.c_void_p), c.POINTER(w.UINT)]
    query.restype = w.BOOL

    name = str(path.resolve(strict=True))
    size = size_of(name, None)
    if not 0 < size <= 1 << 20:
        raise ValueError(f"{path}: missing or oversized version resource")
    data = c.create_string_buffer(size)
    if not read(name, 0, size, data):
        raise c.WinError(c.get_last_error())
    for key, wanted in (("InternalName", binary), ("OriginalFilename", path.name),
                        ("ProductName", "CheKakObs"), ("FileVersion", expected),
                        ("ProductVersion", expected)):
        value, length = c.c_void_p(), w.UINT()
        selector = rf"\StringFileInfo\040904B0\{key}"
        if not query(data, selector, c.byref(value), c.byref(length)) or not value.value:
            raise ValueError(f"{path}: missing {key}")
        offset = value.value - c.addressof(data)
        if offset < 0 or offset + length.value * c.sizeof(c.c_wchar) > size:
            raise ValueError(f"{path}: invalid {key} length")
        actual = c.wstring_at(value.value, length.value).rstrip("\0")
        if actual != wanted:
            raise ValueError(f"{path}: {key} is {actual!r}, expected {wanted!r}")


def inventory(bindir, desktop_version, mcp_version):
    """Record DLL names from the native linker tool without launching the applications."""
    dumpbin = windows_dumpbin()
    records = {}
    for binary in BINS:
        path = bindir / (binary + ".exe")
        with path.open("rb") as stream:
            subsystem = check_image(stream, "windows-x64", path.name)
        check_version_info(path, binary, mcp_version if binary == "chekakobs-mcp" else desktop_version)
        report = subprocess.check_output([dumpbin, "/NOLOGO", "/DEPENDENTS", path],
                                         env={**os.environ, "VSLANG": "1033"})
        names = set()
        for line in report.splitlines():
            name = line.strip().lower()
            if not name.endswith(b".dll"):
                continue
            if not re.fullmatch(rb"[a-z0-9_.+-]+\.dll", name):
                raise ValueError(f"{binary}: unexpected DLL dependency {name!r}")
            names.add(name.decode("ascii"))
        if not names:
            raise ValueError(f"{binary}: no dependencies reported by dumpbin")
        records[binary] = dict(sha256=digest(path), subsystem=subsystem, dependencies=sorted(names))
    return records
