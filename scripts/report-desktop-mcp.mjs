// Pass only logs for the same binary and platform. Never scan unrelated test directories.
import { readFile } from "node:fs/promises";
import assert from "node:assert/strict";
const files = process.argv.slice(2);
assert(files.length, "Pass SDK test logs from one candidate");
const catalog = await readFile(
  new URL("../apps/desktop/src/command_catalog.rs", import.meta.url),
  "utf8",
);
const body = catalog.match(/^catalog!\s*\{([\s\S]*?)^\}/m)?.[1];
assert(body, "Command catalog missing");
const ids = new Set();
for (const line of body.trim().split(/\r?\n/)) {
  if (!line.trim() || line.trim().startsWith("//")) continue;
  const id = line.match(/^\s*"([^"]+)",/)?.[1];
  assert(id && !ids.has(id), "Unexpected command catalog row: " + line);
  ids.add(id);
}
const scenarios = new Map(),
  commands = new Set(),
  passed = new Set(),
  refused = new Set();
for (const file of files) {
  const log = await readFile(file, "utf8");
  let found = false;
  for (const line of log.split(/\r?\n/)) {
    if (!line.startsWith("SDK actions ")) continue;
    found = true;
    const record = JSON.parse(line.slice("SDK actions ".length));
    assert(
      !scenarios.has(record.scenario),
      "Duplicate scenario " + record.scenario,
    );
    scenarios.set(record.scenario, record.commands.length);
    for (const id of record.commands) {
      assert(ids.has(id), "Unknown command " + id);
      commands.add(id);
    }
    for (const op of record.passed) passed.add(op);
    for (const op of record.refused) refused.add(op);
  }
  assert(found, "No completed scenarios in " + file);
}
// An operation label is either a tool name or tool.operation. Count the
// receiving tool once, even when it supports many different operations.
const names = (labels) => new Set([...labels].map((label) => label.split(".")[0]));
const successful = names(passed);
const onlyRefused = [...names(refused)].filter((name) => !successful.has(name));
const remaining = [...ids].filter((id) => !commands.has(id));
console.log(
  JSON.stringify(
    {
      scenarioCount: scenarios.size,
      commandsByScenario: Object.fromEntries(scenarios),
      catalogSize: ids.size,
      distinctCommands: commands.size,
      withoutDirectCommandEvidence: remaining.length,
      successfulToolOperations: passed.size,
      distinctSuccessfulTools: successful.size,
      successfulTools: [...successful].sort(),
      toolsWithOnlyRefusals: onlyRefused.sort(),
      expectedRefusalOperations: refused.size,
      remaining,
    },
    null,
    2,
  ),
);
