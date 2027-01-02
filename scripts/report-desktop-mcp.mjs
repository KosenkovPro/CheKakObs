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
let candidate, operations;
for (const file of files) {
  let header;
  const log = await readFile(file, "utf8");
  let found = false;
  for (const line of log.split(/\r?\n/)) {
    if (line.startsWith("SDK candidate ")) {
      assert(!header && !found, "Unexpected candidate header in " + file);
      header = JSON.parse(line.slice("SDK candidate ".length));
      assert.match(header.sha256, /^[a-f0-9]{64}$/);
      assert(header.platform && header.arch && header.tools.length);
      assert.equal(new Set(header.tools).size, header.tools.length);
      continue;
    }
    if (line.startsWith("SDK operations ")) {
      assert(header && !found, "Unexpected operations in " + file);
      const catalog = JSON.parse(line.slice("SDK operations ".length));
      assert.equal(catalog.sha256, header.sha256);
      for (const [name, choices] of Object.entries(catalog.operations)) {
        assert(header.tools.includes(name));
        assert(
          Array.isArray(choices) &&
            choices.length &&
            choices.every((x) => typeof x === "string" && x.length),
        );
        assert.equal(choices.length, new Set(choices).size);
      }
      operations ??= catalog.operations;
      assert.deepEqual(catalog.operations, operations, "Mixed SDK operations");
      continue;
    }
    if (!line.startsWith("SDK actions ")) continue;
    if (scenarios.size === 0) candidate = header;
    assert.deepEqual(header, candidate, "Mixed SDK candidates");
    found = true;
    const record = JSON.parse(line.slice("SDK actions ".length));
    assert.equal(record.sha256, header?.sha256, "Mismatched SDK binary");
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
const names = (labels) =>
  new Set([...labels].map((label) => label.split(".")[0]));
const successful = names(passed);
const onlyRefused = [...names(refused)].filter((name) => !successful.has(name));
const missing = candidate?.tools.filter((name) => !successful.has(name));
if (candidate) {
  for (const name of [...successful, ...onlyRefused])
    assert(candidate.tools.includes(name), "Unknown tool " + name);
}
// An enum value is a narrower unit than a tool. Never count the default
// call or a refusal as execution of a named operation.
function operationCoverage(catalog) {
  let total = 0,
    success = 0,
    refusedOnly = 0;
  const gaps = {};
  for (const [name, options] of Object.entries(catalog)) {
    total += options.length;
    const missing = [];
    for (const option of options) {
      const label = name + "." + option;
      if (passed.has(label)) success++;
      else {
        if (refused.has(label)) refusedOnly++;
        missing.push(option);
      }
    }
    if (missing.length) gaps[name] = missing;
  }
  return {
    total,
    success,
    refusedOnly,
    untested: total - success - refusedOnly,
    withoutSuccessfulCall: gaps,
  };
}
const remaining = [...ids].filter((id) => !commands.has(id));
console.log(
  JSON.stringify(
    {
      platform: candidate?.platform,
      arch: candidate?.arch,
      sha256: candidate?.sha256,
      catalogToolCount: candidate?.tools.length,
      withoutSuccessfulCallCount: missing?.length,
      withoutSuccessfulCall: missing,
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
      enumeratedOperations: operations && operationCoverage(operations),
      remaining,
    },
    null,
    2,
  ),
);
