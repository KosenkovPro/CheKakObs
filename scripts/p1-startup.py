"""Final P1 measurement on a native desktop. Only an isolated synthetic vault."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import statistics
import subprocess
import tempfile
import time
import uuid


def digest(path):
    with path.open("rb") as stream:
        result = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            result.update(block)
        return result.hexdigest()


def snapshot(folder):
    result = {}
    for item in folder.iterdir():
        if item.is_symlink() or not item.is_file():
            raise RuntimeError("Unexpected vault entry")
        result[item.name] = digest(item)
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("--cache", choices=["os-managed", "fresh-boot"], default="os-managed")
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    artifact = digest(binary)
    run = uuid.uuid4().hex
    output = Path(__file__).resolve().parents[1] / "target" / "checks" / run
    output.mkdir(parents=True)
    root = Path(tempfile.gettempdir()).resolve() / ("ck-p1-" + run)
    root.mkdir(mode=0o700)
    notes = root / "notes"
    notes.mkdir()
    print("P1", output, "fixture", root, flush=True)
    for i in range(100):
        body = f"# Заметка {i}\n\n" + "Текст с [[Note000]] и #тег для проверки запуска.\n" * 120
        (notes / f"Note{i:03}.md").write_bytes(body.encode())
    expected = snapshot(notes)
    data = dict(system=platform.platform(), machine=platform.machine(),
                sha256=artifact, cache=args.cache, samples=[])
    if hasattr(platform, "freedesktop_os_release") and platform.system() == "Linux":
        data["distribution"] = platform.freedesktop_os_release().get("PRETTY_NAME")
    for pair in range(1, 2 if args.cache == "fresh-boot" else 6):
        profile = root / "profiles" / str(pair)
        profile.mkdir(parents=True)
        for phase in ("first", "repeat"):
            work = root / "runs" / f"{pair}-{phase}"
            (work / "target").mkdir(parents=True)
            if snapshot(notes) != expected or digest(binary) != artifact:
                raise RuntimeError("Fixture or binary changed before launch")
            env = {k:v for k,v in os.environ.items() if not k.startswith("CK_")}
            env.update(CK_BENCH="1", CK_SECOND="1", LOCALAPPDATA=str(profile), CK_P1_FRAME=run)
            start = time.perf_counter_ns()
            with subprocess.Popen([str(binary), str(notes)], cwd=work, env=env) as child:
                try:
                    marker = work / "target" / f"ready-{child.pid}"
                    while not marker.is_file():
                        if child.poll() is not None:
                            if marker.is_file():
                                break
                            raise RuntimeError("No second-screen frame marker")
                        if time.perf_counter_ns() - start > 30_000_000_000:
                            raise TimeoutError("Frame timeout")
                        time.sleep(.001)
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    if child.wait(timeout=15):
                        raise RuntimeError("Unclean exit")
                finally:
                    if child.poll() is None:
                        child.kill()
            if snapshot(notes) != expected or digest(binary) != artifact:
                raise RuntimeError("Fixture or binary changed during launch")
            data["samples"].append(dict(pair=pair, phase=phase, frame_ms=elapsed))
            (output / "startup.json").write_text(json.dumps(data, indent=2), encoding="utf-8")
    for phase in ("first", "repeat"):
        print(phase, statistics.median(s["frame_ms"] for s in data["samples"] if s["phase"] == phase))


if __name__ == "__main__":
    main()
