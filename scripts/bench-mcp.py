"""Measure stdio responses on the project's synthetic Rust lab fixtures only."""
import json
import os
from pathlib import Path
import subprocess
from time import perf_counter

base = Path(__file__).resolve().parents[1]
exe = base / "target/release" / ("chekakobs-mcp.exe" if os.name == "nt" else "chekakobs-mcp")
meta = {
    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
    "io.modelcontextprotocol/clientInfo": {"name": "ckobs-bench", "version": "1"},
    "io.modelcontextprotocol/clientCapabilities": {},
}


def measure(process, number, name, args):
    request = {"jsonrpc": "2.0", "id": number, "method": "tools/call",
               "params": {"_meta": meta, "name": name, "arguments": args}}
    data = (json.dumps(request) + "\n").encode()
    start = perf_counter()
    process.stdin.write(data)
    process.stdin.flush()
    reply = process.stdout.readline()
    elapsed = (perf_counter() - start) * 1000
    response = json.loads(reply)
    assert response["id"] == number and response["result"]["isError"] is False
    print(f"{size},{name},{elapsed:.2f}", flush=True)
    return response["result"]["structuredContent"]


print("notes,operation,ms")
for size in (100, 10000, 100000):
    folder = base / "fixtures/generated" / str(size)
    assert folder.is_dir() and folder.resolve() == folder
    with subprocess.Popen([exe, "--vault", folder], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        first = measure(proc, 1, "list_notes", {"limit": 1})
        path = "Book000/Page000000.md"
        assert first["paths"] == [path]
        assert "маяк" in measure(proc, 2, "read_note", {"path": path})["text"]
        results = measure(proc, 3, "search_notes", {"query": "маяк"})
        assert results["files"] == 1 and results["groups"][0]["path"] == path
        assert measure(proc, 4, "search_notes", {"query": "маяк"}) == results
        assert measure(proc, 5, "search_notes", {"query": "маяки"})["files"] == 0
    assert proc.returncode == 0
