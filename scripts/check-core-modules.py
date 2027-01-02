"""Cross-check the P3 inventory against GPUI settings and command IDs."""
import argparse
from pathlib import Path
import re

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("run", nargs="?", help="ID of a complete three-run Windows check")
args = parser.parse_args()
root = Path(__file__).resolve().parents[1]
src = root / "apps/desktop/src"
inventory = (root / "docs/CORE-PLUGINS.md").read_text(encoding="utf-8")
rows = [line.split("|") for line in inventory.splitlines() if re.match(r"^\|\d+\|", line)]
if [r[1] for r in rows] != [f"{i:02}" for i in range(1, 30)]:
    raise SystemExit("Expected the 29 ordered baseline modules")

settings = (src / "settings.rs").read_text(encoding="utf-8")
hotkeys = (src / "command_catalog.rs").read_text(encoding="utf-8")
smoke = (src / "smoke/core_modules.rs").read_text(encoding="utf-8")
if "super::module_profile::round_trip(" not in smoke:
    raise SystemExit("Native scenario no longer exercises module profile settings")
smoke = (src / "smoke/module_profile.rs").read_text(encoding="utf-8").split("fn round_trip(", 1)[1]
controls = re.findall(r"on\(p\.([\w.]+)\)\.into\(\),\s*Some\((\w+)\)", settings)
commands = set(re.findall(r'^\s*"([\w-]+)"\s*,', hotkeys, re.M))
seen = set()
for _, number, name, toggle, example, *_ in rows:
    if example != "—" and example.strip("`") not in commands:
        raise SystemExit(f"{number} {name}: unknown command {example}")
    if toggle == "—":
        raise SystemExit(f"{number} {name}: switch missing")
    field = toggle.strip("`")
    matches = [action for key, action in controls if key == field]
    if len(matches) != 1 or field in seen:
        raise SystemExit(f"{number} {name}: missing or duplicate control {field}")
    seen.add(field)
    action = matches[0]
    if not re.search(rf"\b{action}\s*=>\s*p\.{re.escape(field)}\s*=\s*!p\.{re.escape(field)}\b", settings):
        raise SystemExit(f"{number} {name}: check handler for {action}")
    if not re.search(rf"\b{action}\b", smoke):
        raise SystemExit(f"{number} {name}: missing native scenario for {action}")
clicks = (src / "smoke/module_clicks.rs").read_text(encoding="utf-8")
targets = re.findall(r'^\s*\("([^"]+)", "/([\w/]+)"\),', clicks, re.M)
if len(targets) != 29 or {key.replace("/", ".") for _, key in targets} != seen:
    raise SystemExit("Click targets must cover each module exactly once")
for title, key in targets:
    field = re.escape(key.replace("/", "."))
    heading = rf'lang\.text\(\s*"{re.escape(title)}",\s*"[^"]+",?\s*\)'
    if not re.search(rf'6,\s*{heading},\s*(?:(?!\bon\(p\.|\n\s*\),\s*\n\s*\().)+?,\s*on\(p\.{field}\)', settings, re.S):
        raise SystemExit(f"Wrong settings title or field for {title}")
print(f"{len(rows)} modules, {len(seen)} controls, {len(targets)} click targets")

if args.run:
    if not re.fullmatch(r"[a-f0-9]{32}", args.run):
        parser.error("Expected a check ID")
    run_dir = root / "target/checks" / args.run
    vault = (run_dir / "vault.log").read_text(encoding="utf-8-sig")
    if "canvas_jump_uses_current_geometry_and_rejects_replaced_targets ... ok" not in vault:
        raise SystemExit("Missing core test for Canvas search navigation")
    for n in range(1, 4):
        path = run_dir / f"native-{n}.log"
        log = path.read_text(encoding="utf-8-sig")
        markers = [
            "PDF preview cancelled after worker spawn OK",
            "Stale Canvas hit rejected before navigation, phase 337",
            "Stale Canvas hit rejected before navigation, phase 339",
            "Core modules: 29 settings",
        ]
        for flag in ("false", "true"):
            markers.extend([
                f"Module switches: 29 clicks OK compact={flag}, checked={flag}, editor focus, unchanged vault",
                f"Module restart: 29 settings and 12 commands OK enabled={flag}",
            ])
        markers.extend([
            "Module keyboard: 29 visible, Tab, Shift-Tab, Space, Enter, Ctrl-F, Cyrillic, editor focus OK",
            "Module restart: 29 settings and 12 commands OK enabled=mixed",
            "Canvas click OK embedded=false stale=true",
            "Canvas click OK embedded=false stale=false",
            "Canvas click OK embedded=true stale=true",
            "Canvas click OK embedded=true stale=false",
            *(f"Canvas click OK embedded=true stale={stale} source={source}"
              for source in (2, 3, 4) for stale in ("true", "false")),
            "Canvas background query replacement and group switch OK",
            "Canvas 8 MiB centered edge click_to_paint_us=",
            "Canvas 8 MiB direct dispatch_us=",
            "Canvas 8 MiB direct paint_us=",
            "Canvas direct close, vault swap, restored split, branch and repair OK",
            "Canvas Markdown task, code, wiki and relative note link clicks, file fallback and bytes OK",
            "Canvas local image embeds, one decoded SVG, two clicks and bytes OK",
            "Bases rename three groups, sort, scroll and session restore OK",
            "Bases rename review, cancellation, stale revision, BOM CRLF and extra fields OK",
            "Bases previous name reviewed and restored across groups OK",
            "Bases dependent link scan, source bytes and named view navigation OK",
            "Canvas file card opens named Base view without rewriting JSON OK",
            "Bases named view with unsupported fields retains source OK",
            "Canvas edit cancel, back, review, conflict, exact bytes and split reload OK",
            "Canvas drag, cancel, resize, camera, shift pan and split bytes OK",
            "Canvas nested group drag, partial overlap, label insert and exact bytes OK",
            "Canvas edge line and label hits, insert, rename and exact bytes OK",
            "Canvas wire cancel, create, select, redirect and preserve label OK",
            "Canvas history select, back, conflict, restore oldest and undo exact bytes OK",
            "Canvas history 13 versions, UTF-8 comparison pages and close without writes OK",
            "Canvas remove preview cancel, edge delete, cascade, add and remove file card without touching file OK",
            "Canvas new command and first text card OK",
            "Canvas palette, custom line color, arrows and reset OK",
            "Canvas coincident edge Alt cycle and targeted removal OK",
            "Canvas background image choice, stale preview, repeat, ratio and exact reset OK",
            "Inline Bases named list, table, cards, host formula, external refresh, source fallback and row navigation OK",
            "Bases new and insert commands, conflict, selection, BOM CRLF and undo OK",
            "Bases live rows, filter entry and exit, sort, page clamp, embedded file and tag block OK",
            "Bases embedded selection survives tree additions and removals OK",
            "Live Bases views and source roundtrip OK",
            "Live Bases edit, scroll, reading mode and target replacement OK",
            "Live Bases detached and embedded row refresh OK",
            "Document backlinks reader, editor, filter, stale click and settings OK",
            "Linked backlinks switch, restore, click, rename, close and module OK",
            "Live tags Unicode, search, Ctrl, selection, exclusions, source and modules OK",
            "Live group tags, branch Ctrl, stale mirror, task, link, focus and popout OK",
            "Markdown preview stale target rejected and draft read without saving OK",
            "Markdown preview heading, task, alias, code, callout and BOM CRLF OK",
            "Group preview secondary, branch, rapid change, Ctrl release, window bounds and close OK",
            "Image preview tree, PNG, SVG, links, malformed, Ctrl and four corners OK",
            "PDF preview tree, page links, invalid page, missing, corrupt, cancellation and bytes OK",
            "Native editor completed",
            "test smoke::native_editor ... ok",
        ])
        previous = -1
        for marker in markers:
            position = log.find(marker, previous + 1)
            if position == -1 or "panicked at" in log or "test result: FAILED" in log:
                raise SystemExit(f"{path.name}: incomplete or failed check ({marker})")
            previous = position
        print(f"{path.name}: 58 clicks, 29 keyboard targets and three startup checks and Canvas navigation OK")
