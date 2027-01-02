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
function syntheticPdf() {
  const objs = [
    "<< /Type /Catalog /Pages 2 0 R /Outlines 11 0 R >>",
    "<< /Type /Pages /Count 3 /Kids [4 0 R 6 0 R 8 0 R] >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ];
  for (let i = 0; i < 3; i++) {
    const body =
      "BT /F1 24 Tf 60 700 Td (Test Page " +
      (i + 1) +
      ") Tj 0 -60 Td (Lab entry) Tj ET\n";
    objs.push(
      "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents " +
        (5 + 2 * i) +
        " 0 R " +
        (i === 0 ? "/Annots [10 0 R] " : "") +
        ">>",
    );
    objs.push(
      "<< /Length " + body.length + " >>\nstream\n" + body + "endstream",
    );
  }
  objs.push(
    "<< /Type /Annot /Subtype /Highlight /Rect [60 697 195 720] /QuadPoints [60 720 195 720 60 697 195 697] /C [1 1 0] /Contents (Lab highlight) >>",
    "<< /Type /Outlines /First 12 0 R /Last 12 0 R /Count 1 >>",
    "<< /Title (Second) /Parent 11 0 R /Dest [6 0 R /Fit] >>",
  );
  let raw = "%PDF-1.4\n";
  const offsets = ["0000000000 65535 f "];
  objs.forEach((value, i) => {
    offsets.push(String(raw.length).padStart(10, "0") + " 00000 n ");
    raw += i + 1 + " 0 obj\n" + value + "\nendobj\n";
  });
  const start = raw.length;
  return (
    raw +
    "xref\n0 " +
    offsets.length +
    "\n" +
    offsets.join("\n") +
    "\ntrailer\n<< /Size " +
    offsets.length +
    " /Root 1 0 R >>\nstartxref\n" +
    start +
    "\n%%EOF\n"
  );
}
const cases = [
  "commands",
  "vault",
  "pair",
  "publish",
  "editor",
  "format",
  "preferences",
  "transform",
  "tabs",
  "table",
  "pdf",
  "canvas",
  "bases",
  "panels",
  "ribbon",
  "tree",
];
const first = process.argv[2] || cases[0];
assert(
  cases.includes(first),
  "Specify the first scenario: " + cases.join(", "),
);
await mkdir(resolve("target/checks"), { recursive: true });
for (const scenario of process.env.CK_MCP_ONLY === "1"
  ? [first]
  : cases.slice(cases.indexOf(first))) {
  console.log("Checking", scenario);
  const base = await mkdtemp(resolve("target/checks/interop-")),
    root = join(base, "Синтетика"),
    profile = join(base, "profile");
  await mkdir(root);
  await mkdir(profile);
  // BLAKE3("recent-vaults") identifies the isolated local preference file.
  const recents = join(
    profile,
    "CheKakObs",
    "appearance",
    "bdf99415c75d1dcc1755c4a349be1e7aafa1222a1c24bed9aa314539fa87cf8b",
  );
  const history = join(recents, "settings.json");
  const other = join(base, "Второе");
  if (scenario === "vault") {
    await mkdir(other);
    await mkdir(recents, { recursive: true });
    await writeFile(history, JSON.stringify([root, other]));
  }
  const bodies = [
    "Слово",
    "# Тема",
    "## Раздел",
    "- [ ] Дело",
    "- [x] Готово",
    "моя строка",
    "В\nА\nБ",
    "Г\nД\nГ",
    "[[Тема]]",
    "[[Тема|ссылка]]",
    "> [!note]+ Фикс",
    "> [!note] Пример",
    "> [!old] Стиль",
    "    Отступ",
    "\tТаб",
  ];
  const tableText =
    "| Name | Qty | Kind |\n| --- | --- | --- |\n| Bob | 2 | X |\n| Ada | 1 | Y |\n| Eve | 3 | Z |";
  const path = "План.md",
    text =
      scenario === "table"
        ? "\uFEFF" + tableText.replaceAll("\n", "\r\n")
        : scenario === "transform"
          ? "\uFEFF" + bodies.join("\n\n").replaceAll("\n", "\r\n")
          : "\uFEFF---\r\nid: 007\r\n---\r\n# План\r\n- [ ] Проверить #работа/тест";
  await writeFile(join(root, path), text);
  if (scenario === "preferences") await mkdir(join(root, "Папка"));
  if (scenario === "tabs") {
    for (let i = 2; i <= 9; i++)
      await writeFile(join(root, "Tab" + i + ".md"), "# Tab " + i);
  }
  if (scenario === "bases") {
    const db = "Lab.base",
      source =
        'filters: file.ext == "md"\nviews:\n  - type: table\n    name: List\n    order: [file.name, id]\n  - type: cards\n    name: Board\n';
    await writeFile(join(root, db), source);
    await writeFile(join(root, "Another.md"), "---\nid: 22\n---\n# Test\n");
  }
  if (scenario === "tree") {
    await mkdir(join(root, "Folder"));
    await writeFile(join(root, "Folder", "Child.md"), "# Child");
    await writeFile(join(root, "B.md"), "# B");
  }
  let canvasSource;
  if (scenario === "canvas") {
    const board = "Lab.canvas";
    canvasSource = JSON.stringify({
      nodes: [
        {
          id: "a",
          type: "text",
          x: 0,
          y: 0,
          width: 220,
          height: 180,
          text: "First Lab",
        },
        {
          id: "b",
          type: "text",
          x: 380,
          y: 0,
          width: 220,
          height: 180,
          text: "Second Lab",
        },
      ],
      edges: [{ id: "ab", fromNode: "a", toNode: "b", label: "connect" }],
    });
    await writeFile(join(root, board), canvasSource);
  }
  if (scenario === "pdf")
    await writeFile(join(root, "Lab.pdf"), syntheticPdf());
  const client = new Client({ name: "desktop-interop", version: "1.0" });
  const installed = process.env.CK_TEST_CANDIDATE;
  const bin = installed
    ? resolve(
        installed,
        process.platform === "darwin"
          ? "CheKakObs.app/Contents/MacOS"
          : process.platform === "win32"
            ? "."
            : "bin",
      )
    : resolve("target/release");
  const command = join(
    bin,
    process.platform === "win32" ? "CheKakObs.exe" : "CheKakObs",
  );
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
  function controller(name, state = name + "s") {
    const read = () => call("desktop_" + state);
    const act = async (operation, args = {}, fail = false) => {
      console.log(name, operation);
      await call(
        "desktop_" + name + "_control",
        { operation, token: (await read()).token, ...args },
        fail,
      );
      await delay(90);
      return read();
    };
    return [read, act];
  }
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
    if (scenario === "preferences") {
      const read = async () => (await call("desktop_settings")).settings;
      const snapshot = await read();
      const value = async (key) =>
        (await read()).find((row) => row.key === key)?.value;
      let count = 0;
      for (const { key, value: initial, choices } of snapshot) {
        const sample = {
          fontSize: "18",
          interfaceZoomPercent: "110",
          lineHeightPercent: "150",
          lineWidth: "880",
          cursorMargin: "5",
          newNoteFolder: "Папка",
          attachmentFolder: "Папка",
          canvasFolder: "Папка",
          webFolder: "Папка",
        };
        const next = sample[key] ?? choices?.find((item) => item !== initial);
        if (!next || key === "automaticHistoryCleanup") continue;
        console.log("checking", key);
        const change = (expected, value, fail = false) =>
          call("desktop_set_setting", { key, expected, value }, fail);
        await change(initial, next);
        assert.equal(await value(key), next, key);
        await change(initial, next, true);
        await change(next, initial);
        assert.equal(await value(key), initial, key);
        count++;
      }
      const set = (key, expected, value, extra = {}, fail = false) =>
        call("desktop_set_setting", { key, expected, value, ...extra }, fail);
      const fonts = (await call("desktop_fonts")).items;
      const family = fonts.find((x) => x.startsWith("DejaVu Sans")) || fonts[0];
      assert(family);
      for (const row of snapshot.filter((x) => x.key.endsWith("FontFamily"))) {
        const { key, value: initial, fontOrder } = row;
        await set(key, initial, family, { expectedOrder: [family] }, true);
        await set(key, initial, family, { expectedOrder: fontOrder });
        assert.equal(await value(key), family);
        const after = (await read()).find((x) => x.key === key);
        await set(key, family, initial, { expectedOrder: after.fontOrder });
        assert.equal(await value(key), initial);
        count++;
      }
      const cleanup = "automaticHistoryCleanup";
      await set("retention", "Unlimited", "Week");
      assert(
        (await read()).find((x) => x.key === cleanup)
          .requiresConfirmationToEnable,
      );
      await set(cleanup, "Off", "Week", {}, true);
      await set(cleanup, "Off", "Week", { confirmAutomaticDeletion: true });
      assert.equal(await value(cleanup), "Week");
      await set(cleanup, "Week", "Off");
      await set("retention", "Week", "Unlimited");
      count++;
      console.log("font and history OK");
      const css = async (args) => {
        const preview = await call("desktop_preview_css_colors", args);
        assert(!preview.discardsSnippets);
        const request = { ...args, token: preview.token, reviewed: true };
        await call("desktop_apply_css_colors", request);
        await call("desktop_apply_css_colors", request, true);
      };
      const themeName = "Lab";
      await css({
        operation: "themeInstall",
        themeName,
        source: ".theme-dark { --background-primary: #151621; }",
      });
      const theme = "colorTheme";
      const chosen = "name:" + themeName;
      assert.equal(await value(theme), chosen);
      await set(theme, chosen, "default");
      assert.equal(await value(theme), "default");
      await set(theme, "default", chosen);
      assert.equal(await value(theme), chosen);
      await css({ operation: "themeRemove", themeName });
      assert.equal(await value(theme), "default");
      count++;
      assert.equal(count, snapshot.length);
      const values = (rows) =>
        Object.fromEntries(rows.map((row) => [row.key, row.value]));
      assert.deepEqual(values(await read()), values(snapshot));
      console.log(count, "preferences changed, read and restored OK");
    } else if (scenario === "transform") {
      await call("desktop_open", { path });
      await delay(400);
      const word = "Слово";
      const transformations = [
        ...["()", "[]", "{}", '""', "''", "«»", "``"].map((pair, i) => [
          "surround-" +
            [
              "round",
              "square",
              "braces",
              "double",
              "single",
              "angle",
              "backtick",
            ][i],
          word,
          pair[0] + word + pair[1],
        ]),
        ...Array.from({ length: 6 }, (_, i) => [
          "heading-" + (i + 1),
          word,
          "#".repeat(i + 1) + " " + word,
        ]),
        ["heading-0", "# Тема", "Тема"],
        ["bullet-list", word, "- " + word],
        ["numbered-list", word, "1. " + word],
        ["quote", word, "> " + word],
        ["task", word, "- [ ] " + word],
        ["task-complete", "- [ ] Дело", "- [x] Дело"],
        ["task-reopen", "- [x] Готово", "- [ ] Готово"],
        ["task-toggle-existing", "- [ ] Дело", "- [x] Дело"],
        ["case-capitalize", "моя строка", "Моя Строка"],
        ["reverse-lines", "В\nА\nБ", "Б\nА\nВ"],
        ["sort-lines-ascending", "В\nА\nБ", "А\nБ\nВ"],
        ["sort-lines-descending", "В\nА\nБ", "В\nБ\nА"],
        ["unique-lines", "Г\nД\nГ", "Г\nД"],
        ["join-lines", "В\nА\nБ", "В А Б"],
        ["toggle-embed", "[[Тема]]", "![[Тема]]"],
        ["remove-wiki-alias", "[[Тема|ссылка]]", "[[Тема]]"],
        ["section-demote", "# Тема\n\n## Раздел", "## Тема\n\n### Раздел"],
        ["section-promote", "## Раздел", "# Раздел"],
        ...["expanded", "collapsed", "fixed"].map((state, i) => [
          "callout-" + state,
          i === 2 ? "> [!note]+ Фикс" : "> [!note] Пример",
          i === 2
            ? "> [!note] Фикс"
            : "> [!note]" + (i ? "-" : "+") + " Пример",
        ]),
        ...[
          "note",
          "abstract",
          "info",
          "todo",
          "tip",
          "success",
          "question",
          "warning",
          "failure",
          "danger",
          "bug",
          "example",
          "quote",
        ].map((type) => [
          "callout-" + type,
          "> [!old] Стиль",
          "> [!" + type + "] Стиль",
        ]),
        ["move-up", "А", "А\nВ"],
        ["move-down", "А", "Б\nА"],
        ["duplicate-line", "Слово", "Слово\nСлово"],
        ["raw-line-duplicate", "Слово", "Слово\nСлово"],
        ["raw-line-up", "А", "А\nВ"],
        ["raw-line-down", "А", "Б\nА"],
        ["indent-lines", "Слово", "    Слово"],
        ["outdent-lines", "    Отступ", "Отступ"],
        ["indent-to-tabs", "    Отступ", "\tОтступ"],
        ["indent-to-spaces", "\tТаб", "    Таб"],
        ["insert-line-above", "Слово", "\nСлово"],
        ["insert-line-below", "Слово", "Слово\n"],
        ["toggle-comment", "Слово", "%%Слово%%"],
        ["insert-inline-math", "Слово", "$Слово$"],
        ["insert-display-math", "Слово", "\x24\x24\nСлово\n\x24\x24"],
        ["toggle-code-block", "Слово", "```\nСлово\n```"],
        ["insert-query", "Слово", "```query\nСлово\n```"],
        ["insert-mermaid", "Слово", "```mermaid\nСлово\n```"],
      ];
      const source = text.slice(1).replaceAll("\r\n", "\n");
      const editor = () => call("desktop_editor");
      async function saved(expected, id) {
        for (let tries = 0; tries < 120; tries++) {
          const s = await editor();
          assert.equal(s.text, expected, id);
          assert(!s.conflict, id);
          if (!s.saving && !s.dirty) {
            assert.equal(
              await readFile(join(root, path), "utf8"),
              "\uFEFF" + expected.replaceAll("\n", "\r\n"),
              id,
            );
            return s;
          }
          await delay(100);
        }
        assert.fail("Autosave timed out: " + id);
      }
      const restart = scenario === first ? process.argv[3] : undefined;
      const index = restart
        ? transformations.findIndex((row) => row[0] === restart)
        : 0;
      assert(index >= 0, "Unknown transformation");
      for (const [id, before, after] of transformations.slice(index)) {
        console.log("checking", id);
        const offset = source.indexOf(before);
        assert(offset >= 0, id);
        const state = await editor();
        assert.equal(state.text, source);
        await call("desktop_select", {
          token: state.token,
          anchor: offset,
          head: offset + before.length,
        });
        if (id.startsWith("raw-line-")) assert((await execute(id)).dispatched);
        else
          await call("desktop_editor_command", {
            id,
            token: (await editor()).token,
          });
        const expected = source.replace(
          before === "А" ? (id.endsWith("up") ? "В\nА" : "А\nБ") : before,
          () => after,
        );
        const actual = await saved(expected, id);
        await call("desktop_undo", { token: actual.token });
        await saved(source, id);
      }
      console.log(
        transformations.length - index,
        "transformations and undo OK",
      );
    } else if (scenario === "tabs") {
      await call("desktop_open", { path });
      await delay(400);
      const tabs = async () => (await call("desktop_state")).tabs;
      const active = async () => (await tabs()).find((t) => t.selected);
      const groups = async () => (await call("desktop_views")).mainGroups;
      const selected = async () => (await groups()).find((g) => g.active).group;
      const checked = new Set();
      async function verify(id, predicate) {
        console.log("checking", id);
        assert.equal((await execute(id)).dispatched, true);
        for (let i = 0; i < 30; i++) {
          await delay(80);
          if (await predicate()) {
            checked.add(id);
            return;
          }
        }
        assert.fail("Wrong state after " + id);
      }
      for (let i = 2; i <= 9; i++)
        await call("desktop_open", { path: "Tab" + i + ".md" });
      const paths = (await tabs()).map((t) => t.path);
      assert.equal(new Set(paths).size, 9);
      const choose = (i) => async () => (await active())?.path === paths[i];
      for (let i = 0; i < 8; i++) await verify("tab-" + (i + 1), choose(i));
      await verify("tab-last", choose(8));
      await verify("prev-tab", choose(7));
      await verify("next-tab", choose(8));
      for (const wanted of [true, false]) {
        await verify("pin", async () => (await active()).pinned === wanted);
      }
      for (const wanted of [true, false]) {
        await verify("read", async () => (await active()).reading === wanted);
      }
      for (const axis of ["right", "down"]) {
        await verify(
          "split-" + axis,
          async () => (await groups()).length === 2,
        );
        const first = await selected();
        await verify("next-group", async () => (await selected()) !== first);
        await verify(
          "previous-group",
          async () => (await selected()) === first,
        );
        if (first === 2)
          await verify("switch-group", async () => (await selected()) === 1);
        await verify(
          "focus-group-" + axis,
          async () => (await selected()) === 2,
        );
        await verify(
          axis === "right" ? "focus-group-left" : "focus-group-up",
          async () => (await selected()) === 1,
        );
        await verify(
          "toggle-group-zoom",
          async () => (await groups()).filter((g) => g.visible).length === 1,
        );
        await verify(
          "toggle-group-zoom",
          async () => (await groups()).filter((g) => g.visible).length === 2,
        );
        await verify("merge-groups", async () => (await groups()).length === 1);
      }
      await verify("tab-last", choose(8));
      await verify("close", async () => (await tabs()).length === 8);
      await verify(
        "reopen",
        async () => (await tabs()).length === 9 && (await choose(8)()),
      );
      await verify("tab-5", choose(4));
      await verify("close-right", async () => (await tabs()).length === 5);
      await verify(
        "close-left",
        async () => (await tabs()).length === 1 && (await choose(4)()),
      );
      await call("desktop_open", { path: paths[2] });
      await verify(
        "close-others",
        async () => (await tabs()).length === 1 && (await choose(2)()),
      );
      for (let i = 2; i <= 9; i++) {
        assert.equal(
          await readFile(join(root, "Tab" + i + ".md"), "utf8"),
          "# Tab " + i,
        );
      }
      console.log(checked.size, "tab and group commands OK");
    } else if (scenario === "table") {
      await call("desktop_open", { path });
      await delay(400);
      const table = () => call("desktop_table");
      const editor = () => call("desktop_editor");
      const start = (await editor()).text.indexOf("Ada");
      await call("desktop_select", {
        token: (await editor()).token,
        anchor: start,
        head: start,
      });
      const t = await table();
      assert.equal(t.items[0].rows, 4);
      assert.equal(t.items[0].columns, 3);
      const h = ["Name", "Qty", "Kind"],
        b = ["Bob", "2", "X"],
        a = ["Ada", "1", "Y"],
        e = ["Eve", "3", "Z"];
      const empty = ["", "", ""];
      const rows = [h, b, a, e];
      const columns = (...cols) =>
        rows.map((row) => cols.map((i) => row[i] ?? ""));
      const sorted = [h, a, b, e],
        descending = [h, e, b, a];
      const tests = [
        ["sort-ascending", sorted],
        ["sort-descending", descending],
        ["sort-visible-ascending", sorted],
        ["sort-visible-descending", descending],
        ["duplicate-row", [h, b, a, a, e]],
        ["row-above", [h, b, empty, a, e]],
        ["row-below", [h, b, a, empty, e]],
        ["row-up", sorted],
        ["row-down", [h, b, e, a]],
        ["append-row", [...rows, empty]],
        ["remove-row", [h, b, e]],
        ["clear-row", [h, b, empty, e]],
        ["duplicate-column", columns(0, 0, 1, 2)],
        ["column-before", columns(-1, 0, 1, 2)],
        ["column-after", columns(0, -1, 1, 2)],
        ["column-right", columns(1, 0, 2)],
        ["column-left", columns(1, 0, 2), 1],
        ["append-column", columns(0, 1, 2, -1)],
        ["remove-column", columns(1, 2)],
        ["clear-column", [h, ...columns(-1, 1, 2).slice(1)]],
        ["align-left", rows, 0, ":---"],
        ["align-center", rows, 0, ":---:"],
        ["align-right", rows, 0, "---:"],
        ["transpose", h.map((_, i) => rows.map((r) => r[i]))],
      ];
      async function stableTable() {
        for (let i = 0; i < 100; i++) {
          const r = await editor();
          assert(!r.conflict);
          if (!r.dirty && !r.saving) {
            assert.equal(
              await readFile(join(root, path), "utf8"),
              "\uFEFF" + r.text.replaceAll("\n", "\r\n"),
            );
            return r;
          }
          await delay(120);
        }
        assert.fail("Table autosave timeout");
      }
      const restart = scenario === first ? process.argv[3] : undefined;
      const index = restart ? tests.findIndex((row) => row[0] === restart) : 0;
      assert(index >= 0);
      for (const [
        operation,
        data,
        column = 0,
        alignment = "---",
      ] of tests.slice(index)) {
        const id = "table-" + operation;
        console.log("checking", id);
        const separators = data[0].map((_, i) => (i === 0 ? alignment : "---"));
        const expected = [data[0], separators, ...data.slice(1)]
          .map((row) => "| " + row.join(" | ") + " |")
          .join("\n");
        await call("desktop_table_control", {
          token: (await table()).token,
          operation: "command",
          id,
          table: 0,
          row: 2,
          column,
        });
        const r = await stableTable();
        assert.equal(r.text, expected, id);
        await call("desktop_undo", { token: r.token });
        assert.equal((await stableTable()).text, tableText, id);
      }
      console.log(tests.length - index, "table operations and undo OK");
    } else if (scenario === "pdf") {
      const doc = "Lab.pdf";
      const pdf = () => call("desktop_pdf", { path: doc });
      const act = (operation, args = {}, fail = false) =>
        call("desktop_pdf_navigate", { path: doc, operation, ...args }, fail);
      await call("desktop_open_document", { path: doc });
      await delay(800);
      async function ready(predicate = () => true) {
        let v;
        for (let i = 0; i < 120; i++) {
          v = await pdf();
          if (v.error) assert.fail(JSON.stringify(v.error));
          if (!v.loading && v.viewport && predicate(v)) return v;
          await delay(120);
        }
        assert.fail(
          "PDF timeout " +
            JSON.stringify({ ...v, commands: null }).slice(0, 800),
        );
      }
      assert.equal((await ready()).pages, 3);
      async function run(op, predicate, params = {}) {
        console.log("checking", op);
        await act(op, params);
        return ready(predicate);
      }
      const page = (n) => (s) => s.page === n;
      await run("last", page(3));
      await run("previous", page(2));
      await run("first", page(1));
      await run("next", page(2));
      const last = await run("page", page(3), { page: 3 });
      const position = (s) => ({ page: s.page, token: s.viewport.token });
      const back = await run("historyBack", page(2), position(last));
      await act("historyForward", position(last), true);
      await run("historyForward", page(3), position(back));
      await run("first", page(1));
      const large = await run(
        "zoomIn",
        (s) => s.zoomLevel > 0 && s.viewport.rasterPercent > 0,
      );
      await run(
        "zoomOut",
        (s) =>
          s.viewport.fit ||
          s.viewport.rasterPercent < large.viewport.rasterPercent,
      );
      await run("fitWidth", (s) => s.fitWidth);
      await run("fitHeight", (s) => s.fitHeight);
      await run("fit", (s) => s.viewport.fit);
      for (const [op, spread] of [
        ["twoPageOdd", "odd"],
        ["twoPageEven", "even"],
        ["singlePage", "single"],
      ]) {
        await run(op, (s) => s.spread === spread && !s.continuous);
      }
      await run("continuous", (s) => s.continuous);
      await run("singlePage", (s) => s.spread === "single" && !s.continuous);
      await run("sidebar", (s) => s.sidebar);
      await run("sidebar", (s) => !s.sidebar);
      await run("annotations", (s) => s.annotations);
      await run("annotations", (s) => !s.annotations);
      await run("region", (s) => s.region);
      await run("region", (s) => !s.region);
      const result = await run("search", (s) => s.search && !s.search.pending, {
        query: "Lab",
      });
      assert.equal(result.search.matches, 3);
      await run("nextHit", (s) => s.search.index === 1 && s.page === 2);
      await run("previousHit", (s) => s.search.index === 0 && s.page === 1);
      const results = () => call("desktop_pdf", { path: doc, part: "results" });
      const rt = async () => ({ token: (await results()).token });
      await run("showHits", (s) => s.search.resultsOpen, {
        ...(await rt()),
        index: 0,
      });
      await run("selectHit", (s) => s.search.index === 2 && s.page === 3, {
        ...(await rt()),
        index: 2,
      });
      await run("hideHits", (s) => !s.search.resultsOpen, await rt());
      const current = await ready();
      const options = {
        caseSensitive: true,
        wholeWords: true,
        diacritics: true,
        highlightAll: false,
        expanded: true,
      };
      await run(
        "setSearchOptions",
        (s) =>
          !s.search.pending &&
          Object.entries(options).every(([key, v]) => s.search[key] === v),
        { token: current.search.optionsToken, ...options },
      );
      await run("closeSearch", (s) => !s.search?.searchOpen);
      await run("first", (s) => s.page === 1);
      await run("textLayer", (s) => s.search && !s.search.pending);
      const layer = await call("desktop_pdf_text", {
        path: doc,
        page: 1,
        format: "page-text",
      });
      assert(layer.text.includes("Test Page 1"));
      await run("selectText", (s) => s.search?.selectionPage === 1, {
        page: 1,
        start: 0,
        end: 4,
        token: layer.token,
      });
      await run("revealSelection", (s) => s.search?.selectionPage === 1, {
        page: 1,
      });
      await run("clearSelection", (s) => !s.search?.selectionPage, { page: 1 });
      const base = await ready();
      const zoomed = await run(
        "setZoom",
        (s) => s.viewport.rasterPercent === 150,
        { ...position(base), zoomPercent: 150 },
      );
      const top = await run("scroll", (s) => s.viewport.offset[1] === 0, {
        ...position(zoomed),
        x: 0,
        y: 0,
      });
      const line = await run(
        "lineDown",
        (s) => s.viewport.offset[1] > 0,
        position(top),
      );
      const above = await run(
        "lineUp",
        (s) => s.viewport.offset[1] === 0,
        position(line),
      );
      const nextScreen = await run(
        "screenDown",
        (s) => s.viewport.offset[1] > 40,
        position(above),
      );
      await run(
        "screenUp",
        (s) => s.viewport.offset[1] === 0,
        position(nextScreen),
      );
      await run("fit", (s) => s.viewport.fit);
      assert.equal(await readFile(join(root, doc), "utf8"), syntheticPdf());
      console.log("PDF navigation, search and text OK");
    } else if (scenario === "canvas") {
      const board = "Lab.canvas";
      await call("desktop_open_document", { path: board });
      const read = () => call("desktop_canvas", { path: board });
      let c = await read();
      for (let i = 0; i < 100 && !c.viewport; i++) {
        await delay(80);
        c = await read();
      }
      assert.ok(c.viewport, "Missing Canvas viewport");
      const nav = async (args, fail = false) => {
        await call(
          "desktop_canvas_navigate",
          { path: board, revision: c.revision, ...args },
          fail,
        );
        c = await read();
      };
      const find = async (operation, args = {}, fail = false) => {
        await call(
          "desktop_canvas_find",
          {
            path: board,
            revision: c.revision,
            token: c.find.token,
            operation,
            ...args,
          },
          fail,
        );
        for (let i = 0; i < 80; i++) {
          c = await read();
          if (!c.find.pending) return;
          await delay(60);
        }
        assert.fail("Canvas search pending");
      };

      await nav({ node: "a" });
      assert.equal(c.primaryNodeId, "a");
      const stale = c.stepToken;
      await nav({ step: "neighbors", stepToken: stale });
      assert.equal(c.selectedNodeCount, 2);
      await nav({ edge: "ab" });
      assert.equal(c.selectedEdgeId, "ab");
      await nav({ step: "endpoints", stepToken: stale }, true);
      await nav({ step: "endpoints", stepToken: c.stepToken });
      assert.equal(c.selectedNodeCount, 2);
      await nav({ clearSelection: true });
      assert.equal(c.selectedNodeCount, 0);
      await find("set", { query: "Lab" });
      assert.equal(c.find.matchedNodes, 2);
      const old = c.find.token;
      await find("next");
      assert.equal(c.find.current, 1);
      await find("previous", { token: old }, true);
      await find("previous");
      assert.equal(c.find.current, 0);
      await find("toggleList");
      assert.equal(c.find.listOpen, true);
      await find("selectNodes");
      assert.equal(c.selectedNodeCount, 2);
      await find("set", { query: "connect" });
      assert.equal(c.find.matchedEdges, 1);
      await find("selectEndpoints");
      assert.equal(c.selectedNodeCount, 2);
      assert.equal(c.find.open, false);
      await find("open");
      assert.equal(c.find.open, true);
      await find("close");
      assert.equal(c.find.open, false);
      assert.equal(await readFile(join(root, board), "utf8"), canvasSource);
      console.log("Canvas selection, navigation, search and stale tokens OK");
    } else if (scenario === "bases") {
      const db = "Lab.base";
      const source = await readFile(join(root, db), "utf8");
      await call("desktop_open_document", { path: db });
      const read = () => call("desktop_base", { path: db });
      let b = await read();
      for (
        let i = 0;
        i < 100 && (b.rowsPending || b.checking || !b.tableHeader);
        i++
      ) {
        await delay(80);
        b = await read();
      }
      assert.deepEqual(b.views, ["List", "Board"]);
      assert.equal(b.viewKind, "table");
      const nav = async (args, fail = false) => {
        await call(
          "desktop_base_navigate",
          { path: db, token: b.token, ...args },
          fail,
        );
        for (let i = 0; i < 80; i++) {
          b = await read();
          if (!b.rowsPending && !b.checking) return;
          await delay(60);
        }
        assert.fail("Bases pending");
      };
      const stale = b.token;
      await nav({ sortColumn: 0, descending: true });
      assert.deepEqual(b.sort, { column: 0, descending: true });
      await nav({ restoreOrder: true, token: stale }, true);
      await nav({ restoreOrder: true });
      assert.equal(b.sort, null);
      await nav({ searchAction: "rows", filter: "Another" });
      assert.equal(b.search.total, 1);
      assert.equal(b.search.matched, "Another");
      await nav({ searchAction: "close" });
      await nav({ viewIndex: 1 });
      assert.equal(b.viewKind, "cards");
      await nav({ viewIndex: 0 });
      assert.equal(b.viewKind, "table");
      await nav({ sourceVisible: true });
      assert.equal(b.sourceVisible, true);
      await nav({ sourceVisible: false });
      assert.equal(b.sourceVisible, false);
      assert.equal(await readFile(join(root, db), "utf8"), source);
      console.log("Bases sorting, views, search, source and stale tokens OK");
    } else if (scenario === "panels") {
      await call("desktop_open", { path });
      await delay(400);
      const [panels, panel] = controller("panel");
      const initial = await panels();
      for (const side of ["left", "right"]) {
        const start = initial[side];
        const stale = (await panels()).token;
        const hidden = await panel("hide", { side });
        assert.equal(hidden[side].expanded, false);
        await panel("show", { side, token: stale }, true);
        assert.equal((await panel("show", { side }))[side].expanded, true);
        const width = start.width + 30;
        assert.equal(
          (await panel("resize", { side, width }))[side].width,
          width,
        );
        assert.equal(
          (await panel("resetWidth", { side }))[side].width,
          start.width,
        );
        for (const tab of [
          ...start.tabs.filter((t) => t !== start.active),
          start.active,
        ]) {
          const next = await panel("select", { side, tab });
          assert.equal(next[side].active, tab);
        }
      }
      assert.equal(
        (await panel("pin", { side: "right", tab: "properties", path })).right
          .pinned,
        true,
      );
      assert.equal(
        (await panel("unpin", { side: "right", tab: "properties", path })).right
          .pinned,
        false,
      );
      assert.equal(
        (await panel("swapSides", { side: "left" })).swapped,
        !initial.swapped,
      );
      assert.equal(
        (await panel("swapSides", { side: "left" })).swapped,
        initial.swapped,
      );

      console.log("panels OK");
    } else if (scenario === "ribbon") {
      await call("desktop_open", { path });
      await delay(400);
      const [ribbon, act] = controller("ribbon", "ribbon");
      const start = await ribbon();
      const [first, second] = start.items;
      const id = first.id;
      const item = (r) => r.items.find((x) => x.id === id);
      assert.equal(item(await act("hide", { id })).hidden, true);
      await act("show", { id, token: start.token }, true);
      assert.equal(item(await act("show", { id })).visible, true);
      assert.equal(item(await act("down", { id })).index, 1);
      assert.equal(item(await act("up", { id })).index, 0);
      assert.equal(
        item(await act("last", { id })).index,
        start.items.length - 1,
      );
      assert.equal(
        item(await act("before", { id, before: second.id })).index,
        0,
      );
      assert.equal((await act("focus", { id })).focusedId, id);
      assert.equal((await act("returnToDocument", { id })).focusedId, null);
      await execute("toggle-ribbon");
      await delay(150);
      assert.equal((await ribbon()).shown, false);
      assert.equal((await act("showRibbon")).shown, true);
      await execute("focus-ribbon");
      await delay(150);
      assert.equal((await ribbon()).focusedId, id);
      await act("returnToDocument", { id });

      console.log("ribbon OK");
    } else if (scenario === "tree") {
      await call("desktop_open", { path });
      await delay(400);
      const [tree, act] = controller("tree", "tree");

      const folder = "Folder/";
      for (const order of [
        "Reverse",
        "ModifiedNewest",
        "ModifiedOldest",
        "CreatedNewest",
        "CreatedOldest",
        "Name",
      ]) {
        assert.equal((await act("sort", { order })).order, order);
      }
      assert.equal(
        (await act("followActive", { enabled: true })).followActive,
        true,
      );
      assert.equal(
        (await act("followActive", { enabled: false })).followActive,
        false,
      );
      await act("expandAll");
      assert.ok((await tree()).items.some((x) => x.path === "Folder/Child.md"));
      await act("collapseAll");
      assert.ok(
        !(await tree()).items.some((x) => x.path === "Folder/Child.md"),
      );
      await act("expand", { path: folder });
      assert.equal((await act("select", { path })).selectedCount, 1);
      assert.equal((await act("toggle", { path: "B.md" })).selectedCount, 2);
      assert.equal((await act("clear")).selectedCount, 0);
      await execute("tree-select-files");
      await delay(120);
      assert.equal((await tree()).selectedCount, 3);
      await act("clear");
      for (const operation of [
        "selectFolderNotes",
        "selectFolderFiles",
        "selectBranchNotes",
        "selectBranchFiles",
      ]) {
        assert.equal((await act(operation, { path: folder })).selectedCount, 1);
        await act("clear");
      }
      await act("collapseBranch", { path: folder });
      await act("expandBranch", { path: folder });
      assert.equal((await act("focusPanel")).focused, true);
      assert.equal(
        (await act("navigate", { direction: "first" })).cursor,
        folder,
      );
      assert.equal((await act("returnFocus")).focused, false);

      console.log("tree OK");
    } else if (scenario === "editor" || scenario === "format") {
      await call("desktop_open", { path });
      const stable = async (expected) => {
        for (let i = 0; i < 80; i++) {
          await delay(150);
          const editor = await call("desktop_editor");
          assert.equal(editor.path, path);
          assert.equal(editor.conflict, false);
          if (!editor.saving && !editor.dirty && editor.text === expected) {
            assert.equal(
              await readFile(join(root, path), "utf8"),
              "\uFEFF" + expected.replaceAll("\n", "\r\n"),
            );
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
            token: editor.token,
            anchor: offset,
            head: offset + "Проверить".length,
          });
          const { token } = await call("desktop_editor");
          await call("desktop_editor_command", { token, id });
          const changed = await stable(
            original.replace("Проверить", replacement),
          );
          await call("desktop_undo", { token: changed.token });
          await stable(original);
        }
        console.log("Formatting and undo on disk OK");
        continue;
      }
      const begin = await stable(original);
      await call("desktop_select", {
        token: begin.token,
        anchor: offset,
        head: offset + "Проверить".length,
      });
      const selected = await call("desktop_editor");
      const edit = {
        token: selected.token,
        offset,
        before: "Проверить",
        after: "Готово 🧭",
      };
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
      await call(
        control,
        { operation: "clearRecent", token: closed.token },
        true,
      );
      await call(
        control,
        { operation: "cancelOpening", token: closed.token },
        true,
      );
      await call(
        control,
        {
          operation: "forgetRecent",
          index: 0,
          reviewed: true,
          token: "0".repeat(64),
        },
        true,
      );
      if (closed.currentIndex != null) {
        await call(
          control,
          {
            operation: "openRecent",
            index: closed.currentIndex,
            token: closed.token,
            reviewed: true,
          },
          true,
        );
      }
      assert.deepEqual(await call("desktop_new_vault"), closed);
      await writeFile(history, JSON.stringify([other, root]));
      const moved = await call("desktop_new_vault");
      assert.notEqual(moved.token, closed.token);
      await call(
        control,
        {
          operation: "forgetRecent",
          index: 1,
          reviewed: true,
          token: closed.token,
        },
        true,
      );
      assert.deepEqual(JSON.parse(await readFile(history, "utf8")), [
        other,
        root,
      ]);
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
