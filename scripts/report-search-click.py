"""Verify GPUI search click measurements from a completed local test series."""
import argparse
from pathlib import Path
import re
from statistics import median

CASES = (
    ("1 MiB repeated", True, True),
    ("8 MiB repeated", True, True),
    ("8 MiB repeated", False, True),
    ("8 MiB repeated", False, False),
    ("8 MiB repeated", True, False),
    ("8 MiB Cyrillic", True, True),
    ("8 MiB Cyrillic", False, True),
    ("8 MiB RU prose", True, True),
    ("8 MiB RU prose", False, True),
    ("8 MiB RU+EN   ", True, True),
    ("8 MiB RU+EN   ", False, True),
)
MARKERS = (
    "Deferred search cancellation query, tab, composition, selection and vault OK",
    "Deferred search superseded by second hit, destination edit and window transfer OK",
    "Wrap geometry exact UTF-8 visual row offsets, 3 sizes and 9 widths OK",
    "test smoke::native_editor ... ok",
)
CLICK = re.compile(
    r"search_click_us,(\d+),(\d+),(\d+),(\d+),(\d+),wrap=(true|false),live=(true|false),"
    r"case=(\d+),render_us=\[(\d+), (\d+), (\d+)\]"
)


EDIT = re.compile(
    r"^Live soft break edit OK, bytes=(\d+), wide=(\d+), narrow=(\d+), scale=(\d+(?:\.\d+)?), "
    r"undo redo, reversed selection, callout, table, footnote, YAML and BOM CRLF$", re.M
)


def check_edits(path, text):
    marker = "Wrap incremental edits at visual boundaries and inverse edits OK"
    matches = EDIT.findall(text)
    if text.splitlines().count(marker) != 1 or len(matches) != 1:
        raise ValueError(f"{path}: missing or duplicate edit results")
    size, wide, narrow, scale = matches[0]
    if int(size) <= 65536 or not 4 <= int(wide) < int(narrow) or float(scale) <= 0:
        raise ValueError(f"{path}: inconsistent editor geometry")
    return f"{path.name}: {size} bytes, {wide} -> {narrow} rows, scale {scale}"


def read_run(path, full, edits=False, cases=CASES, exact=False):
    text = path.read_text(encoding="utf-8-sig")
    required = MARKERS + (("Native editor completed at tick ",) if full else ())
    for marker in required:
        if marker not in text:
            raise ValueError(f"{path}: missing {marker}")
    if "panicked at" in text or "test result: FAILED" in text:
        raise ValueError(f"{path}: test failure")
    clicks = [line for line in text.splitlines() if line.startswith("search_click_us,")]
    layouts = re.findall(r"^search_layout,(\d+),.*?,rows=(\d+)$", text, re.M)
    if len(clicks) != len(cases) or len(layouts) != len(cases):
        raise ValueError(f"{path}: incomplete or duplicate samples")
    result = []
    for case, (line, layout, (_, wrap, live)) in enumerate(zip(clicks, layouts, cases)):
        match = CLICK.fullmatch(line)
        if not match:
            raise ValueError(f"{path}: malformed {line}")
        row, queue, ready, applied, paint = map(int, match.groups()[:5])
        render, built, projected = map(int, match.groups()[8:])
        index, count = map(int, layout)
        if match.groups()[5:8] != (
            str(wrap).lower(), str(live).lower(), str(case)
        ):
            raise ValueError(f"{path}: unexpected settings or order in case {case}")
        expected = (8192, 65536, 65536, 65536, 65536, 65536, 65536, 52183, 52183, 47192, 47192)
        if row != expected[case] or index != case:
            raise ValueError(f"{path}: wrong document or layout in case {case}")
        if count < row + 1 or (not wrap and count != row + 1) or (case >= 7 and wrap and count <= row + 1):
            raise ValueError(f"{path}: inconsistent visual row count in case {case}")
        if not 0 < queue <= ready <= applied <= render <= built <= projected <= paint:
            raise ValueError(f"{path}: invalid timing in case {case}")
        result.append((paint, paint - queue, paint - applied, count))
    if exact:
        matches = re.findall(r"^Exact paragraph wrap OK case=(\d+) rows=(\d+) bytes=(\d+)$", text, re.M)
        if matches != [(str(i), str(result[i][-1]), "8388622") for i in (7, 9)]:
            raise ValueError(f"{path}: exact reference and live viewport disagree")
        print(f"{path.name}: both full paragraph maps agree with native reference")
    if edits:
        print(check_edits(path, text))
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("series")
    parser.add_argument("--runs", type=int, default=3, help="0 for CK_HIT_BENCH only")
    parser.add_argument("--check-edits", action="store_true", help="Require incremental and Live Preview edit checks")
    parser.add_argument("--exact", action="store_true", help="Require full paragraph offset checks with CK_WRAP_EXACT=1")
    parser.add_argument("--legacy", action="store_true", help="Read archived seven-case runs without paragraph samples")
    args = parser.parse_args()
    if args.exact and (args.legacy or args.runs):
        parser.error("--exact requires --runs 0 and all eleven cases")
    cases = CASES[:7] if args.legacy else CASES
    if not re.fullmatch("[0-9a-f]{32}", args.series) or args.runs < 0:
        parser.error("Expected a 32-digit lowercase hex ID and a non-negative run count")
    root = Path(__file__).resolve().parents[1] / "target" / "checks" / args.series
    names = [f"native-{i + 1}.log" for i in range(args.runs)] or ["hit.log"]
    runs = [read_run(root / name, args.runs != 0, args.check_edits, cases, args.exact) for name in names]
    print(f"Runs: {len(runs)}. Median milliseconds and range of visual row counts.")
    print("case  document        wrap  live    click   queued  applied   rows")
    for case, (label, wrap, live) in enumerate(cases):
        *times, rows = zip(*(run[case] for run in runs))
        ms = " ".join(f"{median(column) / 1000:8.3f}" for column in times)
        print(f"{case:4}  {label}  {str(wrap):5} {str(live):5} {ms}  {min(rows)}..{max(rows)}")


if __name__ == "__main__":
    main()
