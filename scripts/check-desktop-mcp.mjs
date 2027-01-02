// Run from the repository root with the same TypeScript SDK as check-mcp.mjs.
// Every scenario launches its own isolated synthetic vault. Never supply a vault path.
import { createRequire } from "node:module";
const require = createRequire(
  new URL("../target/mcp-sdk/package.json", import.meta.url),
);
const { Client } = require("@modelcontextprotocol/sdk/client/index.js");
const {
  StdioClientTransport,
} = require("@modelcontextprotocol/sdk/client/stdio.js");
import { mkdir, mkdtemp, writeFile, readFile } from "node:fs/promises";
import { resolve, join } from "node:path";
import assert from "node:assert/strict";
import { setTimeout as delay } from "node:timers/promises";
const cases = ["commands", "vault", "pair", "publish", "editor", "format"];
const first = process.argv[2] || cases[0];
assert(
  cases.includes(first),
  "Specify the first scenario: " + cases.join(", "),
);
await mkdir(resolve("target/checks"), { recursive: true });
for (const scenario of cases.slice(cases.indexOf(first))) {
  console.log("Checking", scenario);
  const base = await mkdtemp(resolve("target/checks/interop-")),
    root = join(base, "Синтетика"),
    profile = join(base, "profile");
  await mkdir(root);
  await mkdir(profile);
  // BLAKE3("recent-vaults") identifies the isolated local preference file.
  const recents = join(profile, "CheKakObs", "appearance",
    "bdf99415c75d1dcc1755c4a349be1e7aafa1222a1c24bed9aa314539fa87cf8b");
  const history = join(recents, "settings.json");
  const other = join(base, "Второе");
  if (scenario === "vault") {
    await mkdir(other);
    await mkdir(recents, {recursive:true});
    await writeFile(history, JSON.stringify([root,other]));
  }
  const path = "План.md",
    text =
      "\uFEFF---\r\nid: 007\r\n---\r\n# План\r\n- [ ] Проверить #работа/тест";
  await writeFile(join(root, path), text);
  const client = new Client({ name: "desktop-interop", version: "1.0" });
  const installed = process.env.CK_TEST_CANDIDATE;
  const bin = installed
    ? resolve(installed, process.platform === "darwin" ? "CheKakObs.app/Contents/MacOS"
        : process.platform === "win32" ? "." : "bin")
    : resolve("target/release");
  const command = join(bin, process.platform === "win32" ? "CheKakObs.exe" : "CheKakObs");
  const transport = new StdioClientTransport({
    command,
    args: ["--mcp-stdio", "--vault", root],
    env: {
      LOCALAPPDATA: profile,
      APPDATA: profile,
      XDG_CONFIG_HOME: profile,
      XDG_STATE_HOME: profile,
      HOME: profile,
      CK_SECOND: "1",
      ...Object.fromEntries(
        ["DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XAUTHORITY"]
          .filter((k) => process.env[k])
          .map((k) => [k, process.env[k]]),
      ),
    },
    stderr: "inherit",
  });
  const call = async (name, args = {}, fail = false) => {
    const v = await client.callTool({ name, arguments: args });
    if (fail) {
      assert.equal(v.isError, true, "expected refusal " + name);
      return;
    }
    assert(!v.isError, name + " " + JSON.stringify(v.content).slice(0, 320));
    assert.deepEqual(JSON.parse(v.content[0].text), v.structuredContent);
    return v.structuredContent;
  };
  const execute = (id) => call("desktop_execute", { id });
  async function menu() {
    let offset = 0,
      ids = new Set();
    for (;;) {
      const p = await call("desktop_commands", { offset, limit: 25 });
      for (const { id } of p.commands) {
        assert(!ids.has(id));
        ids.add(id);
      }
      if (p.nextOffset == null) {
        assert.equal(ids.size, p.total);
        break;
      }
      assert(p.nextOffset > offset);
      offset = p.nextOffset;
    }
    console.log("listed", ids.size);
    return ids;
  }
  try {
    await client.connect(transport);
    const tools = (await client.listTools()).tools;
    console.log("tools", tools.length);
    assert.equal(new Set(tools.map((t) => t.name)).size, tools.length);
    for (const name of [
      "desktop_pair_control",
      "desktop_publish_control",
      "desktop_new_vault_control",
    ]) {
      const t = tools.find((t) => t.name === name);
      assert(t && !t.annotations.readOnlyHint && t.annotations.destructiveHint);
      assert(
        !["password", "address", "key", "url"].some(
          (k) => k in t.inputSchema.properties,
        ),
      );
    }
    if (scenario === "editor" || scenario === "format") {
      await call("desktop_open", { path });
      const stable = async (expected) => {
        for (let i = 0; i < 80; i++) {
          await delay(150);
          const editor = await call("desktop_editor");
          assert.equal(editor.path, path);
          assert.equal(editor.conflict, false);
          if (!editor.saving && !editor.dirty && editor.text === expected) {
            assert.equal(await readFile(join(root, path), "utf8"),
              "\uFEFF" + expected.replaceAll("\n", "\r\n"));
            return editor;
          }
        }
        assert.fail("Editor and disk did not converge");
      };
      const original = text.slice(1).replaceAll("\r\n", "\n");
      const next = original.replace("Проверить", "Готово 🧭");
      const offset = original.indexOf("Проверить");
      if (scenario === "format") {
        for (const [id, replacement] of [
          ["bold", "**Проверить**"],
          ["italic", "*Проверить*"],
          ["strike", "~~Проверить~~"],
          ["highlight", "==Проверить=="],
          ["inline-code", "`Проверить`"],
          ["case-upper", "ПРОВЕРИТЬ"],
          ["case-lower", "проверить"],
          ["case-invert", "пРОВЕРИТЬ"],
        ]) {
          console.log("checking", id);
          const editor = await stable(original);
          await call("desktop_select", {
            token: editor.token, anchor: offset, head: offset + "Проверить".length,
          });
          const { token } = await call("desktop_editor");
          await call("desktop_editor_command", { token, id });
          const changed = await stable(original.replace("Проверить", replacement));
          await call("desktop_undo", { token: changed.token });
          await stable(original);
        }
        console.log("Formatting and undo on disk OK");
        continue;
      }
      const begin = await stable(original);
      await call("desktop_select", {
        token: begin.token, anchor: offset, head: offset + "Проверить".length,
      });
      const selected = await call("desktop_editor");
      const edit = { token: selected.token, offset,
        before: "Проверить", after: "Готово 🧭" };
      await call("desktop_edit", edit);
      let current = await stable(next);
      await call("desktop_edit", edit, true);
      await call("desktop_undo", { token: current.token });
      current = await stable(original);
      await call("desktop_redo", { token: current.token });
      current = await stable(next);
      await call("desktop_undo", { token: current.token });
      await stable(original);
      console.log("Selection, edit, stale token, undo, redo and autosave OK");
    } else if (scenario === "commands") {
      await call("desktop_open", { path });
      await delay(800);
      const ids = await menu();
      assert(ids.has("new-tab"));
      await execute("new-tab");
      await delay(250);
      await menu();
      await execute("split-right");
      await delay(250);
      await menu();
      console.log("tab and split OK");
    } else if (scenario === "vault") {
      const closed = await call("desktop_new_vault");
      assert.equal(closed.open, false);
      assert.equal(closed.recentCount, 2);
      assert(closed.actions.includes("openRecent"));
      assert(closed.actions.includes("clearRecent"));
      assert(closed.actions.includes("forgetRecent"));
      assert(!JSON.stringify(closed).includes("Второе"));
      assert(!JSON.stringify(closed).includes(root));
      assert(!JSON.stringify(closed).includes("Синтетика"));
      assert(closed.actions.includes("openFolder"));
      const control = "desktop_new_vault_control";
      await call(control, {operation:"clearRecent", token:closed.token}, true);
      await call(control, {operation:"cancelOpening", token:closed.token}, true);
      await call(control, {operation:"forgetRecent", index:0, reviewed:true,
        token:"0".repeat(64)}, true);
      if (closed.currentIndex != null) {
        await call(control, {operation:"openRecent", index:closed.currentIndex,
          token:closed.token, reviewed:true}, true);
      }
      assert.deepEqual(await call("desktop_new_vault"), closed);
      await writeFile(history, JSON.stringify([other,root]));
      const moved = await call("desktop_new_vault");
      assert.notEqual(moved.token, closed.token);
      await call(control, {operation:"forgetRecent", index:1, reviewed:true,
        token:closed.token}, true);
      assert.deepEqual(JSON.parse(await readFile(history,"utf8")), [other,root]);
      await call("desktop_new_vault_control", { operation: "open" });
      const state = await call("desktop_new_vault");
      assert(state.actions.includes("chooseParent"));
      await call("desktop_new_vault_control", {
        operation: "name",
        name: "Тест",
        token: state.token,
      });
      const next = await call("desktop_new_vault");
      assert.equal(next.name, "Тест");
      assert(!next.actions.includes("create"));
      await call(
        "desktop_new_vault_control",
        { operation: "cancel", token: state.token },
        true,
      );
      await call(
        "desktop_new_vault_control",
        { operation: "create", token: next.token, reviewed: true },
        true,
      );
      await call("desktop_new_vault_control", {
        operation: "cancel",
        token: next.token,
      });
      console.log("vault form OK");
    } else if (scenario === "pair") {
      await execute("pair");
      await delay(300);
      const pair = await call("desktop_pair");
      await call("desktop_pair_control", {
        operation: "webdav",
        token: pair.token,
      });
      const remote = await call("desktop_pair");
      assert(
        remote.actions.includes("remoteList") &&
          remote.actions.includes("remoteCompare"),
      );
      await call(
        "desktop_pair_control",
        { operation: "remoteCompare", token: remote.token },
        true,
      );
      await call(
        "desktop_pair_control",
        { operation: "remoteConfirm", token: remote.token, reviewed: true },
        true,
      );
      await call("desktop_pair_control", {
        operation: "back",
        token: remote.token,
      });
      console.log("remote guards OK");
    } else {
      await execute("publish");
      async function pub() {
        for (let i = 0; i < 80; i++) {
          await delay(150);
          const r = await call("desktop_publish");
          if (!r.busy) {
            console.log(r.mode, r.actions);
            return r;
          }
        }
        throw Error("Publish not ready");
      }
      let r = await pub();
      const op = (operation, args = {}, fail = false) =>
        call(
          "desktop_publish_control",
          { token: r.token, operation, ...args },
          fail,
        );
      if (!r.items.find((x) => x.path === path)?.selected) {
        await op("select", { path });
        r = await pub();
      }
      await op("review");
      r = await pub();
      await op("publishDialog");
      r = await pub();
      assert.equal(r.mode, "network");
      assert.equal(r.edition.credentialsReady, false);
      assert(!r.actions.includes("uploadSite"));
      await op("uploadSite", { reviewed: true }, true);
      await op("confirmRemoval", { reviewed: true }, true);
      await op("back");
      console.log("Publish guards OK");
    }
    assert.equal(await readFile(join(root, path), "utf8"), text);
    console.log("BOM, YAML, CRLF OK");
  } finally {
    await client.close();
  }
}
