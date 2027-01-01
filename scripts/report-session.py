"""Verify the repeated P1 route and summarize its own process counters."""
import argparse
import csv
import math
import json
from pathlib import Path
import re
from statistics import median

KEYS = {0:"Ctrl+O", 2:"Ctrl+Enter", 3:"Ctrl+P", 5:"Enter", 6:"Ctrl+E",
        7:"Alt+Left", 9:"Ctrl+Shift+F", 11:"Ctrl+E", 12:"Ctrl+Z", 13:"Ctrl+Y",
        14:"Ctrl+W", 15:"Ctrl+Shift+T", 16:"F2", 17:"Escape", 18:"Ctrl+G",
        19:"Ctrl+W", 20:"Ctrl+Shift+T", 21:"Ctrl+W", 22:"Ctrl+,",
        25:"Ctrl+O", 27:"Ctrl+Enter", 28:"Ctrl+Shift+T"}

def require(ok, message):
    if not ok:
        raise ValueError(message)

def field(rows, column):
    return [r[column] for r in rows]

def percentile(values, p):
    return sorted(values)[math.ceil(p * len(values)) - 1]

def summarize(label, routes, keys):
    cols = list(zip(*routes))
    return [label, len(routes), len(keys), round(sum(cols[2])/1e6, 2),
            round(100*sum(cols[3])/sum(cols[2]), 2),
            round(median(cols[4])/2**20, 2) if cols[4][0] is not None else "",
            round(median(cols[5])/2**20, 2) if cols[5][0] is not None else "",
            median(cols[7]) if cols[7][0] is not None else "", median(field(keys, 2)), median(field(keys, 3)),
            percentile(field(keys, 3), .95), max(field(keys, 3))]

def write_csv(folder, name, columns, rows):
    with (folder / f"session-{name}.csv").open("w", encoding="utf-8", newline="") as out:
        writer = csv.writer(out)
        writer.writerow(columns.split())
        writer.writerows(rows)

def report(log, pairs):
    lines = log.read_text(encoding="utf-8-sig", errors="replace").splitlines()
    def read(marker, size):
        rows = [list(map(int, line.split(",")[1:])) for line in lines if line.startswith(marker+",")]
        require(all(len(r)==size and min(r)>=0 for r in rows), "Bad "+marker)
        return rows
    starts = read("session_start", 3)
    require(len(starts)==1 and starts[0][1]==pairs, "Expected one complete session")
    routes, keys = read("session_route", 8), read("session_key", 4)
    platforms = [s.split(",", 1)[1] for s in lines if s.startswith("session_platform,")]
    require(platforms in ([], ["linux"], ["macos"]), "Unexpected platform markers")
    platform = platforms[0] if platforms else "windows"
    names = dict(KEYS)
    if platforms:
        require(not routes, "Mixed counter formats")
        routes = [r[:4]+[None,None,r[4],None] for r in read("session_unix",5)]
        if platform == "macos":
            names = {k:v.replace("Ctrl+", "Cmd+") for k,v in KEYS.items()}
            names[13] = "Cmd+Shift+Z"
    else:
        require(not read("session_unix",5), "Missing platform marker")
    require(field(routes,0)==list(range(1,2*pairs+1)), "Incomplete route sequence")
    require([line for line in lines if line.startswith("P1 route ")] ==
            [f"P1 route {i%2+1} OK" for i in range(2*pairs)], "Missing route assertions")
    expected = [(i, k) for i in range(1,2*pairs+1) for k in KEYS if i%2 or k!=14]
    require([(r[0],r[1]) for r in keys]==expected, "Missing or reordered frame callback")
    require(all(r[2]<=r[3] for r in keys), "Frame preceded dispatch")
    previous = 0
    for run, elapsed, duration, cpu, working, private, peak, handles in routes:
        require(elapsed-previous>=duration>0 and peak>0 and
                (platforms or (peak>=working>0 and min(private, handles)>0)),
                f"Bad route counters {run}")
        previous = elapsed
    success = "CheKakObs native-ui passed on " if platforms else "test smoke::native_editor ... ok"
    require(any(success in line for line in lines)
            and not any(re.search("panicked at|test result: FAILED|error: test failed", line)
                        for line in lines), "Native test did not finish cleanly")
    print("platform", platform)
    folder=log.parent
    scroll = read("p1_scroll", 2)
    require(len(scroll) <= 1 and all(a <= b for a,b in scroll), "Bad scroll frame")
    if platforms:
        require(scroll, "Missing scroll frame")
    identities = [line.split(",", 1)[1] for line in lines if line.startswith("p1_identity,")]
    require(len(identities) <= 1, "Multiple native binaries in the same log")
    if identities:
        require(scroll, "Missing scroll frame")
        version, target = identities[0].split(",", 1)
        require(target.endswith({"windows":"windows-msvc","linux":"linux-gnu","macos":"apple-darwin"}[platform]),
                "Target and platform disagree")
        copies = [line.removeprefix("P1 copies ") for line in lines if line.startswith("P1 copies ")]
        require(len(copies) <= 1 and all(re.fullmatch("[a-fA-F0-9]{32}", item) for item in copies),
                "Invalid P1 copy identifier")
        report_data = {
            "version": version, "target": target, "platform": platform,
            "routes": len(routes), "key_events": len(keys), "copy_run": copies[0] if copies else None,
            "wall_us": routes[-1][1], "cpu_us": sum(field(routes,3)),
            "peak_process_bytes": max(field(routes,6)),
            "scroll_dispatch_us": scroll[0][0], "scroll_frame_us": scroll[0][1],
            "key_frame_median_us": median(field(keys,3)),
            "key_frame_p95_us": percentile(field(keys,3), .95),
            "scope": "native-route-only",
        }
        (folder / "session.json").write_text(json.dumps(report_data, indent=2), encoding="utf-8")
    write_csv(folder,"routes","run elapsed_us route_us cpu_us working_bytes private_bytes peak_bytes handles",routes)
    write_csv(folder,"keys","run stage dispatch_us frame_us key", [r+[names[r[1]]] for r in keys])
    columns="group runs keys active_s cpu_percent working_MiB private_MiB handles dispatch_median_us frame_median_us frame_p95_us frame_max_us"
    groups=[summarize("all",routes,keys)]
    for block in range(min(6,pairs)):
        start = 2*(block*pairs//min(6,pairs))
        end = 2*((block+1)*pairs//min(6,pairs))
        groups.append(summarize(f"{start+1}-{end}",routes[start:end],[r for r in keys if start<r[0]<=end]))
    write_csv(folder,"summary",columns,groups)
    stages=[]
    for k,label in names.items():
        values = [r[3] for r in keys if r[1]==k]
        stages.append([k,label,len(values),median(values),percentile(values,.95),max(values)])
    write_csv(folder,"stages","stage key count median_us p95_us max_us",stages)
    print("pid",starts[0][0],"wall_s",round(routes[-1][1]/1e6,2),"peak_process_MiB",round(max(field(routes,6))/2**20,2))
    print(columns)
    for group in groups:
        print(*group)
    print("highest_p95",max(stages,key=lambda row:row[4]))

if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("run")
    parser.add_argument("--pairs",type=int,default=72)
    args=parser.parse_args()
    require(re.fullmatch("[0-9a-f]{32}",args.run) and 2<=args.pairs<=240, "Invalid run or pair count")
    report(Path(__file__).resolve().parents[1]/"target"/"checks"/args.run/"native-1.log",args.pairs)
