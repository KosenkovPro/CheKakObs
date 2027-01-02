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
import { createReadStream } from "node:fs";
import { createHash } from "node:crypto";
import { stat, mkdir, mkdtemp, writeFile, readFile } from "node:fs/promises";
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
function isolatedClipboard() {
  if (
    process.platform !== "linux" ||
    process.env.CK_SYNTHETIC_CI !== "1" ||
    process.env.WAYLAND_DISPLAY
  )
    return false;
  const display = process.env.DISPLAY,
    auth = process.env.XAUTHORITY;
  if (!/^:\d+$/.test(display) || !auth?.includes("/xvfb-run.")) return false;
  const fs = require("node:fs");
  return fs
    .readdirSync("/proc")
    .filter((p) => /^\d+$/.test(p))
    .some((pid) => {
      try {
        if (fs.readFileSync("/proc/" + pid + "/comm", "utf8").trim() !== "Xvfb")
          return false;
        const args = fs
          .readFileSync("/proc/" + pid + "/cmdline", "utf8")
          .split("\0");
        return (
          /(^|\/)Xvfb$/.test(args[0]) &&
          args[1] === display &&
          args.includes("-auth") &&
          args[args.indexOf("-auth") + 1] === auth
        );
      } catch {
        return false;
      }
    });
}
function readIsolatedClipboard(html = false) {
  assert(isolatedClipboard());
  const read = require("node:child_process").execFileSync(
    "python3",
    [
      "-c",
      `import ctypes as c
g=c.CDLL("libgtk-3.so.0")
g.gtk_init(None,None)
g.gdk_atom_intern_static_string.restype=c.c_void_p
g.gtk_clipboard_get.restype=c.c_void_p
g.gtk_clipboard_wait_for_text.restype=c.c_char_p
import sys
a=g.gdk_atom_intern_static_string(b'CLIPBOARD')
clip=g.gtk_clipboard_get(c.c_void_p(a))
if sys.argv[1]=="html":
    g.gtk_clipboard_wait_for_contents.restype=c.c_void_p
    g.gtk_selection_data_get_data_with_length.restype=c.c_void_p
    target=c.c_void_p(g.gdk_atom_intern_static_string(b'text/html'))
    selection=c.c_void_p(g.gtk_clipboard_wait_for_contents(c.c_void_p(clip),target))
    if not selection:
        sys.exit("No HTML selection")
    size=c.c_int()
    data=g.gtk_selection_data_get_data_with_length(selection,c.byref(size))
    if not data or not 0<size.value<1048576:
        sys.exit("Invalid HTML selection")
    sys.stdout.buffer.write(c.string_at(data,size.value))
else:
    sys.stdout.buffer.write(g.gtk_clipboard_wait_for_text(c.c_void_p(clip)) or b'')`,
      html ? "html" : "text",
    ],
    { env: { ...process.env, GDK_BACKEND: "x11" }, timeout: 6000 },
  );
  return read.toString();
}
let candidate;
async function identity(file) {
  const { dev, ino, size, mtimeMs, ctimeMs } = await stat(file);
  return { dev, ino, size, mtimeMs, ctimeMs };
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
  "bookmarks",
  "layouts",
  "shortcuts",
  "pdfCommands",
  "pdfSearchCommands",
  "preferenceCommands",
  "panelCommands",
  "propertyCommands",
  "cursorCommands",
  "headingCommands",
  "taskCommands",
  "foldCommands",
  "dialogCommands",
  "exportPreview",
  "pdfSelection",
  ...(isolatedClipboard() ? ["clipboardCommands"] : []),
  "tableSelection",
  "tableFill",
  "renameCommands",
  "mergeCommands",
  "extractCommands",
  "trashRestore",
  "dayCommands",
  "groupCommands",
  "linkCommands",
  "linkedCommands",
  "listCommands",
  "footnoteCommands",
  "pasteCommands",
  "graphCommands",
  "findCommands",
  "bookmarksExtra",
  "tableShape",
  "blockCommands",
  "deckCommands",
  "stackCommands",
  "tsvCommands",
  "clockCommands",
  "indexCommands",
  "pdfEntry",
  "popoutCommands",
  "attachmentCommands",
  "canvasGroupCommands",
  "templateCommands",
  ...(process.env.CK_NULL_AUDIO === "1" && isolatedClipboard()
    ? ["recorderCommands"]
    : []),
  "pairedCommands",
  "webCommands",
  ...(isolatedClipboard() ? ["launcherCommands"] : []),
  "readingRefresh",
  ...(isolatedClipboard() && process.env.CK_TEST_PORTAL === "1"
    ? ["folderPicker"]
    : []),
  "noteInspection",
  "multipleSelectionHistory",
  "readingRoundTrip",
  "outlineAndTasks",
  "embeddedTaskHistory",
  "tabHistory",
  "overflowTabs",
  "transferAndDrop",
  "commandPickerSettings",
  "quickTagSearch",
  "propertyReviewConflict",
  "catalogFollow",
  "hoverAndFollow",
  "referencePanels",
  "unlinkedSuggestion",
  "templateCreationReview",
  "titleAndRename",
  "spellingReview",
  "exclusionReview",
  "settingsImportReview",
  "uriReviewAndOpen",
  "canvasReviewMove",
  "canvasLinkedTask",
  "canvasBasePreview",
  "baseRangeReview",
  "baseRangeConflict",
  "baseRenameReview",
  "embeddedBaseViews",
  "pictureDock",
  ...(process.env.CK_FFMPEG ? ["silentVideo"] : []),
  "queryAndVim",
  "archiveReview",
  "localReader",
  "localMetadata",
  "windowTransfer",
  "nativeAlias",
  "conflictKeepBoth",
  "localSyncHistory",
  "graphDetails",
  "graphNavigation",
  ...(isolatedClipboard() ? ["queryClipboard"] : []),
  "searchActions",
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
  if (scenario === "pdfCommands" || scenario === "pdfSearchCommands") {
    await writeFile(join(root, "Lab.pdf"), syntheticPdf());
  }
  if (scenario === "cursorCommands") {
    await writeFile(
      join(root, "Cursor.md"),
      "alpha (beta)\nalpha delta\nalpha gamma\nalpha final",
    );
  }
  if (scenario === "headingCommands") {
    await writeFile(
      join(root, "Cursor.md"),
      "# Top\nIntro [[План]] #one\n## Left\nOne [[План]] #two\n### Child\nBody\n## Right\nEnd\n# Bottom\nDone",
    );
  }
  if (scenario === "taskCommands") {
    await writeFile(
      join(root, "Cursor.md"),
      "# Tasks\n- [ ] A\n- [x] B\n- [!] C\n- [ ] D\n- [X] E\n- [!] F",
    );
  }
  if (scenario === "foldCommands") {
    await writeFile(
      join(root, "Cursor.md"),
      "# A\n1\n## B\n2\n### C\n3\n#### D\n4\n##### E\n5\n###### F\n6",
    );
  }
  if (scenario === "pdfSelection") {
    await writeFile(join(root, "Lab.pdf"), syntheticPdf());
  }
  if (scenario === "clipboardCommands") {
    await writeFile(
      join(root, "Copy.md"),
      "# Top\nSample text ^lab\n\n```js\nlet a = 1;\n```\n",
    );
  }
  if (scenario === "tableSelection") {
    await writeFile(join(root, "Table.md"), tableText);
  }
  if (scenario === "tableFill") {
    await writeFile(join(root, "Table.md"), tableText);
  }
  const moving = "Source.md",
    targetFile = "Moved.md",
    refFile = "Other.md",
    sourceText = "\uFEFF---\r\nid: 008\r\n---\r\n# Source\r\n",
    refText =
      "\uFEFF---\r\nid: 009\r\n---\r\n[[Source|Alias]] and [Title](Source.md)\r\n";
  if (scenario === "renameCommands") {
    await writeFile(join(root, moving), sourceText);
    await writeFile(join(root, refFile), refText);
  }
  const from = "From.md",
    to = "To.md",
    left = "# Header\r\n\r\nMerge this\r\n",
    right = "\uFEFF---\r\nid: 008\r\n---\r\n# Target\r\n";
  if (scenario === "mergeCommands" || scenario === "extractCommands") {
    await writeFile(join(root, from), left);
    await writeFile(join(root, to), right);
  }
  if (scenario === "dayCommands") {
    const today = new Date();
    for (const days of [-2, -1, 1, 2]) {
      const d = new Date(today);
      d.setDate(today.getDate() + days);
      const name =
        [
          d.getFullYear(),
          String(d.getMonth() + 1).padStart(2, "0"),
          String(d.getDate()).padStart(2, "0"),
        ].join("-") + ".md";
      await writeFile(join(root, name), "# " + name + "\n");
    }
  }
  if (scenario === "linkCommands") {
    await writeFile(join(root, "Links.md"), "See [[Target]] for details.");
    await writeFile(join(root, "Target.md"), "# Target\n");
  }
  if (scenario === "listCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "# Head\n\n- first\n- second\n- third\n    - child\n\n7. first\n9. second\n\n## Second\nBody text\n\n[[Topic|Caption]]\n\nEnd\n",
    );
  }
  if (scenario === "footnoteCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "Text [^n] and ^[inline note].\n\n[^n]: Description here\n",
    );
    await writeFile(join(root, "Missing.md"), "Text [^n]\n");
  }
  if (scenario === "pasteCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "# Sample\n\nBody\n\n![[image.png|120]]\n",
    );
    await writeFile(join(root, "Lab.pdf"), syntheticPdf());
  }
  if (["graphCommands", "graphDetails", "graphNavigation"].includes(scenario)) {
    await writeFile(join(root, "In.md"), "[[План]]");
    await writeFile(join(root, "More.md"), "[[In]]");
    await writeFile(join(root, "Alone.md"), "No links");
  }
  if (scenario === "findCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nlabel: sample\r\n---\r\nOne sample two\r\nEnd sample\r\n",
    );
  }
  if (scenario === "bookmarksExtra") {
    await writeFile(
      join(root, "Copy.md"),
      "# Top\nSample text ^lab\n\n```js\nlet a = 1;\n```\n",
    );
  }
  if (scenario === "tableShape") {
    await writeFile(join(root, "Table.md"), tableText);
  }
  if (scenario === "blockCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "# Alpha\n\nStart\n\n## One\n\nFirst\n\n### Child\n\nNested\n\n## Two\n\nSecond\n\n> [!tip] Note\n> Tip body\n\n```js\nlet x = 1;\n```\n\n[[Alpha|Caption]]\n",
    );
    await writeFile(join(root, "Ref.md"), "\uFEFF[[Edit#One|Jump]]\r\n");
  }
  if (scenario === "deckCommands") {
    await writeFile(
      join(root, "Deck.md"),
      "# First\n\n---\n\n# Second\n\n---\n\n# Third\n",
    );
    await writeFile(join(root, "Source.md"), "[[Deck]]\n");
  }
  if (scenario === "stackCommands") {
    for (let i = 0; i < 64; i++)
      await writeFile(join(root, "Stack" + i + ".md"), "# " + i + "\n");
  }
  if (scenario === "tsvCommands") {
    await writeFile(join(root, "Table.md"), tableText);
    await writeFile(join(root, "Edit.md"), "Item\tQty\nBob\t2\nAda\t1");
    await writeFile(join(root, "Empty.md"), "");
  }
  if (scenario === "clockCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "Head\n\n- first\n- second\n- third\n\n7. first\n9. second\n\nBody text\n\n[[Topic|Caption]]\n\nEnd\n",
    );
  }
  if (scenario === "indexCommands") {
    for (let i = 0; i < 128; i++)
      await writeFile(
        join(root, "Index" + i + ".md"),
        "# Index " +
          i +
          "\n" +
          (
            "Synthetic example text for indexing " +
            i +
            " alpha bravo charlie delta.\n"
          ).repeat(1536),
      );
  }
  if (scenario === "pdfEntry") {
    await writeFile(join(root, "Lab.pdf"), syntheticPdf());
  }
  if (scenario === "attachmentCommands") {
    for (const name of ["A.pdf", "B.pdf"])
      await writeFile(join(root, name), syntheticPdf());
  }
  if (scenario === "canvasGroupCommands") {
    await writeFile(
      join(root, "Group.canvas"),
      JSON.stringify({
        nodes: [
          {
            type: "group",
            id: "g",
            label: "Lab group",
            x: -60,
            y: -60,
            width: 500,
            height: 400,
          },
          {
            type: "text",
            id: "n",
            x: 0,
            y: 0,
            width: 150,
            height: 120,
            text: "Example",
          },
        ],
        edges: [],
      }),
    );
  }
  if (scenario === "templateCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "Head\n\n- first\n- second\n- third\n\n7. first\n9. second\n\nBody text\n\n[[Topic|Caption]]\n\nEnd\n",
    );
    await mkdir(join(root, "Templates"));
    await writeFile(join(root, "Templates", "Body.md"), "## {{title}} / Lab\n");
  }
  if (scenario === "recorderCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "Head\n\n- first\n- second\n- third\n\n7. first\n9. second\n\nBody text\n\n[[Topic|Caption]]\n\nEnd\n",
    );
  }
  if (scenario === "pairedCommands") {
    await writeFile(join(root, "Edit.md"), "See [[Target#^Needle]]");
    await writeFile(
      join(root, "Target.md"),
      "\uFEFF# Lab\r\n\r\nNeedle body.\r\n",
    );
    await writeFile(join(root, "Again.md"), "See [[Second#^Needle]]");
    await writeFile(
      join(root, "Second.md"),
      "\uFEFF# Lab\r\n\r\nNeedle body.\r\n",
    );
  }
  if (scenario === "webCommands") {
    await writeFile(
      join(root, "Edit.md"),
      "Head\n\n- first\n- second\n- third\n\n7. first\n9. second\n\nBody text\n\n[[Topic|Caption]]\n\nEnd\n",
    );
    await writeFile(join(root, "Scratch.md"), "Scratch");
  }
  const launch = join(base, "launchers");
  const log = join(base, "requests.txt");
  if (scenario === "launcherCommands") {
    await writeFile(join(root, "Copy.md"), "# Copy\n");

    await mkdir(launch);

    const adapter =
      '#!/bin/sh\n[ "$#" -eq 1 ] || exit 1\nprintf "%s\\n" "$1" >> "$CK_LAUNCH_LOG"\n';
    await writeFile(join(launch, "xdg-open"), adapter, { mode: 0o700 });
  }
  if (scenario === "readingRefresh") {
    await writeFile(
      join(root, "Edit.md"),
      "# Alpha\n\nStart\n\n## One\n\nFirst\n\n### Child\n\nNested\n\n## Two\n\nSecond\n\n> [!tip] Note\n> Tip body\n\n```js\nlet x = 1;\n```\n\n[[Alpha|Caption]]\n",
    );
  }
  if (scenario === "noteInspection") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
    await writeFile(join(root, "Lab.pdf"), syntheticPdf());
  }
  if (scenario === "multipleSelectionHistory") {
    await writeFile(
      join(root, "Edit.md"),
      "Head\n\n- first\n- second\n- third\n\n7. first\n9. second\n\nBody text\n\n[[Topic|Caption]]\n\nEnd\n",
    );
  }
  if (scenario === "readingRoundTrip") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] 🌍 Пример #todo\r\n\r\n## Child\r\n\r\n[[Цель]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Цель.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "outlineAndTasks") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Пример #todo\r\n\r\n## Child\r\n\r\n[[Цель]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n\r\n## Next\r\n\r\nOther text.\r\n",
    );
    await writeFile(join(root, "Цель.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "embeddedTaskHistory") {
    await writeFile(join(root, "Edit.md"), "Host\n\n![[Nested]]\n\nEnd\n");
    await writeFile(
      join(root, "Nested.md"),
      "\uFEFF# Section\r\n\r\n- [ ] Пример\r\n\r\n[[Edit]]\r\n",
    );
  }
  if (scenario === "tabHistory") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "overflowTabs") {
    for (let i = 0; i < 24; i++)
      await writeFile(join(root, "Tab" + i + ".md"), "# Tab " + i + "\n");
  }
  if (scenario === "transferAndDrop") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "quickTagSearch") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "propertyReviewConflict") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "catalogFollow") {
    await writeFile(
      join(root, "Edit.md"),
      '\uFEFF---\r\nstatus: active\r\nrelated: "[[Target]]"\r\ntags: [one, two]\r\nsite: "https://example.invalid/test"\r\nunresolved: "[[Absent]]"\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n' +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "hoverAndFollow") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "referencePanels") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "unlinkedSuggestion") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Target sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "templateCreationReview") {
    await mkdir(join(root, "Templates"));
    await writeFile(
      join(root, "Templates", "Body.md"),
      "---\nstatus: draft\n---\n## {{title}} / Lab\n",
    );
  }
  if (scenario === "titleAndRename") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "spellingReview") {
    await writeFile(
      join(root, "Edit.md"),
      "# Hello\n\nHelo world and wrld. Ошбика текста.\n",
    );
  }
  if (scenario === "exclusionReview") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF---\r\nstatus: active\r\n---\r\n# Home\r\n\r\n- [ ] Sample #todo\r\n\r\n## Child\r\n\r\n[[Target]] and [[Missing]]. ^lab\r\n\r\n%% remark %%\r\n\r\n" +
        String.fromCharCode(96).repeat(3) +
        "js\r\nlet a = 1;\r\n" +
        String.fromCharCode(96).repeat(3) +
        "\r\n",
    );
    await writeFile(join(root, "Target.md"), "# Destination\n\n[[Edit#Child]]");
  }
  if (scenario === "canvasReviewMove" || scenario === "canvasLinkedTask") {
    await writeFile(
      join(root, "Edit.md"),
      "\uFEFF# Heading\r\n\r\n- [ ] Первый\r\n",
    );
    await writeFile(
      join(root, "Lab.canvas"),
      JSON.stringify({
        custom: { version: 3 },
        nodes: [
          {
            id: "a",
            type: "text",
            x: 0,
            y: 0,
            width: 220,
            height: 180,
            text: "First Lab",
            extra: "preserve",
          },
          {
            id: "b",
            type: "file",
            x: 380,
            y: 0,
            width: 220,
            height: 180,
            file: "Edit.md",
          },
        ],
        edges: [
          {
            id: "ab",
            fromNode: "a",
            toNode: "b",
            label: "connect",
            custom: true,
          },
        ],
      }),
    );
  }
  if (scenario === "canvasBasePreview") {
    await writeFile(
      join(root, "Lab.canvas"),
      JSON.stringify({
        nodes: [
          {
            id: "a",
            type: "text",
            x: 0,
            y: 0,
            width: 490,
            height: 420,
            text: "~~~base\nviews:\n  - type: table\n    name: Primary\n  - type: cards\n    name: Tiles\n~~~",
          },
        ],
        edges: [],
      }),
    );
  }
  if (
    ["baseRangeReview", "baseRangeConflict", "baseRenameReview"].includes(
      scenario,
    )
  ) {
    await writeFile(
      join(root, "Lab.base"),
      'filters: file.folder == "Rows"\ncustom: keep\nviews:\n  - type: table\n    name: List\n    order: [file.name, status]\n  - type: cards\n    name: Board\n',
    );
    await mkdir(join(root, "Rows"));
    for (const name of ["Alpha", "Beta"])
      await writeFile(
        join(root, "Rows", name + ".md"),
        "\uFEFF---\r\nstatus: active\r\nnumber: 7\r\n---\r\n# " + name + "\r\n",
      );
  }
  if (scenario === "embeddedBaseViews") {
    await writeFile(
      join(root, "Lab.base"),
      'filters: file.folder == "Rows"\ncustom: keep\nviews:\n  - type: table\n    name: List\n    order: [file.name, status]\n  - type: cards\n    name: Board\n',
    );
    await mkdir(join(root, "Rows"));
    for (const name of ["Alpha", "Beta"])
      await writeFile(
        join(root, "Rows", name + ".md"),
        "\uFEFF---\r\nstatus: active\r\nnumber: 7\r\n---\r\n# " + name + "\r\n",
      );
    await writeFile(join(root, "Embed.md"), "# Notes\n\n![[Lab.base]]\n");
  }
  if (scenario === "pictureDock") {
    await writeFile(join(root, "Edit.md"), "# Gallery\n\n![[Lab.png|120]]\n");
    const { deflateSync } = await import("node:zlib");
    function chunk(type, payload) {
      const bytes = Buffer.concat([Buffer.from(type), payload]);
      let crc = -1;
      for (const byte of bytes) {
        crc ^= byte;
        for (let i = 0; i < 8; i++)
          crc = (crc >>> 1) ^ (crc & 1 ? 0xedb88320 : 0);
      }
      const size = Buffer.alloc(4),
        check = Buffer.alloc(4);
      size.writeUInt32BE(payload.length);
      check.writeUInt32BE(~crc >>> 0);
      return Buffer.concat([size, bytes, check]);
    }
    const header = Buffer.alloc(13);
    header.writeUInt32BE(2048);
    header.writeUInt32BE(1536, 4);
    header[8] = 8;
    const pixels = Buffer.alloc(2049 * 1536);
    for (let y = 0; y < 1536; y++)
      pixels.fill(y % 256, y * 2049 + 1, (y + 1) * 2049);
    await writeFile(
      join(root, "Lab.png"),
      Buffer.concat([
        Buffer.from("89504e470d0a1a0a", "hex"),
        chunk("IHDR", header),
        chunk("IDAT", deflateSync(pixels)),
        chunk("IEND", Buffer.alloc(0)),
      ]),
    );
  }
  if (scenario === "silentVideo") {
    const ff = process.env.CK_FFMPEG;
    assert((await import("node:path")).isAbsolute(ff));
    require("node:child_process").execFileSync(
      ff,
      [
        "-nostdin",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=160x96:rate=10:duration=8",
        "-an",
        "-c:v",
        "mpeg4",
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
        join(root, "Lab.mp4"),
      ],
      { windowsHide: true },
    );
  }
  if (scenario === "queryAndVim") {
    await writeFile(
      join(root, "Edit.md"),
      "Alpha\n\n```query\ncontent:quartz\n```\n",
    );
    await writeFile(join(root, "Quartz.md"), "A quartz sample.\n");
  }
  if (scenario === "windowTransfer") {
    await writeFile(join(root, "Second.md"), "# Second\n");
  }
  if (scenario === "conflictKeepBoth") {
    await writeFile(join(root, "Edit.md"), "Alpha beta\n");
  }
  if (scenario === "queryClipboard") {
    await writeFile(
      join(root, "Edit.md"),
      "Alpha\n\n```query\ncontent:quartz\n```\n",
    );
    await writeFile(join(root, "Quartz.md"), "A quartz sample.\n");
  }
  if (scenario === "searchActions") {
    await writeFile(
      join(root, "Edit.md"),
      "Alpha\n\n```query\ncontent:quartz\n```\n",
    );
    await writeFile(join(root, "Quartz.md"), "A quartz sample.\n");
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
  let portal, address;
  if (scenario === "folderPicker") {
    assert(isolatedClipboard());
    await mkdir(join(base, "Other"));
    portal = require("node:child_process").spawn(
      "dbus-run-session",
      ["--", "/usr/bin/python3", "scripts/test-folder-portal.py", base],
      { stdio: ["pipe", "pipe", "inherit"], timeout: 95000 },
    );
    const [ready] = await require("node:events").once(portal.stdout, "data", {
      signal: AbortSignal.timeout(6000),
    });
    address = ready.toString().trim();
    assert(address.startsWith("unix:"));
  }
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
  if (!candidate) {
    const file = await identity(command);
    const hash = createHash("sha256");
    for await (const chunk of createReadStream(command)) hash.update(chunk);
    candidate = { file, sha256: hash.digest("hex") };
  }
  assert.deepEqual(await identity(command), candidate.file, "Binary changed");
  const syncRoot = join(base, "Archive");
  const syncDb = join(syncRoot, "sync.sqlite3");
  let archiveBytes;
  if (scenario === "localSyncHistory") {
    await mkdir(syncRoot);
    require("node:child_process").execFileSync(
      process.platform === "win32" ? "python" : "python3",
      [
        "-I",
        "-c",
        `import hashlib,sqlite3,sys
db=sqlite3.connect(sys.argv[1])
db.executescript("""
PRAGMA application_id=0x434b5331;
PRAGMA user_version=1;
CREATE TABLE objects(hash TEXT PRIMARY KEY,body BLOB);
CREATE TABLE versions(id INTEGER PRIMARY KEY,created INTEGER,path TEXT,kind TEXT,digest TEXT,size INTEGER);
""")
for i in range(1,43):
    data=("Header\\nRevision %s\\n" % i).encode()
    digest=hashlib.sha256(data).hexdigest()
    db.execute("INSERT INTO objects VALUES(?,?)",(digest,data))
    db.execute("INSERT INTO versions VALUES(?,?,?,'file',?,?)",(i,1700000000+i,sys.argv[2],digest,len(data)))
db.commit()
db.close()`,
        syncDb,
        path,
      ],
    );
    archiveBytes = await readFile(syncDb);
    for (const args of [
      ["sync:open", "syncRoot=relative", "path=" + path],
      ["sync:open", "syncRoot=" + syncRoot, "path=../Outside.md"],
      ["sync:open", "syncUrl=https://example.invalid", "path=" + path],
      ["open", "syncRoot=" + syncRoot, "path=" + path],
    ]) {
      const result = require("node:child_process").spawnSync(
        command,
        ["--mcp-stdio", "--vault", root, ...args],
        {
          stdio: "ignore",
          timeout: 10000,
          env: {
            LOCALAPPDATA: profile,
            APPDATA: profile,
            HOME: profile,
            CK_SECOND: "1",
            ...Object.fromEntries(
              ["LD_LIBRARY_PATH", "SystemRoot", "SYSTEMROOT"]
                .filter((k) => process.env[k])
                .map((k) => [k, process.env[k]]),
            ),
          },
        },
      );
      assert.ifError(result.error);
      assert.equal(
        result.status,
        1,
        "Invalid history options must fail before startup",
      );
    }
  }
  const transport = new StdioClientTransport({
    command,
    args: [
      "--mcp-stdio",
      "--vault",
      root,
      ...(scenario === "localSyncHistory"
        ? ["sync:open", "syncRoot=" + syncRoot, "path=" + path]
        : []),
    ],
    env: {
      LOCALAPPDATA: profile,
      APPDATA: profile,
      XDG_CONFIG_HOME: profile,
      XDG_STATE_HOME: profile,
      HOME: profile,
      CK_SECOND: "1",
      ...(scenario === "silentVideo"
        ? { CK_FFMPEG: process.env.CK_FFMPEG }
        : {}),
      ...(address ? { DBUS_SESSION_BUS_ADDRESS: address } : {}),
      // Keep host launchers and the desktop portal out of the synthetic test.
      ...(scenario === "launcherCommands"
        ? {
            PATH: launch,
            CK_LAUNCH_LOG: log,
            DBUS_SESSION_BUS_ADDRESS: "unix:path=" + join(base, "offline-bus"),
          }
        : {}),
      ...(scenario === "recorderCommands"
        ? {
            ALSA_CONFIG_PATH: "/tmp/sound/asound.conf",
            PULSE_SERVER: "unix:/tmp/sound/socket",
            PULSE_RUNTIME_PATH: "/tmp/sound",
            ...(process.env.ALSA_PLUGIN_DIR
              ? { ALSA_PLUGIN_DIR: process.env.ALSA_PLUGIN_DIR }
              : {}),
          }
        : {}),
      ...Object.fromEntries(
        ["DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "XAUTHORITY"]
          .filter((k) => process.env[k])
          .map((k) => [k, process.env[k]]),
      ),
    },
    stderr: "pipe",
  });
  // GTK may report an invalid child surface even when the MCP call succeeds.
  let critical = false,
    tail = "";
  transport.stderr.setEncoding("utf8").on("data", (chunk) => {
    process.stderr.write(chunk);
    const message = tail + chunk;
    critical ||= /(?:Gdk|Gtk|GLib-GObject)-CRITICAL/.test(message);
    tail = message.slice(-32);
  });
  const passed = new Set(),
    refused = new Set(),
    dispatched = new Set();
  const call = async (name, args = {}, fail = false) => {
    const v = await client.callTool({ name, arguments: args });
    const action = args.operation ?? args.searchAction;
    const label = action ? name + "." + action : name;
    if (fail) {
      assert.equal(v.isError, true, "expected refusal " + name);
      if (typeof fail === "string") assert.equal(v.content[0].text, fail);
      refused.add(label);
      return;
    }
    assert(!v.isError, name + " " + JSON.stringify(v.content).slice(0, 320));
    assert.deepEqual(JSON.parse(v.content[0].text), v.structuredContent);
    passed.add(label);
    if (name === "desktop_execute")
      assert.equal(v.structuredContent.dispatched, true, args.id);
    if (
      name === "desktop_execute" ||
      name === "desktop_editor_command" ||
      (name === "desktop_table_control" && action === "command")
    ) {
      assert.equal(typeof args.id, "string");
      dispatched.add(args.id);
    }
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
  async function focusMain(file) {
    const view = (await call("desktop_views")).views.find(
      (x) => x.path === file,
    ).view;
    await call("desktop_focus_view", { view });
    if (process.platform === "linux" && process.env.CK_SYNTHETIC_CI === "1") {
      require("node:child_process").execFileSync("python3", [
        "scripts/focus-xvfb.py",
        String(transport.pid),
      ]);
    }
    for (let i = 0; i < 50; i++) {
      if ((await call("desktop_views")).windowStates.main.active) break;
      await delay(100);
    }
    assert.ok(
      (await call("desktop_views")).windowStates.main.active,
      "Main window did not take focus",
    );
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
    const names = tools.map((t) => t.name).sort();
    const operations = Object.fromEntries(
      tools.flatMap(({ name, inputSchema }) => {
        const choices = ["operation", "searchAction"].flatMap(
          (key) => inputSchema.properties?.[key]?.enum ?? [],
        );
        return choices.length ? [[name, [...new Set(choices)].sort()]] : [];
      }),
    );
    if (!candidate.tools) {
      candidate.tools = names;
      candidate.operations = operations;
      console.log(
        "SDK candidate " +
          JSON.stringify({
            platform: process.platform,
            arch: process.arch,
            sha256: candidate.sha256,
            tools: names,
          }),
      );
      console.log(
        "SDK operations " +
          JSON.stringify({ sha256: candidate.sha256, operations }),
      );
    }
    assert.deepEqual(
      operations,
      candidate.operations,
      "Operation catalog changed",
    );
    assert.deepEqual(names, candidate.tools, "Tool catalog changed");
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
    } else if (scenario === "bookmarks") {
      await call("desktop_open", { path });
      await delay(400);
      const [bookmarks, act] = controller("bookmark");
      await execute("bookmarks");
      await delay(140);
      assert.equal((await bookmarks()).panel, true);
      await execute("bookmark-group");
      await delay(120);
      assert.equal((await bookmarks()).form.mode, "newGroup");
      assert.equal((await act("set", { title: "Lab" })).form.title, "Lab");
      await act("apply", {}, true);
      await act("apply", { reviewed: true });
      assert.equal((await bookmarks()).total, 1);
      await execute("bookmark");
      await delay(130);
      await act("set", { title: "Read", parent: 0 });
      await act("apply", { reviewed: true });
      const mark = (state) => state.items.find((i) => i.target.path === path);
      assert.equal(mark(await bookmarks()).depth, 1);
      assert.equal(
        (await act("fold", { index: 0, folded: true })).visibleCount,
        1,
      );
      assert.equal((await act("foldAll", { folded: false })).visibleCount, 2);
      await act("edit", { index: 1 });
      await act("set", { title: "Discard" });
      await act("cancel");
      assert.equal(mark(await bookmarks()).title, "Read");
      await act("edit", { index: 1 });
      await act("set", { title: "Updated" });
      assert.equal(
        mark(await act("apply", { reviewed: true })).title,
        "Updated",
      );
      await act("pickUp", { index: 1 });
      assert.equal((await act("cancelMove")).moving, null);
      assert.equal(mark(await act("move", { index: 1 })).depth, 0);
      assert.equal(
        mark(await act("move", { index: 1, before: 0, inside: true })).depth,
        1,
      );
      const removal = await act("remove", { index: 0 });
      assert.equal(removal.form.count, 2);
      await act("apply", { reviewed: true, count: 1 }, true);
      assert.equal((await act("apply", { reviewed: true, count: 2 })).total, 0);

      console.log("bookmarks OK");
    } else if (scenario === "layouts") {
      await call("desktop_open", { path });
      await delay(400);
      const [layouts, act] = controller("layout");
      await execute("layouts");
      await delay(120);
      assert.equal((await layouts()).manager, true);
      const current = () => call("desktop_layouts", { current: true });
      await act("set", { value: "Lab" });
      const { snapshot } = await current();
      assert.ok(snapshot);
      await act("apply", { reviewed: true }, true);
      await act("apply", { reviewed: true, snapshot });
      assert.equal((await layouts()).savedCount, 1);
      for (const [operation, name, value] of [
        ["copy", "Lab", "Copy"],
        ["rename", "Copy", "Backup"],
      ]) {
        await act(operation, { name });
        await act("set", { value });
        assert.ok(
          (await act("apply", { name, reviewed: true })).items.some(
            (x) => x.name === value,
          ),
        );
      }
      assert.equal((await act("filter", { query: "Backup" })).items.length, 1);
      await act("filter", { query: "" });
      assert.equal(
        (await act("select", { name: "Backup" })).form.selected,
        "Backup",
      );
      assert.ok((await act("expand", { name: "Backup" })).form.expanded);
      assert.equal((await act("collapse")).form.expanded, null);
      await act("delete", { name: "Backup" });
      await act("cancel");
      assert.equal((await layouts()).savedCount, 2);
      await act("delete", { name: "Backup" });
      assert.equal(
        (await act("apply", { name: "Backup", reviewed: true })).savedCount,
        1,
      );
      await act("close");
      await execute("new-tab");
      await delay(200);
      assert.equal((await call("desktop_views")).total, 2);
      await act("show");
      await act("load", { name: "Lab", reviewed: true });
      await delay(300);
      assert.equal((await call("desktop_views")).total, 1);
      assert.equal((await call("desktop_views")).views[0].path, path);

      console.log("layouts OK");
    } else if (scenario === "shortcuts") {
      await call("desktop_open", { path });
      await delay(400);
      let offset = 0;
      const commands = new Map();
      for (;;) {
        const page = await call("desktop_shortcuts", { offset, limit: 25 });
        for (const entry of page.items) {
          assert.equal(entry.kind, "command");
          assert(!commands.has(entry.id));
          commands.set(entry.id, entry);
        }
        if (page.nextOffset == null) {
          assert.equal(commands.size, page.total);
          break;
        }
        assert(page.nextOffset > offset);
        offset = page.nextOffset;
      }
      console.log("Catalog", commands.size);
      const initial = commands.get("layouts");
      assert.deepEqual(initial.keys, []);
      const chord = "Ctrl+Shift+F12";
      assert(![...commands.values()].some((x) => x.keys.includes(chord)));
      const change = (operation, token, fail = false) =>
        call(
          "desktop_set_shortcut",
          { operation, token, ...(operation === "reset" ? {} : { chord }) },
          fail,
        );
      const read = async () =>
        (await call("desktop_shortcuts", { limit: 25 })).items.find(
          (x) => x.id === "layouts",
        );
      await change("add", initial.token);
      assert.deepEqual((await read()).keys, [chord]);
      await change("remove", initial.token, true);
      await change("remove", (await read()).token);
      assert.deepEqual((await read()).keys, []);
      await change("add", (await read()).token);
      await change("reset", (await read()).token);
      assert.equal((await read()).custom, false);

      console.log("shortcuts OK");
    } else if (scenario === "pdfCommands" || scenario === "pdfSearchCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.pdf";
      await call("desktop_open_document", { path: doc });
      const ready = async (check, id) => {
        let s;
        for (let i = 0; i < 100; i++) {
          s = await call("desktop_pdf", { path: doc });
          assert(!s.error);
          if (!s.loading && s.viewport && check(s)) return s;
          await delay(100);
        }
        assert.fail("PDF command failed: " + id);
      };
      const run = async (op, check) => {
        const id = "pdf-" + op;
        console.log("checking", id);
        await execute(id);
        return ready(check, id);
      };
      const initial = await ready((s) => s.pages === 3, "load");
      if (scenario === "pdfCommands") {
        await run("last-page", (s) => s.page === 3);
        await run("previous-page", (s) => s.page === 2);
        await run("history-back", (s) => s.page === 3);
        await run("history-forward", (s) => s.page === 2);
        await run("first-page", (s) => s.page === 1);
        await run("next-page", (s) => s.page === 2);
        await run("first-page", (s) => s.page === 1);
        const larger = await run("zoom-in", (s) => s.zoomLevel > 0);
        await run("zoom-out", (s) => s.zoomLevel < larger.zoomLevel);
        const actual = await run("actual-size", (s) => s.zoomPercent === 100);
        // Zoom preserves the focal point. Establish the top before measuring a round trip.
        await call("desktop_pdf_navigate", {
          path: doc,
          operation: "scroll",
          page: actual.page,
          token: actual.viewport.token,
          x: 0,
          y: 0,
        });
        await ready((s) => s.viewport.offset[1] === 0, "top");
        await run("screen-down", (s) => s.viewport.offset[1] > 0);
        await run("screen-up", (s) => s.viewport.offset[1] === 0);
        await run("fit-width", (s) => s.fitWidth);
        await run("fit-height", (s) => s.fitHeight);
        await run("fit-page", (s) => s.viewport.fit);
        for (const spread of ["odd", "even", "single"])
          await run("spread-" + spread, (s) => s.spread === spread);
        for (const [op, key] of [
          ["continuous", "continuous"],
          ["adapt-theme", "adaptToTheme"],
          ["sidebar", "sidebar"],
          ["annotations", "annotations"],
          ["region", "region"],
        ]) {
          await run(op, (s) => !!s[key] !== !!initial[key]);
          await run(op, (s) => !!s[key] === !!initial[key]);
        }
        console.log("PDF page commands OK");
      } else {
        await call("desktop_pdf_navigate", {
          path: doc,
          operation: "search",
          query: "e",
        });
        const search = (predicate) => (s) =>
          s.search && !s.search.pending && predicate(s.search);
        await ready(
          search((f) => f.matches > f.resultsPageSize),
          "search",
        );
        await run(
          "next-match",
          search((f) => f.index === 1),
        );
        await run(
          "previous-match",
          search((f) => f.index === 0),
        );
        await run(
          "show-results",
          search((f) => f.resultsOpen),
        );
        await run(
          "results-next",
          search((f) => f.resultsOffset === f.resultsPageSize),
        );
        await run(
          "results-previous",
          search((f) => f.resultsOffset === 0),
        );
        await run(
          "results-next",
          search((f) => f.resultsOffset > 0),
        );
        await run(
          "results-current",
          search((f) => f.resultsOffset === 0 && f.index === 0),
        );
        await run(
          "hide-results",
          search((f) => !f.resultsOpen),
        );
        for (const [op, key] of [
          ["search-options", "expanded"],
          ["match-case", "caseSensitive"],
          ["whole-words", "wholeWords"],
          ["diacritics", "diacritics"],
          ["highlight-all", "highlightAll"],
        ]) {
          const before = (
            await ready(
              search(() => true),
              op,
            )
          ).search[key];
          await run(
            op,
            search((f) => f[key] !== before),
          );
        }
        await run("close-search", (s) => !s.search?.searchOpen);

        console.log("PDF search commands OK");
      }
    } else if (scenario === "preferenceCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const settings = async () =>
        Object.fromEntries(
          (await call("desktop_settings")).settings.map((x) => [
            x.key,
            x.value,
          ]),
        );
      for (const [id, key, value] of [
        ["toggle-inline-title", "inlineTitle", "false"],
        ["toggle-note-header", "header", "false"],
        ["interface-zoom-in", "interfaceZoomPercent", "105"],
        ["interface-zoom-out", "interfaceZoomPercent", "100"],
        ["interface-zoom-in", "interfaceZoomPercent", "105"],
        ["interface-zoom-reset", "interfaceZoomPercent", "100"],
        ["increase-font-size", "fontSize", "17"],
        ["decrease-font-size", "fontSize", "16"],
        ["increase-font-size", "fontSize", "17"],
        ["reset-font-size", "fontSize", "16"],
        ["theme-switch", "theme", "light"],
        ["theme-dark", "theme", "dark"],
        ["theme-light", "theme", "light"],
        ["theme-system", "theme", "system"],
        ["toggle-spellcheck", "spellcheck", "true"],
        ["toggle-default-view", "defaultView", "read"],
        ["toggle-readable-width", "readable", "false"],
      ]) {
        await execute(id);
        await delay(150);
        assert.equal((await settings())[key], value, id);
      }
      for (const [id, mode] of [
        ["toggle-source-mode", "source"],
        ["default-editor-mode", "live"],
      ]) {
        await execute(id);
        await delay(120);
        const status = await call("desktop_status");

        assert.equal(status.note.mode, mode, id);
      }

      console.log("preferenceCommands OK");
    } else if (scenario === "panelCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const run = async (id) => {
        console.log(id);
        await execute(id);
        await delay(140);
        return call("desktop_panels");
      };
      for (const side of ["left", "right"]) {
        assert.equal((await run(side))[side].expanded, false);
        const current = (await run(side))[side];
        assert.equal(current.expanded, true);
        assert.equal((await run(side + "-next"))[side].active, current.tabs[1]);
        assert.equal(
          (await run(side + "-previous"))[side].active,
          current.tabs[0],
        );
      }
      for (const [id, tab] of [
        ["backlinks", "backlinks"],
        ["outgoing", "outgoing"],
        ["unlinked", "mentions"],
        ["tags", "tags"],
        ["footnotes", "footnotes"],
        ["outline", "outline"],
        ["properties", "properties"],
      ]) {
        assert.equal((await run(id)).right.active, tab, id);
      }
      await run("bookmarks");
      assert.equal((await run("files-pane")).left.active, "files");
      assert.equal((await run("all-properties")).right.allProperties, true);
      assert.equal((await run("search")).left.active, "search");

      console.log("panelCommands OK");
    } else if (scenario === "propertyCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await focusMain(path);
      await execute("note-properties");
      await delay(120);
      const info = await call("desktop_property_list");
      assert.equal(info.open, true);
      assert.equal(info.items[0].name, "id");
      await call("desktop_property_list_control", {
        operation: "close",
        path,
        revision: info.revision,
        token: info.token,
      });
      assert.equal((await call("desktop_property_list")).open, false);
      await execute("add-property");
      await delay(120);
      const form = await call("desktop_property_form");
      assert.equal(form.action, "add");
      async function readForm() {
        for (let i = 0; i < 80; i++) {
          const current = await call("desktop_property_form");
          if (!current.namesPending) return current;
          await delay(60);
        }
        assert.fail("Property inventory pending");
      }
      const change = async (operation, args = {}, fail = false) => {
        const { token, revision } = await readForm();
        await call(
          "desktop_property_form_control",
          { operation, path, token, revision, ...args },
          fail,
        );
      };
      await change("setName", { text: "Lab" });
      assert.equal((await readForm()).name, "Lab");
      await change("setValue", { text: "Alpha" });
      assert.equal((await readForm()).value, "Alpha");
      await change("undoInput", { field: "value" });
      assert.equal((await readForm()).value, "");
      await change("redoInput", { field: "value" });
      assert.equal((await readForm()).value, "Alpha");
      await change("cancel");
      assert.equal((await call("desktop_property_list")).total, 1);

      console.log("propertyCommands OK");
    } else if (scenario === "cursorCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Cursor.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function select(anchor, head = anchor) {
        await call("desktop_select", {
          token: (await editor()).token,
          anchor,
          head,
        });
      }
      const run = async (id) => {
        console.log(id);
        await execute(id);
        return editor();
      };
      await select(0, 5);
      async function verify(id, line, column, count, fragments) {
        const c = (await run(id)).cursor;
        assert.deepEqual(
          [c.line, c.column, c.selections, c.selectedFragments],
          [line, column, count, fragments],
          id,
        );
      }
      await verify("select-next-occurrence", 2, 6, 2, 2);
      await verify("skip-occurrence", 3, 6, 2, 2);
      await verify("skip-prev-occurrence", 2, 6, 2, 2);
      await verify("select-prev-occurrence", 4, 6, 3, 3);
      await verify("select-all-occurrences", 4, 6, 4, 4);
      await verify("reverse-selections", 4, 1, 4, 4);
      await verify("keep-primary", 4, 1, 1, 1);
      await verify("undo-selection", 4, 1, 4, 4);
      await verify("redo-selection", 4, 1, 1, 1);
      await select(0, 35);
      await verify("split-selection-lines", 3, 11, 3, 3);
      await verify("cursor-line-starts", 3, 1, 3, 0);
      await verify("cursor-previous", 2, 1, 3, 0);
      await verify("cursor-next", 3, 1, 3, 0);
      await select(0, 35);
      await verify("cursor-line-ends", 3, 11, 3, 0);
      await select(16);
      await verify("cursor-above", 2, 4, 2, 0);
      await verify("cursor-below", 2, 4, 3, 0);
      await verify("select-line", 4, 1, 1, 1);
      await select(6);
      await verify("match-bracket", 1, 13, 1, 0);
      await select(8);
      await verify("expand-brackets", 1, 12, 1, 1);
      assert.equal((await editor()).dirty, false);
      assert.equal(
        await readFile(join(root, "Cursor.md"), "utf8"),
        "alpha (beta)\nalpha delta\nalpha gamma\nalpha final",
      );
      console.log("cursorCommands OK");
    } else if (scenario === "headingCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Cursor.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function select(anchor, head = anchor) {
        await call("desktop_select", {
          token: (await editor()).token,
          anchor,
          head,
        });
      }
      const run = async (id) => {
        console.log(id);
        await execute(id);
        return editor();
      };
      await select(0);
      async function verify(id, line, column, count, fragments) {
        const c = (await run(id)).cursor;
        assert.deepEqual(
          [c.line, c.column, c.selections, c.selectedFragments],
          [line, column, count, fragments],
          id,
        );
      }
      await verify("heading-next", 3, 1, 1, 0);
      await verify("heading-next", 5, 1, 1, 0);
      await verify("heading-parent", 3, 1, 1, 0);
      await verify("heading-previous", 1, 1, 1, 0);
      await verify("section-next", 9, 1, 1, 0);
      await verify("section-previous", 1, 1, 1, 0);
      await verify("section-select", 1, 1, 1, 1);
      await verify("section-select-body", 2, 1, 1, 1);
      await select(0);
      await verify("link-next", 2, 15, 1, 1);
      await verify("link-next", 4, 13, 1, 1);
      await verify("link-previous", 2, 15, 1, 1);
      await select(15);
      await verify("select-link", 2, 15, 1, 1);
      await verify("tag-next", 2, 20, 1, 1);
      await verify("tag-next", 4, 18, 1, 1);
      await verify("tag-previous", 2, 20, 1, 1);
      assert.equal((await editor()).dirty, false);
      assert.equal(
        await readFile(join(root, "Cursor.md"), "utf8"),
        (await editor()).text,
      );
      console.log("headingCommands OK");
    } else if (scenario === "taskCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Cursor.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function select(anchor, head = anchor) {
        await call("desktop_select", {
          token: (await editor()).token,
          anchor,
          head,
        });
      }
      const run = async (id) => {
        console.log(id);
        await execute(id);
        return editor();
      };

      async function verify(id, line, column, count, fragments) {
        const c = (await run(id)).cursor;
        assert.deepEqual(
          [c.line, c.column, c.selections, c.selectedFragments],
          [line, column, count, fragments],
          id,
        );
      }
      for (const [kind, line] of [
        ["open", 2],
        ["done", 3],
        ["custom", 4],
      ]) {
        await select(0);
        await verify("task-next-" + kind, line, 4, 1, 0);
        await verify("task-next-" + kind, line + 3, 4, 1, 0);
        await verify("task-previous-" + kind, line, 4, 1, 0);
        await verify("task-select-" + kind, line, 6, 2, 2);
      }
      await verify("task-select-statuses", 4, 5, 2, 2);
      assert.equal((await editor()).dirty, false);
      console.log("taskCommands OK");
    } else if (scenario === "foldCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Cursor.md" });
      await delay(400);
      const folds = () => call("desktop_folds");
      for (let i = 0; i < 60 && !(await folds()).sectionsReady; i++)
        await delay(60);
      assert.equal((await folds()).total, 6);
      async function verify(id, levels) {
        await execute(id);
        const result = await folds();
        assert.deepEqual(
          result.folds.filter((x) => x.folded).map((x) => x.headingLevel),
          levels,
          id,
        );
      }
      const all = [1, 2, 3, 4, 5, 6];
      await verify("toggle-fold", [1]);
      await verify("toggle-fold", []);
      await verify("fold-branch", all);
      await verify("unfold-branch", []);
      await verify("fold-more", [1]);
      await verify("fold-less", []);
      await verify("collapse-reading", all);
      await verify("expand-reading", []);
      for (const level of all) await verify("fold-level-" + level, [level]);
      assert.equal((await call("desktop_editor")).dirty, false);
      console.log("foldCommands OK");
    } else if (scenario === "dialogCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const dialogs = async () => (await call("desktop_state")).dialogs;
      for (const [id, kind] of [
        ["palette", "palette"],
        ["go-to-line", "goTo"],
        ["go-to-heading", "goTo"],
        ["go-to-block", "goTo"],
        ["daily-date", "calendar"],
        ["new-folder", "newFolder"],
        ["new-base", "newBase"],
        ["insert-base", "newBase"],
        ["new-canvas", "newCanvas"],
        ["recent-tabs", "recentTabs"],
        ["find-tabs", "openTabs"],
        ["quick", "quick"],
        ["move-current-note", "destination"],
        ["rename", "rename"],
        ["history", "history"],
        ["drafts", "drafts"],
        ["trash", "trash"],
        ["delete", "delete"],
        ["merge-note", "composition"],
        ["export-note", "publication"],
      ]) {
        console.log("checking", id);
        await execute(id);
        let d;
        for (let i = 0; i < 60; i++) {
          await delay(80);
          d = (await dialogs()).at(-1);
          if (d?.kind === kind && !d.pending) break;
        }
        assert.equal(d?.kind, kind, id);
        assert.equal(d.pending, false);
        const cancel = async (tool, operation) => {
          const read = "desktop_" + tool;
          let state;
          for (let i = 0; i < 60; i++) {
            state = await call(read);
            if (!state.busy && !state.pending) break;
            await delay(80);
          }
          assert(!state.busy && !state.pending, tool);
          const control =
            tool === "picker" ? "desktop_dismiss" : read + "_control";
          await call(control, { token: state.token, operation });
        };
        if (kind === "destination") {
          assert.equal((await call("desktop_rename")).busy, true);
          await cancel("picker");
          if ((await dialogs()).length) await cancel("rename", "cancel");
        } else if (d.controls.includes("desktop_dismiss"))
          await cancel("picker");
        else if (d.read === "desktop_rename") await cancel("rename", "cancel");
        else if (d.read === "desktop_recovery")
          await cancel("recovery", "close");
        else if (d.read === "desktop_composition")
          await cancel("composition", "cancel");
        else if (d.read === "desktop_publish") await cancel("publish", "close");
        else assert.fail(id);
        assert.deepEqual(await dialogs(), [], id);
      }

      console.log("dialogCommands OK");
    } else if (scenario === "exportPreview") {
      await call("desktop_open", { path });
      await delay(400);
      await execute("export-note");
      async function until(predicate) {
        let state;
        for (let i = 0; i < 180; i++) {
          state = await call("desktop_publish");
          if (state.error)
            assert.fail(JSON.stringify(state.error).slice(0, 320));
          if (!state.busy && predicate(state)) return state;
          await delay(200);
        }
        assert.fail("Export preview timeout " + state.mode);
      }
      const preview = await until((s) => s.edition?.printable);
      assert.equal(preview.mode, "review");
      assert(preview.actions.includes("pdfPreview"));
      await call("desktop_publish_control", {
        token: preview.token,
        operation: "pdfPreview",
      });
      const proof = await until((s) => s.mode === "pdfPreview");
      console.log(
        proof.edition.pdfPages,
        proof.edition.bytes,
        proof.edition.sheetMatches,
      );
      assert.equal(proof.edition.pdfPage, 1);
      assert.ok(proof.edition.pdfPages >= 1);
      assert.ok(proof.edition.bytes > 0);
      assert.equal(proof.edition.sheetMatches, true);
      await call("desktop_publish_control", {
        token: proof.token,
        operation: "close",
      });

      console.log("exportPreview OK");
    } else if (scenario === "pdfSelection") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.pdf";
      await call("desktop_open_document", { path: doc });
      const nav = (operation, args = {}, fail = false) =>
        call("desktop_pdf_navigate", { path: doc, operation, ...args }, fail);
      const ready = async (check) => {
        for (let i = 0; i < 100; i++) {
          const s = await call("desktop_pdf", { path: doc });
          if (!s.loading && s.viewport && check(s)) return s;
          await delay(80);
        }
        assert.fail("PDF did not settle");
      };
      await ready((s) => s.page === 1);
      await nav("textLayer");
      await ready((s) => s.search && !s.search.pending);
      const layer = await call("desktop_pdf_text", {
        path: doc,
        page: 1,
        format: "page-text",
      });
      await nav("selectText", {
        page: 1,
        start: 0,
        end: 4,
        token: layer.token,
      });
      const selected = await ready((s) => s.search?.selectionPage === 1);
      const useClipboard = isolatedClipboard();
      console.log("Isolated Xvfb clipboard", useClipboard);
      const copied = new Set();
      const check = async (state) => {
        for (const { id, clipboardFormat: format } of state.commands) {
          if (!format || copied.has(id)) continue;
          const { token, text, nextOffset } = await call("desktop_pdf_text", {
            path: doc,
            page: 1,
            format,
          });
          assert(text && nextOffset == null, id);
          const args = { page: 1, token, format };
          await nav("copyClipboard", args, true);
          if (useClipboard) {
            const res = await nav("copyClipboard", {
              ...args,
              overwriteClipboard: true,
            });
            assert.equal(res.copied, true);
            assert.equal(res.bytes, Buffer.byteLength(text));
            assert.equal(readIsolatedClipboard(), text, id);
            console.log("verified", id);
            dispatched.add(id);
          }
          copied.add(id);
        }
      };
      await check(selected);
      await execute("pdf-reveal-selection");
      await ready((s) => s.search?.selectionPage === 1);
      await execute("pdf-clear-selection");
      await ready((s) => !s.search?.selectionPage);
      await nav("selectRegion", {
        page: 1,
        left: 900,
        top: 900,
        right: 6200,
        bottom: 4000,
      });
      await check(await ready((s) => s.rectangle));
      await nav("region");
      await execute("pdf-next-annotation");
      await check(await ready((s) => s.annotation === "10R"));
      await execute("pdf-previous-annotation");
      await ready((s) => s.annotation === "10R");
      assert.equal(copied.size, 14);

      console.log("pdfSelection OK");
    } else if (scenario === "clipboardCommands") {
      await call("desktop_open", { path });
      await delay(400);
      assert(isolatedClipboard());
      await call("desktop_open", { path: "Copy.md" });
      await delay(400);
      const select = async (anchor, head = anchor) =>
        call("desktop_select", {
          token: (await call("desktop_editor")).token,
          anchor,
          head,
        });
      await select(7);
      async function copy(id, expected) {
        await execute(id);
        const actual = readIsolatedClipboard();
        assert.equal(actual, expected, id);
      }
      const original = await readFile(join(root, "Copy.md"), "utf8");

      await copy("copy-path", join(root, "Copy.md"));
      await copy("copy-vault-path", "Copy.md");
      await copy("copy-note-link", "[[Copy]]");
      for (const [id, protocol, fragment] of [
        ["copy-uri", "chekakobs", ""],
        ["copy-obsidian-uri", "obsidian", ""],
        ["copy-section-uri", "chekakobs", "#Top"],
        ["copy-block-uri", "chekakobs", "#^lab"],
        ["copy-section-obsidian-uri", "obsidian", "#Top"],
        ["copy-block-obsidian-uri", "obsidian", "#^lab"],
      ]) {
        await execute(id);
        const url = new URL(readIsolatedClipboard());
        assert.equal(url.protocol, protocol + ":");
        assert.equal(url.host, "open");
        assert.equal(url.searchParams.get("vault"), "Синтетика");
        assert.equal(url.searchParams.get("file"), "Copy.md" + fragment);
      }
      await copy("copy-block-link", "[[Copy#^lab]]");
      await copy("copy-block-embed", "![[Copy#^lab]]");
      await copy("section-copy-body", original.slice(6));
      await copy("section-copy", original);
      await copy("copy-line", "Sample text ^lab\n");
      await select(34);
      await copy("copy-code-block", "let a = 1;\n");
      await select(6, 12);
      await copy("copy-selection", "Sample");
      assert.equal(await readFile(join(root, "Copy.md"), "utf8"), original);
      const editor = () => call("desktop_editor");
      await execute("cut-selection");
      assert.equal(readIsolatedClipboard(), "Sample");
      assert.equal((await editor()).text, original.replace("Sample", ""));
      await execute("paste-plain");
      assert.equal((await editor()).text, original);
      await select(7);
      await execute("cut-line");
      assert.equal(readIsolatedClipboard(), "Sample text ^lab\n");
      assert.equal(
        (await editor()).text,
        original.replace("Sample text ^lab\n", ""),
      );
      for (let i = 0; i < 80; i++) {
        const current = await editor();
        if (!current.saving && !current.dirty) break;
        await delay(100);
      }
      assert.equal(
        await readFile(join(root, "Copy.md"), "utf8"),
        original.replace("Sample text ^lab\n", ""),
      );
      await select(6);
      await execute("paste-clipboard");
      for (let i = 0; i < 80; i++) {
        const current = await editor();
        if (!current.saving && !current.dirty && current.text === original)
          break;
        await delay(100);
      }
      assert.equal((await editor()).text, original);
      assert.equal(await readFile(join(root, "Copy.md"), "utf8"), original);

      console.log("clipboardCommands OK");
    } else if (scenario === "tableSelection") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Table.md" });
      await delay(400);
      const table = () => call("desktop_table");
      const range = async (
        row = 2,
        column = 0,
        endRow = row,
        endColumn = column,
      ) =>
        call("desktop_table_control", {
          token: (await table()).token,
          operation: "select",
          table: 0,
          row,
          column,
          endRow,
          endColumn,
        });
      const act = async (id) => {
        console.log(id);
        await execute("table-" + id);
        return (await table()).selection;
      };
      for (const [id, count] of [
        ["select-row", 3],
        ["select-column", 4],
        ["select-all", 12],
      ]) {
        await range();
        const selected = await act(id);
        assert.equal(selected.cellCount, count, id);
        assert(selected.wholeCells);
      }
      if (isolatedClipboard()) {
        for (const mode of ["", "-text", "-html"]) {
          for (const [scope, expected] of [
            ["-row", "Ada\t1\tY"],
            ["-column", "Name\nBob\nAda\nEve"],
            ["-all", "Name\tQty\tKind\nBob\t2\tX\nAda\t1\tY\nEve\t3\tZ"],
            [mode ? "" : "-cells", "Ada"],
          ]) {
            await range();
            const id = "copy" + scope + mode;
            await act(id);
            assert.equal(readIsolatedClipboard(), expected, id);
            if (mode === "-html") {
              const html = readIsolatedClipboard(true);
              assert(html.includes("<table>"));
              const cells = [
                ...html.matchAll(/<t[dh][^>]*>([^<]*)<\/t[dh]>/g),
              ].map((m) => m[1]);
              assert.deepEqual(cells, expected.split(/[\t\n]/), id);
            }
          }
        }
      }
      assert.equal(await readFile(join(root, "Table.md"), "utf8"), tableText);
      console.log("tableSelection OK");
    } else if (scenario === "tableFill") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Table.md" });
      await delay(400);
      const table = () => call("desktop_table");
      const range = async (
        row = 2,
        column = 0,
        endRow = row,
        endColumn = column,
      ) =>
        call("desktop_table_control", {
          token: (await table()).token,
          operation: "select",
          table: 0,
          row,
          column,
          endRow,
          endColumn,
        });
      const act = async (id) => {
        console.log(id);
        await execute("table-" + id);
        return (await table()).selection;
      };
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      async function undo() {
        await call("desktop_undo", { token: (await clean()).token });
        assert.equal((await clean()).text, tableText);
      }
      for (const [id, first, second] of [
        ["fill-down", "Bob | 2", "Bob | 2"],
        ["fill-up", "Ada | 1", "Ada | 1"],
        ["fill-left", "2 | 2", "1 | 1"],
        ["fill-right", "Bob | Bob", "Ada | Ada"],
        ["clear-cells", " | ", " | "],
        ...(isolatedClipboard() ? [["cut-cells", " | ", " | "]] : []),
      ]) {
        await range(1, 0, 2, 1);
        await act(id);
        const expected = tableText
          .replace("Bob | 2", first)
          .replace("Ada | 1 | Y", second + " | Y");
        if (id === "cut-cells")
          assert.equal(readIsolatedClipboard(), "Bob\t2\nAda\t1");
        assert.equal((await clean()).text, expected, id);
        assert.equal(await readFile(join(root, "Table.md"), "utf8"), expected);
        await undo();
        assert.equal(await readFile(join(root, "Table.md"), "utf8"), tableText);
      }

      console.log("tableFill OK");
    } else if (scenario === "renameCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: moving });
      await delay(400);
      await execute("rename");
      await delay(160);
      const state = () => call("desktop_rename");
      const op = async (operation, args = {}, fail = false) =>
        call(
          "desktop_rename_control",
          { operation, token: (await state()).token, ...args },
          fail,
        );
      const start = await state();
      console.log(start.value, start.inline, start.phase);
      await op("set", { destination: "Moved" });
      await op("plan", { destination: "Moved" });
      for (let i = 0; i < 80; i++) {
        if ((await state()).phase === "review") break;
        await delay(100);
      }
      const r = await state();
      assert.equal(r.phase, "review");
      assert.equal(r.warningCount, 0);
      assert.deepEqual(
        r.items.find((x) => x.kind === "move"),
        { kind: "move", from: moving, to: targetFile },
      );
      assert.equal(r.items.find((x) => x.path === refFile).linkCount, 2);
      await op("apply", { warningCount: 1, policy: "once" }, true);
      await op(
        "apply",
        { warningCount: 0, policy: "once", token: start.token },
        true,
      );
      assert.equal(await readFile(join(root, moving), "utf8"), sourceText);
      await op("apply", { warningCount: 0, policy: "once" });
      async function waitFiles(a, b, expected) {
        for (let i = 0; i < 100; i++) {
          const current = await call("desktop_state");
          if (
            !current.dialogs.length &&
            (await readFile(join(root, refFile), "utf8")) === expected
          )
            break;
          await delay(100);
        }
        assert.equal(await readFile(join(root, refFile), "utf8"), expected);
        assert.equal(await readFile(join(root, a), "utf8"), sourceText);
        await assert.rejects(readFile(join(root, b)), { code: "ENOENT" });
      }
      await waitFiles(
        targetFile,
        moving,
        refText.replaceAll("Source", "Moved"),
      );
      await execute("move-log");
      async function journal() {
        for (let i = 0; i < 80; i++) {
          const j = await call("desktop_undo_log");
          if (j.phase !== "loading") return j;
          await delay(80);
        }
        assert.fail("Journal timeout");
      }
      const log = await journal();
      assert.equal(log.kind, "rename");
      assert.equal(log.phase, "complete");
      assert.equal(log.canUndo, true);
      assert.equal(log.source, moving);
      assert.equal(log.destination, targetFile);
      assert.equal(log.fileCount, 1);
      assert.equal(log.moveCount, 1);
      const file = log.items.find(
        (item) => item.kind === "file" && item.path === refFile,
      ).file;
      const inspect = (operation, args = {}) =>
        call("desktop_undo_control", { operation, token: log.token, ...args });
      await inspect("show", { file });
      let changes;
      for (let n = 0; n < 80; n++) {
        changes = (await journal()).changes;
        if (changes && !changes.pending) break;
        await delay(80);
      }
      assert.equal(changes.pending, false);
      assert.equal(changes.file, file);
      await inspect("versions", { file });
      assert.deepEqual((await journal()).comparison, { file, page: 0 });
      await inspect("show");
      assert.equal((await journal()).comparison, null);
      await execute("undo-move");
      await waitFiles(moving, targetFile, refText);
      console.log("renameCommands OK");
    } else if (scenario === "mergeCommands" || scenario === "extractCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: from });
      await delay(400);
      const read = async (args = {}) => call("desktop_composition", args);
      async function wait(phases, args = {}) {
        let r;
        for (let i = 0; i < 120; i++) {
          r = await read(args);
          if (phases.includes(r.phase)) return r;
          if (r.error) assert.fail(r.error);
          await delay(90);
        }
        assert.fail("compose phase: " + r.phase);
      }
      const op = async (operation, args = {}, fail = false) =>
        call(
          "desktop_composition_control",
          { token: (await read()).token, operation, ...args },
          fail,
        );
      const extract = scenario === "extractCommands";
      if (extract)
        await call("desktop_select", {
          token: (await call("desktop_editor")).token,
          anchor: 10,
          head: 20,
        });
      await execute(extract ? "extract" : "merge-note");
      await wait(["input"]);
      await op("plan", { destination: to, placement: "append" });
      const r = await wait(["review"]);
      assert.equal(r.fileCount, 2);
      assert.equal(r.warningCount, 0);
      assert.equal(r.trashesSource, !extract);
      assert.equal(r.extract, extract);
      assert.equal(r.source, from);
      assert.equal(r.destination, to);
      const fields = {
        source: from,
        destination: to,
        fileCount: 2,
        warningCount: 0,
      };
      await op("apply", { ...fields, fileCount: 1 }, true);
      assert.equal(await readFile(join(root, from), "utf8"), left);
      assert.equal(await readFile(join(root, to), "utf8"), right);
      const { resultToken } = await op("apply", fields);
      assert(resultToken);
      const done = await wait(["applied", "failed"], { resultToken });
      assert.equal(done.phase, "applied");
      assert.equal(
        await readFile(join(root, to), "utf8"),
        right + "\r\n" + (extract ? "Merge this" : left),
      );
      if (extract)
        assert.equal(
          await readFile(join(root, from), "utf8"),
          left.replace("Merge this", "[[To]]"),
        );
      else await assert.rejects(readFile(join(root, from)), { code: "ENOENT" });
      async function undo() {
        await execute("composition-log");
        let log;
        for (let i = 0; i < 80; i++) {
          log = await call("desktop_undo_log");
          if (log.phase !== "loading") break;
          await delay(80);
        }
        assert.equal(log.kind, "composition");
        assert.equal(log.phase, "complete");
        assert.equal(log.canUndo, true);
        await execute("undo-composition");
        for (let i = 0; i < 100; i++) {
          const data = await readFile(join(root, from), "utf8").catch((e) => {
            if (e.code !== "ENOENT") throw e;
            return null;
          });
          if (
            data === left &&
            (await readFile(join(root, to), "utf8")) === right
          )
            return;
          await delay(80);
        }
        assert.fail("Original bytes not restored after undo-composition");
      }
      await undo();
      console.log(scenario, "OK");
    } else if (scenario === "trashRestore" || scenario === "archiveReview") {
      await call("desktop_open", { path });
      await delay(400);
      await execute("duplicate");
      const list = () => require("node:fs/promises").readdir(root);
      let copy;
      for (let i = 0; i < 80; i++) {
        copy = (await list()).find(
          (name) => name !== path && name.endsWith(".md"),
        );
        if (copy) break;
        await delay(80);
      }
      assert(copy);
      assert.equal(await readFile(join(root, copy), "utf8"), text);
      await delay(350);
      await execute("delete");
      const recovery = () => call("desktop_recovery");
      const act = async (operation, args = {}, fail = false) =>
        call(
          "desktop_recovery_control",
          { token: (await recovery()).token, operation, ...args },
          fail,
        );
      const confirm = await recovery();
      assert.equal(confirm.path, copy);
      assert.equal(confirm.canDelete, true);
      await act("confirmDelete", { path }, true);
      const deleted = await act("confirmDelete", { path: copy });
      assert.equal(deleted.revision, confirm.revision);
      assert.equal(deleted.trashed, true);
      assert.equal(deleted.pathStillIndexed, false);
      await assert.rejects(readFile(join(root, copy)), { code: "ENOENT" });
      if (scenario === "archiveReview") {
        assert.deepEqual((await call("desktop_sync_history")).windows, []);
        assert.equal((await call("desktop_clip_rules")).total, 0);
        assert.equal((await call("desktop_conflicts")).total, 0);
        const archive = (operation, args = {}) =>
          call("desktop_archive", { operation, ...args });
        const paths = await archive("paths");
        assert.deepEqual(
          paths.items.map((item) => item.path),
          [copy],
        );
        const versions = await archive("versions", {
          path: copy,
          token: paths.token,
        });
        assert.equal(versions.total, 1);
        const index = versions.items[0].index;
        const preview = await archive("preview", {
          path: copy,
          token: versions.token,
          index,
        });
        assert.equal(preview.nextOffset, null);
        assert(
          preview.items[0].text.includes(
            text
              .replace(/^\uFEFF/, "")
              .trim()
              .split("\r\n")
              .at(-1),
          ),
        );
        const request = {
          path: copy,
          index,
          token: preview.token,
          operation: "restoreCopyAs",
          destination: "Recovered.md",
        };
        await call("desktop_archive_control", request, true);
        await assert.rejects(readFile(join(root, request.destination)), {
          code: "ENOENT",
        });
        await call(
          "desktop_archive_control",
          { ...request, reviewed: true, destination: path },
          true,
        );
        const { lastWrite } = await call("desktop_archive_control", {
          ...request,
          reviewed: true,
        });
        assert.equal(lastWrite.state, "writing");
        let result = lastWrite;
        for (let n = 0; n < 100 && result.state === "writing"; n++) {
          await delay(80);
          result = (await recovery()).lastWrite;
          assert.equal(result.id, lastWrite.id);
        }
        assert.equal(result.state, "saved");
        assert.equal(result.path, request.destination);
        assert.equal(
          await readFile(join(root, request.destination), "utf8"),
          text,
        );
        await assert.rejects(readFile(join(root, copy)), { code: "ENOENT" });
        await call(
          "desktop_archive_control",
          { ...request, reviewed: true, destination: "Replay.md" },
          true,
        );
        await assert.rejects(readFile(join(root, "Replay.md")), {
          code: "ENOENT",
        });
        console.log("archiveReview OK");
      } else {
        await execute("trash");
        await delay(100);
        async function waitPhase(phase) {
          let s;
          for (let i = 0; i < 100; i++) {
            s = await recovery();
            if (s.phase === phase) return s;
            if (s.error) assert.fail(s.error);
            await delay(100);
          }
          assert.fail("Recovery timeout " + s.phase);
        }
        const trash = await waitPhase("list");
        assert.equal(trash.total, 1);
        assert.equal(trash.items[0].path, copy);
        await act("inspect", { index: 0 });
        const preview = await waitPhase("preview");
        assert.equal(preview.path, copy);
        await act("restore", { path: copy });
        await waitPhase("closed");
        assert.ok(
          (await call("desktop_views")).views.some(
            (x) => x.path === copy && x.selectedInGroup,
          ),
        );
        assert.equal(await readFile(join(root, copy), "utf8"), text);
        await execute("trash");
        assert.equal((await waitPhase("list")).total, 0);
        await act("close");
        console.log("trashRestore OK");
      }
    } else if (scenario === "dayCommands") {
      await call("desktop_open", { path });
      await delay(400);
      async function go(id, check) {
        console.log(id);
        await execute(id);
        let active;
        for (let i = 0; i < 80; i++) {
          await delay(80);
          active = (await call("desktop_views")).views.find(
            (x) => x.selectedInGroup,
          )?.path;
          if (active && check(active)) {
            await readFile(join(root, active));
            return active;
          }
        }
        assert.fail(id + " active=" + active);
      }
      const daily = /^\d{4}-\d{2}-\d{2}\.md$/;
      const fresh = await go("new", (x) => x !== path && x.endsWith(".md"));
      const unique = await go(
        "unique-note",
        (x) => x !== fresh && /^\d{12}\.md$/.test(x),
      );
      const now = await go("today", (x) => daily.test(x));
      const previous = await go(
        "previous-day",
        (x) => daily.test(x) && x < now,
      );
      assert.equal(
        Date.parse(now.slice(0, 10)) - Date.parse(previous.slice(0, 10)),
        86400000,
      );
      await go("next-day", (x) => x === now);
      await go("back", (x) => x === previous);
      await go("forward", (x) => x === now);
      assert.equal(await readFile(join(root, unique), "utf8"), "");
      assert.equal(await readFile(join(root, fresh), "utf8"), "");

      console.log("dayCommands OK");
    } else if (scenario === "groupCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const groups = () => call("desktop_groups");
      const layout = () => call("desktop_layouts", { current: true });
      await execute("split-right");
      await delay(200);
      assert.equal((await layout()).dividers[0].orientation, "leftRight");
      await execute("rotate-groups");
      await delay(150);
      assert.equal((await layout()).dividers[0].orientation, "topBottom");
      const group = async () =>
        (await call("desktop_views")).mainGroups.find((g) => g.active).group;
      const active = await group();
      await execute("switch-group");
      assert.notEqual(await group(), active);
      const s = await groups();

      const divider = s.dividers[0];
      const ratio = divider.minRatio;
      assert.notEqual(ratio, 500);
      await call("desktop_group_control", {
        operation: "resize",
        token: s.token,
        divider: 1,
        ratio,
      });
      assert.equal((await layout()).dividers[0].ratio, ratio);
      await execute("balance-groups");
      assert.equal((await layout()).dividers[0].ratio, 500);
      const sync = async () =>
        (await call("desktop_settings")).settings.find(
          (x) => x.key === "syncScroll",
        ).value;
      assert.equal(await sync(), "false");
      await execute("sync-scroll");
      assert.equal(await sync(), "true");
      await execute("sync-scroll");
      assert.equal(await sync(), "false");
      console.log("groupCommands OK");
    } else if (scenario === "linkCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Links.md" });
      await delay(400);
      await call("desktop_select", {
        token: (await call("desktop_editor")).token,
        anchor: 8,
        head: 8,
      });
      const views = () => call("desktop_views");
      for (const [id, count, group, axis] of [
        ["follow-link-beside", 1, 1],
        ["follow-link-split", 2, 2, "leftRight"],
        ["follow-link-below", 3, 3, "topBottom"],
        ["follow-link-window", 4, null],
        ["follow-link", 4, 1],
      ]) {
        console.log(id);
        await execute(id);
        let result, hit;
        for (let i = 0; i < 80; i++) {
          await delay(100);
          result = await views();
          const files = result.views.filter((t) => t.path === "Target.md");
          hit = files.find((t) => t.selectedInGroup && t.group === group);
          if (!result.windowPending && files.length === count && hit) break;
        }
        assert.equal(
          result.views.filter((t) => t.path === "Target.md").length,
          count,
          id,
        );
        assert(hit, id);
        if (axis) {
          const layout = await call("desktop_layouts", { current: true });
          // Dividers address visual positions, not the stable tab group IDs.
          const origin = layout.panes.find((p) => p.selected === "Links.md");
          const opened = layout.panes.find((p) => p.group === 1);
          assert.equal(opened.selected, "Target.md", id);
          assert(
            layout.dividers.some(
              (d) =>
                d.orientation === axis &&
                d.first.includes(origin.visualGroup) &&
                d.second.includes(opened.visualGroup),
            ),
            id,
          );
          const delta = axis === "leftRight" ? 0 : 1;
          assert.equal(
            opened.rect[delta],
            origin.rect[delta] + origin.rect[delta + 2],
            id,
          );
        }
        if (group === null) {
          assert.notEqual(hit.window, "main");
          const window = result.windowStates[hit.window];
          assert.equal(window.allowed, true);
          assert.equal(window.screen, result.windowStates.main.screen);
        }
        const source = result.views.find((t) => t.path === "Links.md");
        await call("desktop_focus_view", { view: source.view });
        await delay(120);
      }
      assert.equal(
        await readFile(join(root, "Links.md"), "utf8"),
        "See [[Target]] for details.",
      );
      console.log("linkCommands OK");
    } else if (scenario === "linkedCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const views = () => call("desktop_views");
      await execute("linked-tab");
      await delay(200);
      assert.ok(
        (await views()).views.some(
          (t) => t.path === path && t.kind === "linked" && t.selectedInGroup,
        ),
      );
      await execute("linked-popout");
      let result;
      for (let i = 0; i < 80; i++) {
        await delay(80);
        result = await views();
        if (
          !result.windowPending &&
          Object.keys(result.windowStates).length === 2
        )
          break;
      }
      const detached = result.views.find(
        (t) => t.path === path && t.kind === "linked" && t.window !== "main",
      );
      assert(detached);
      assert.equal(
        result.windowStates[detached.window].screen,
        result.windowStates.main.screen,
      );
      assert.equal(result.windowStates[detached.window].allowed, true);
      console.log("linkedCommands OK");
    } else if (scenario === "listCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });
      const changes = [
        ["list-continue", "first", 5, 0, "first\n  "],
        ["list-enter", "second", 6, 0, "second\n- "],
        ["list-indent", "- second", 3, 0, "    - second"],
        ["list-outdent", "    - child", 7, 0, "- child"],
        ["list-backspace", "- second", 2, 0, "second"],
        ["renumber-list", "9. second", 3, 0, "8. second"],
        ["delete-line", "Body text\n", 0, 0, ""],
        ["insert-wikilink", "Body", 0, 4, "[[Body]]"],
        ["insert-embed", "Body", 0, 4, "![[Body]]"],
        ["insert-tag", "Body", 0, 4, "#Body"],
        ["remove-link", "[[Topic|Caption]]", 3, 0, "Caption"],
        ["insert-horizontal-rule", "End", 0, 0, "End\n***\n"],
        ["insert-callout", "Body text", 0, 9, "> [!note]\n> Body text"],
        [
          "insert-toc",
          "# Head\n\n",
          7,
          0,
          "# Head\n\n+ [[#Head|Head]]\n    + [[#Head#Second|Second]]\n\n",
        ],
        [
          "insert-base-block",
          "End",
          0,
          0,
          "```base\nviews:\n  - type: table\n    name: Таблица\n    order:\n      - file.name\n```\nEnd",
        ],
      ];
      const start =
        scenario === first && process.argv[3]
          ? changes.findIndex((row) => row[0] === process.argv[3])
          : 0;
      assert(start >= 0);
      for (const [id, before, offset, length, after] of changes.slice(start)) {
        console.log(id);
        const at = initial.indexOf(before);
        assert(at >= 0);
        await select(at + offset, at + offset + length);
        await execute(id);
        const changed = await clean();
        const expected = initial.replace(before, after);
        assert.equal(changed.text, expected, id);
        assert.equal(
          await readFile(join(root, "Edit.md"), "utf8"),
          expected,
          id,
        );
        await call("desktop_undo", { token: changed.token });
        assert.equal((await clean()).text, initial, id);
        assert.equal(
          await readFile(join(root, "Edit.md"), "utf8"),
          initial,
          id,
        );
      }
      console.log("listCommands OK");
    } else if (scenario === "footnoteCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });
      await focusMain("Edit.md");
      await select(7);
      await execute("visit-footnote");
      for (let i = 0; i < 60 && (await editor()).cursor.line !== 3; i++)
        await delay(80);
      assert.equal((await editor()).cursor.line, 3);
      await select(7);
      await execute("select-footnote-labels");
      assert.equal((await editor()).cursor.selectedFragments, 2);
      for (const [id, anchor, head, expected] of [
        ["rename-footnote", 7, 7, initial.replaceAll("[^n]", "[^ref]")],
        [
          "footnote-to-inline",
          7,
          7,
          "Text ^[Description here] and ^[inline note].\n\n",
        ],
        [
          "footnote-to-end",
          17,
          17,
          "Text [^n] and [^1].\n\n[^n]: Description here\n\n[^1]: inline note\n",
        ],
        ["inline-footnote", 0, 4, initial.replace("Text", "^[Text]")],
        [
          "insert-footnote",
          4,
          4,
          initial.replace("Text", "Text[^1]") + "\n[^1]: \n",
        ],
      ]) {
        console.log(id);
        await select(anchor, head);
        if (id === "rename-footnote")
          await call("desktop_editor_command", {
            token: (await editor()).token,
            id,
            text: "ref",
          });
        else await execute(id);
        const result = await clean();
        assert.equal(result.text, expected, id);
        assert.equal(await readFile(join(root, "Edit.md"), "utf8"), expected);
        await call("desktop_undo", { token: result.token });
        assert.equal((await clean()).text, initial);
      }
      await call("desktop_open", { path: "Missing.md" });
      await delay(300);
      await select(7);
      await execute("define-footnote");
      const result = await clean();
      assert.equal(result.text, "Text [^n]\n\n[^n]: \n");
      await call("desktop_undo", { token: result.token });
      assert.equal((await clean()).text, "Text [^n]\n");
      console.log("footnoteCommands OK");
    } else if (scenario === "pasteCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });
      const link = "https://example.invalid/path";
      const checks = [
        [
          "paste-lines",
          { text: "A\nB" },
          initial.replace("Body", "A\nBody\nB"),
        ],
        [
          "paste-plain",
          { text: "Example 🧭" },
          initial.replace("Body", "Example 🧭"),
        ],
        [
          "paste-link",
          { text: link },
          initial.replace("Body", "[Body](" + link + ")"),
        ],
        [
          "paste-html",
          { text: "<strong>Example</strong>" },
          initial.replace("Body", "**Example**"),
        ],
        [
          "rename-heading-local",
          { text: "Renamed" },
          initial.replace("Sample", "Renamed"),
        ],
        [
          "image-size",
          { width: 333, height: 222 },
          initial.replace("|120", "|333x222"),
        ],
        ...[240, 480, 720].map((width) => [
          "image-width-" + width,
          {},
          initial.replace("|120", "|" + width),
        ]),
        ["image-size-reset", {}, initial.replace("|120", "")],
        [
          "attach-file",
          { attachments: ["Lab.pdf"] },
          initial.replace("Body", "![[Lab.pdf]]"),
        ],
      ];
      const start =
        scenario === first && process.argv[3]
          ? checks.findIndex((row) => row[0] === process.argv[3])
          : 0;
      assert(start >= 0);
      for (const [id, args, expected] of checks.slice(start)) {
        console.log(id);
        if (id === "paste-lines") {
          await select(10);
          await execute("cursor-below");
        } else if (id.startsWith("image")) await select(21);
        else if (id.startsWith("rename")) await select(3);
        else await select(10, 14);
        const token = (await editor()).token;
        if (id === "attach-file")
          await call(
            "desktop_editor_command",
            { id, token, attachments: ["missing.pdf"] },
            true,
          );
        await call("desktop_editor_command", { id, token, ...args });
        for (let i = 0; i < 80; i++) {
          const current = await editor();
          if (!current.saving && !current.dirty && current.text === expected)
            break;
          if (current.text !== initial && current.text !== expected) break;
          await delay(80);
        }
        const result = await clean();
        assert.equal(result.text, expected, id);
        assert.equal(await readFile(join(root, "Edit.md"), "utf8"), expected);
        await call("desktop_undo", { token: result.token });
        assert.equal((await clean()).text, initial);
      }
      assert.equal(
        await readFile(join(root, "Lab.pdf"), "utf8"),
        syntheticPdf(),
      );
      console.log("pasteCommands OK");
    } else if (scenario === "graphCommands") {
      await call("desktop_open", { path });
      await delay(400);
      async function ready(window) {
        for (let i = 0; i < 100; i++) {
          const g = await call("desktop_graph", window ? { window } : {});
          if (g.ready && !g.loading) return g;
          await delay(60);
        }
        assert.fail("graph not ready");
      }
      async function act(operation, args = {}, window) {
        const { token } = await ready(window);
        await call("desktop_graph_control", {
          operation,
          token,
          ...(window ? { window } : {}),
          ...args,
        });
        await delay(80);
      }
      await execute("graph");
      await delay(200);
      const g = await ready();
      assert.deepEqual(
        [g.local, g.nodes, g.edges, g.orphans],
        [null, 4, 2, true],
      );
      await act("orphans");
      assert.equal((await ready()).nodes, 3);
      await act("orphans");
      await act("close");
      await delay(120);
      await execute("local-graph");
      await delay(220);
      const l = await ready();
      assert.deepEqual(
        [l.local, l.nodes, l.edges, l.depth, l.incoming],
        [path, 2, 1, 1, true],
      );
      await act("depth", { value: 2 });
      assert.equal((await ready()).nodes, 3);
      await act("close");
      await execute("local-graph-window");
      await delay(500);
      const windows = () => call("desktop_graph", { part: "windows" });
      let popup;
      for (let i = 0; i < 80; i++) {
        const w = await windows();
        if (!w.opening && w.total === 1) {
          popup = w.items[0];
          break;
        }
        await delay(80);
      }
      assert.equal(popup.local, path);
      assert(popup.canDock);
      assert.equal((await ready(popup.window)).local, path);
      await act("close", {}, popup.window);
      for (let i = 0; i < 80 && (await windows()).total; i++) await delay(80);
      assert.equal((await windows()).total, 0);
      console.log("graphCommands OK");
    } else if (scenario === "findCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });
      const find = () => call("desktop_find");
      const act = async (operation, args = {}, fail = false) =>
        call(
          "desktop_find_control",
          { path: "Edit.md", token: (await find()).token, operation, ...args },
          fail,
        );
      for (const [id, count, scope] of [
        ["find-in-note", 3, null],
        ["find-in-selection", 1, "selection"],
        ["replace-in-note", 3, null],
        ["find-in-body", 2, "body"],
      ]) {
        const pos = initial.indexOf("One");
        await select(pos, id === "find-in-selection" ? pos + 14 : pos);
        await execute(id);
        await delay(180);
        const v = await find();
        assert.equal(v.selectionScope?.kind ?? null, scope, id);
        if (id === "replace-in-note") assert(v.replaceMode);
        await act("search", { query: "sample" });
        await delay(150);
        const f = await find();
        assert.equal(f.total, count, id);
        if (id === "find-in-body") {
          const edit = { expectedCount: 2, replacement: "updated" };
          await act("replaceAll", { ...edit, expectedCount: 3 }, true);
          const preview = await act("previewReplaceAll", edit);
          assert.deepEqual(
            [
              preview.matched,
              preview.changed,
              preview.firstLine,
              preview.lastLine,
            ],
            [2, 2, 4, 5],
          );
          assert.equal((await editor()).text, initial);
          await act("replaceAll", edit);
        }
        await act("close");
      }
      const after = await clean();
      assert.equal(
        after.text,
        initial
          .replace("One sample", "One updated")
          .replace("End sample", "End updated"),
      );
      const disk = () => readFile(join(root, "Edit.md"), "utf8");
      assert.equal(
        await disk(),
        "\uFEFF" + after.text.replaceAll("\n", "\r\n"),
      );
      await call("desktop_undo", { token: after.token });
      assert.equal((await clean()).text, initial);
      assert.equal(await disk(), "\uFEFF" + initial.replaceAll("\n", "\r\n"));
      console.log("findCommands OK");
    } else if (scenario === "bookmarksExtra") {
      await call("desktop_open", { path });
      await delay(400);
      const state = () => call("desktop_bookmarks");
      await call("desktop_open", { path: "Copy.md" });
      await delay(400);
      await call("desktop_select", {
        token: (await call("desktop_editor")).token,
        anchor: 8,
        head: 8,
      });
      await execute("tree-select-files");
      await delay(150);
      const tree = () => call("desktop_tree");
      assert.equal((await tree()).selectedCount, 2);
      await execute("tree-move-files");
      await delay(200);
      const r = await call("desktop_rename");
      assert.equal(r.selectedRoots, 2);
      assert.equal(r.phase, "input");
      await call("desktop_rename_control", {
        operation: "cancel",
        token: r.token,
      });
      await execute("tree-clear-selection");
      assert.equal((await tree()).selectedCount, 0);
      await execute("tree-select-files");
      await delay(120);
      const action = async (operation, args = {}) =>
        call("desktop_bookmark_control", {
          operation,
          token: (await state()).token,
          ...args,
        });
      for (const [id, count, kind] of [
        ["bookmark-selection", 2, null],
        ["bookmark-tabs", 2, "file"],
        ["bookmark-heading", 1, "heading"],
        ["bookmark-block", 1, "block"],
      ]) {
        console.log(id);
        await execute(id);
        await delay(140);
        const s = await state();
        assert.equal(s.form.count, count);
        if (!kind) {
          await action("cancel");
          assert.equal((await state()).total, 0);
          continue;
        }
        if (count === 1) await action("set", { title: id });
        await action("apply", { reviewed: true });
        const saved = await state();
        assert.equal(saved.total, s.total + count);
        assert.equal(
          saved.items.filter((i) => i.target.kind === kind).length,
          count,
        );
      }
      console.log("bookmarksExtra OK");
    } else if (scenario === "tableShape") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Table.md" });
      await delay(400);
      const table = () => call("desktop_table");
      const range = async (
        row = 2,
        column = 0,
        endRow = row,
        endColumn = column,
      ) =>
        call("desktop_table_control", {
          token: (await table()).token,
          operation: "select",
          table: 0,
          row,
          column,
          endRow,
          endColumn,
        });
      const act = async (id) => {
        console.log(id);
        await execute("table-" + id);
        return (await table()).selection;
      };
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      async function undo() {
        await call("desktop_undo", { token: (await clean()).token });
        assert.equal((await clean()).text, tableText);
      }

      const pick = async (n) =>
        call("desktop_select", {
          token: (await clean()).token,
          anchor: n,
          head: n,
        });
      async function checkText(expected) {
        assert.equal((await clean()).text, expected);
        assert.equal(await readFile(join(root, "Table.md"), "utf8"), expected);
      }
      await pick(tableText.indexOf("Eve") + 1);
      const added = await act("next-down");
      assert.deepEqual([added.activeRow, added.activeColumn], [4, 0]);
      await checkText(tableText + "\n|  |  |  |");
      await undo();
      await pick(tableText.indexOf("Eve") + 1);
      await act("cell-break");
      await checkText(tableText.replace("Eve", "E<br>ve"));
      await undo();
      await range();
      await act("align-right");
      await checkText(tableText.replace("---", "---:"));
      await range();
      await act("align-default");
      await checkText(tableText);
      for (const cmd of ["insert", "size"]) {
        await pick(tableText.indexOf("Eve"));
        await act("delete");
        await checkText("");
        await pick(0);
        await execute("table-" + cmd);
        if (cmd === "size") {
          await delay(200);
          const e = await editor();
          assert.equal(e.tablePicker.valid, true);
          await call("desktop_insert_table", {
            token: e.token,
            rows: 2,
            columns: 4,
          });
        }
        await checkText(
          cmd === "size"
            ? "|  |  |  |  |\n| --- | --- | --- | --- |\n|  |  |  |  |"
            : "|  |  |\n| --- | --- |\n|  |  |",
        );
        await call("desktop_undo", { token: (await clean()).token });
        await checkText("");
        await undo();
      }
      if (isolatedClipboard()) {
        await range(1, 2);
        await act("copy-cells");
        assert.equal(readIsolatedClipboard(), "X");
        for (const [cmd, name, qty] of [
          ["replace", "X", "X"],
          ["prepend", "XAda", "X1"],
          ["append", "AdaX", "1X"],
        ]) {
          await range(2, 0, 2, 1);
          await act(cmd + "-text");
          await checkText(tableText.replace("Ada | 1", name + " | " + qty));
          await undo();
        }
      }
      console.log("tableShape OK");
    } else if (scenario === "blockCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });

      for (const [id, part, value] of [
        ["select-code-block", "let", "```js\nlet x = 1;\n```"],
        ["callout-select", "Tip body", "tip"],
        ["code-language", "let", "js"],
        ["edit-link-caption", "Caption", "Caption"],
        ["edit-link", "Caption", "Alpha"],
      ]) {
        await select(initial.indexOf(part) + 1);
        await execute(id);
        const e = await editor();
        assert.deepEqual(
          e.selections,
          [
            {
              anchor: initial.lastIndexOf(value),
              head: initial.lastIndexOf(value) + value.length,
            },
          ],
          id,
        );
        assert.equal(e.text, initial);
      }
      const one = initial.indexOf("## One"),
        two = initial.indexOf("## Two");
      const swapped =
        initial.slice(0, one) +
        initial.slice(two) +
        "\n" +
        initial.slice(one, two - 1);
      for (const [cmd, pos] of [
        ["up", two],
        ["down", one],
      ]) {
        await select(pos + 4);
        await execute("section-move-" + cmd);
        assert.equal((await clean()).text, swapped);
        assert.equal(await readFile(join(root, "Edit.md"), "utf8"), swapped);
        await call("desktop_undo", { token: (await clean()).token });
        assert.equal((await clean()).text, initial);
      }
      await select(one + 4);
      await execute("rename-heading");
      const read = async (args = {}) => call("desktop_composition", args);
      async function wait(phase, args = {}) {
        for (let i = 0; i < 120; i++) {
          const r = await read(args);
          if (r.phase === phase) return r;
          if (r.error || r.phase === "failed") assert.fail(r.error || r.phase);
          await delay(90);
        }
        assert.fail("Heading timeout: " + phase);
      }
      const op = async (operation, args = {}, fail = false) =>
        call(
          "desktop_composition_control",
          { token: (await read()).token, operation, ...args },
          fail,
        );
      assert.equal((await wait("input")).previousHeadingTitle, "One");
      await op("search", { query: "First section" });
      await op("planHeading");
      const review = await wait("review");

      assert.equal(review.placement, "renameHeading");
      assert.equal(review.headingLine, 5);
      assert.equal(review.headingTitle, "First section");
      assert.equal(review.fileCount, 2);
      assert.equal(review.detailCount, 1);
      assert.equal(review.warningCount, 0);
      const args = {
        source: "Edit.md",
        destination: "Edit.md",
        fileCount: 2,
        warningCount: 0,
      };
      await op("apply", { ...args, fileCount: 1 }, true);
      const ref = () => readFile(join(root, "Ref.md"), "utf8");
      assert.equal(await ref(), "\uFEFF[[Edit#One|Jump]]\r\n");
      assert.equal(await readFile(join(root, "Edit.md"), "utf8"), initial);
      const { resultToken } = await op("apply", args);
      assert(resultToken);
      await wait("applied", { resultToken });
      assert.equal(await ref(), "\uFEFF[[Edit#First section|Jump]]\r\n");
      assert.equal(
        await readFile(join(root, "Edit.md"), "utf8"),
        initial.replace("## One", "## First section"),
      );
      console.log("blockCommands OK");
    } else if (scenario === "deckCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Deck.md" });
      await delay(400);
      const key = "alwaysUpdateLinks";
      const value = async () =>
        (await call("desktop_settings")).settings.find((x) => x.key === key)
          .value;
      if ((await value()) === "false")
        await call("desktop_set_setting", {
          key,
          expected: "false",
          value: "true",
        });
      assert.equal(await value(), "true");
      await execute("ask-links");
      assert.equal(await value(), "false");
      await execute("document-backlinks");
      await delay(550);
      const footer = await call("desktop_backlinks", { surface: "footer" });
      assert.equal(footer.path, "Deck.md");
      assert.equal(footer.matches, 1);
      assert.equal(footer.items[0].source, "Source.md");
      await execute("document-backlinks");
      await call("desktop_backlinks", { surface: "footer" }, true);
      await execute("linked-backlinks");
      await delay(300);
      const panels = await call("desktop_linked_panels");
      assert.equal(panels.items[0].path, "Deck.md");
      assert(panels.items[0].visible);
      await execute("slides");
      await delay(250);
      const read = () => call("desktop_slides");
      const op = async (operation, args = {}) => {
        await call("desktop_slide_control", {
          token: (await read()).token,
          operation,
          ...args,
        });
        await delay(140);
        return read();
      };
      const first = await read();
      assert.equal(first.count, 3);
      assert.equal(first.items.find((i) => i.heading === 1).text, "First");
      assert.equal(
        (await op("next")).items.find((i) => i.heading === 1).text,
        "Second",
      );
      await call(
        "desktop_slide_control",
        { token: first.token, operation: "next" },
        true,
      );
      assert.equal((await op("overview")).phase, "overview");
      assert.equal((await op("highlight", { number: 3 })).highlightedNumber, 3);
      assert.equal(
        (await op("openHighlighted")).items.find((i) => i.heading === 1).text,
        "Third",
      );
      assert.equal((await op("close")).phase, "closed");
      console.log("deckCommands OK");
    } else if (scenario === "stackCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const state = () => call("desktop_state");
      await execute("menu");
      assert((await state()).tabMenuOpen);
      assert(
        (await call("desktop_tab_menu")).items.some(
          (x) => x.id === "pin" && x.canExecute,
        ),
      );
      await execute("menu");
      assert.equal((await state()).tabMenuOpen, false);
      await execute("quick-file-menu");
      const picker = await call("desktop_picker");
      assert.equal(picker.fileMenuPath, path);
      assert.equal(picker.fileMenuStale, false);
      await call("desktop_dismiss", { token: picker.token });
      assert.equal((await state()).pickerOpen, false);
      await execute("settings");
      const pref = await call("desktop_preferences");
      assert(pref.open && pref.pages.length);
      await call("desktop_preferences_control", {
        operation: "close",
        token: pref.token,
      });
      assert(!(await state()).dialogs.some((x) => x.kind === "preferences"));
      const panels = () => call("desktop_panels");
      await execute("stack-tabs");
      await delay(200);
      assert((await panels()).stacked);
      let n = 0;
      for (; n < 64; n++) {
        await call("desktop_open", { path: "Stack" + n + ".md" });
        await delay(160);
        if (
          n >= 14 &&
          n % 4 === 2 &&
          (await panels()).mainStacks[0].hiddenLeft >= 4
        )
          break;
      }
      assert(n < 64);
      const middle = "Stack" + Math.floor(n / 2) + ".md";
      await call("desktop_open", { path: middle });
      await delay(300);
      const start = (await panels()).stackRange;
      assert(start.start > 0);
      for (const [cmd, shift] of [
        ["pan-stack-left", -1],
        ["pan-stack-right", 0],
        ["pan-stack-left", -1],
        ["center-stack", 0],
      ]) {
        await execute(cmd);
        await delay(170);
        const range = (await panels()).stackRange;
        assert.equal(range.start, start.start + shift);
        assert.equal(range.end, start.end + shift);
        assert.equal(range.active, start.active);
        assert.equal((await call("desktop_editor")).path, middle);
      }
      await execute("stack-tabs");
      assert.equal((await panels()).stacked, false);
      console.log("stackCommands OK");
    } else if (scenario === "tsvCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const markdown =
        "| Item | Qty |\n| --- | --- |\n| Bob | 2 |\n| Ada | 1 |";
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });

      await select(0, initial.length);
      await execute("table-convert-tsv");
      assert.equal((await clean()).text, markdown);
      assert.equal(await readFile(join(root, "Edit.md"), "utf8"), markdown);
      await call("desktop_undo", { token: (await clean()).token });
      assert.equal((await clean()).text, initial);
      if (isolatedClipboard()) {
        await select(0, initial.length);
        await execute("copy-selection");
        assert.equal(readIsolatedClipboard(), initial);
        await call("desktop_open", { path: "Empty.md" });
        await delay(400);
        await execute("table-paste-new");
        assert.equal((await clean()).text, markdown);
        assert.equal(await readFile(join(root, "Empty.md"), "utf8"), markdown);
        await call("desktop_undo", { token: (await clean()).token });
        assert.equal((await clean()).text, "");
        await call("desktop_open", { path: "Table.md" });
        await delay(400);
        const table = () => call("desktop_table");
        const range = async (
          row = 2,
          column = 0,
          endRow = row,
          endColumn = column,
        ) =>
          call("desktop_table_control", {
            token: (await table()).token,
            operation: "select",
            table: 0,
            row,
            column,
            endRow,
            endColumn,
          });
        const act = async (id) => {
          console.log(id);
          await execute("table-" + id);
          return (await table()).selection;
        };
        for (const id of ["paste-cells", "paste-transposed", "repeat-cells"]) {
          await range(1, 0, 1, 1);
          await act("copy-cells");
          assert.equal(readIsolatedClipboard(), "Bob\t2");
          if (id === "paste-cells") await range(2, 0, 2, 1);
          else if (id === "paste-transposed") await range(2, 0, 3, 0);
          else await range(2, 0, 3, 1);
          await act(id);
          const after = await clean();
          const expected =
            id === "paste-transposed"
              ? tableText.replace("Ada", "Bob").replace("Eve", "2")
              : tableText
                  .replace("Ada | 1", "Bob | 2")
                  .replace(
                    "Eve | 3",
                    id === "repeat-cells" ? "Bob | 2" : "Eve | 3",
                  );
          assert.equal(after.text, expected, id);
          assert.equal(
            await readFile(join(root, "Table.md"), "utf8"),
            expected,
          );
          await call("desktop_undo", { token: after.token });
          assert.equal((await clean()).text, tableText);
        }
      }
      console.log("tsvCommands OK");
    } else if (scenario === "clockCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });

      for (const cmd of ["date", "time"]) {
        const stamp = () => {
          const t = new Date(),
            pad = (v) => String(v).padStart(2, "0");
          return cmd === "date"
            ? [t.getFullYear(), pad(t.getMonth() + 1), pad(t.getDate())].join(
                "-",
              )
            : pad(t.getHours()) + ":" + pad(t.getMinutes());
        };
        await select(0);
        const before = stamp();
        await execute(cmd);
        const s = await editor();
        assert(
          [before, stamp()].some((v) => s.text === v + initial),
          s.text,
        );
        await execute("save");
        const end = await clean();
        assert.equal(end.save.phase, "clean");
        assert.equal(end.save.baseRevision, end.save.bufferRevision);
        assert.equal(await readFile(join(root, "Edit.md"), "utf8"), s.text);
        await call("desktop_undo", { token: end.token });
        assert.equal((await clean()).text, initial);
      }
      async function recent() {
        await execute("quick");
        await delay(200);
        const p = await call("desktop_picker");
        assert.equal(p.rows.length, 2);
        await call("desktop_dismiss", { token: p.token });
        return p.rows.map((r) => r.label.trim()).sort();
      }
      const labels = await recent();
      await execute("clear-recent-documents");
      const after = await recent();
      assert.deepEqual(after, ["Edit", "План"]);
      assert(
        labels.every(
          (x, i) => x.startsWith(after[i]) && x.length > after[i].length,
        ),
      );
      await execute("close-others");
      await delay(200);
      await execute("close");
      await delay(200);
      assert.equal((await call("desktop_state")).total, 0);
      await execute("random-note");
      await delay(400);
      assert(["Edit.md", path].includes((await editor()).path));
      assert.equal((await call("desktop_state")).total, 1);
      console.log("clockCommands OK");
    } else if (scenario === "indexCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const state = async () => (await call("desktop_state")).indexEvents;
      async function until(fn) {
        let s;
        for (let i = 0; i < 220; i++) {
          s = await state();
          if (fn(s)) return s;
          await delay(100);
        }
        assert.fail(JSON.stringify(s));
      }
      const before = await until((s) => s.canRefresh);
      assert.equal(before.failed, false);
      await execute("refresh-index");
      const scanned = await until(
        (s) => s.scans > before.scans && s.canRefresh && !s.scanning,
      );
      assert.equal(scanned.failed, false);
      await execute("rebuild-search-index");
      await execute("cancel-search-index");
      const cancelled = await until((s) => s.searchBuild.canStart);
      assert.equal(cancelled.failed, false);
      assert.equal(cancelled.searchBuild.state, "cancelled");
      await execute("rebuild-search-index");
      const done = await until((s) => s.searchBuild.canStart);
      assert.equal(done.failed, false);
      assert(scanned.resets > before.resets);
      assert.equal(done.searchBuild.state, "complete");
      assert.equal(done.searchBuild.progress.unreadable, 0);
      assert.equal(done.notes, 129);
      assert.equal(done.searchStats.indexed, 129);
      const e = await call("desktop_editor");
      const at = e.text.indexOf("#работа") + 2;
      assert(at > 1);
      await call("desktop_select", { token: e.token, anchor: at, head: at });
      await execute("search-cursor-tag");
      const query = "tag:#работа/тест";
      let results;
      for (let i = 0; i < 100; i++) {
        await delay(100);
        results = await call("desktop_search");
        if (results.state === "ready") break;
      }
      assert.equal(results.query, query);
      assert.equal(results.total, 1);
      assert.equal(results.items[0].count, 1);
      await execute("bookmark-search");
      const s = await call("desktop_bookmarks");
      assert.equal(s.form.count, 1);
      await call("desktop_bookmark_control", {
        operation: "apply",
        token: s.token,
        reviewed: true,
      });
      const saved = (await call("desktop_bookmarks")).items[0].target;
      assert.equal(saved.kind, "search");
      assert.equal(saved.query, query);
      await execute("toggle-cursor-tag");
      await delay(200);
      assert.equal((await call("desktop_search")).query, "");
      console.log("indexCommands OK");
    } else if (scenario === "pdfEntry") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.pdf";
      await call("desktop_open_document", { path: doc });
      const read = () => call("desktop_pdf", { path: doc });
      async function ready(predicate) {
        let state;
        for (let i = 0; i < 120; i++) {
          state = await read();
          assert(!state.error);
          if (!state.loading && state.viewport && predicate(state))
            return state;
          await delay(100);
        }
        assert.fail(
          "PDF page " +
            state.page +
            " zoom " +
            state.zoomPercent +
            " editing " +
            state.editingPage +
            "/" +
            state.editingZoom,
        );
      }
      const act = (operation, token, fields = {}, fail = false) =>
        call(
          "desktop_pdf_navigate",
          { path: doc, operation, token, ...fields },
          fail,
        );
      await ready((s) => s.pages === 3 && s.page === 1);
      await execute("pdf-go-to-page");
      const page = await ready((s) => s.editingPage && s.entryToken);
      assert(!page.editingZoom);
      await act("submitEntry", page.entryToken, { page: 4 }, true);
      await act("submitEntry", page.entryToken, { zoomPercent: 130 }, true);
      assert.equal((await read()).page, 1);
      await act("submitEntry", page.entryToken, { page: 2 });
      await ready((s) => !s.editingPage && s.page === 2);
      await execute("pdf-go-to-page");
      const reopened = await ready((s) => s.editingPage && s.entryToken);
      assert.notEqual(reopened.entryToken, page.entryToken);
      await act("cancelEntry", page.entryToken, {}, true);
      await act("cancelEntry", reopened.entryToken);
      await ready((s) => !s.editingPage && s.page === 2 && !s.entryToken);
      await execute("pdf-zoom-percent");
      const zoom = await ready((s) => s.editingZoom && s.entryToken);
      await act("submitEntry", zoom.entryToken, { page: 1 }, true);
      await act("submitEntry", zoom.entryToken, { zoomPercent: 137 });
      await ready((s) => !s.editingZoom && s.zoomPercent === 137);
      await execute("pdf-zoom-percent");
      const again = await ready((s) => s.editingZoom && s.entryToken);
      await act("submitEntry", zoom.entryToken, { zoomPercent: 150 }, true);
      await act("cancelEntry", again.entryToken);
      await ready(
        (s) => !s.editingZoom && !s.entryToken && s.zoomPercent === 137,
      );
      await execute("pdf-first-page");
      await ready((s) => s.page === 1);
      assert.equal(await readFile(join(root, doc), "utf8"), syntheticPdf());
      console.log("pdfEntry OK");
    } else if (scenario === "popoutCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await execute("popout");
      await delay(600);
      const views = () => call("desktop_views");
      const before = await views();
      const item = before.views.find(
        (v) => v.window !== "main" && v.path === path,
      );
      assert(item?.view && item.kind === "note");
      assert(before.windowStates[item.window].allowed);
      assert.equal(
        before.windowStates[item.window].screen,
        before.windowStates.main.screen,
      );
      await call("desktop_execute", { view: item.view, id: "close-window" });
      await delay(400);
      const result = await views();
      assert.deepEqual(Object.keys(result.windowStates), ["main"]);
      assert(result.views.some((t) => t.path === path && t.window === "main"));
      await call(
        "desktop_execute",
        { view: item.view, id: "close-window" },
        true,
      );
      assert((await views()).windowStates.main);
      console.log("popoutCommands OK");
    } else if (scenario === "attachmentCommands") {
      await call("desktop_open", { path });
      await delay(400);
      for (const name of ["A.pdf", "B.pdf"]) {
        await call("desktop_open_document", { path: name });
        await delay(600);
      }
      const views = () => call("desktop_views");

      const size = {};
      for (const axis of ["right", "down"]) {
        await execute("spread-files-" + axis);
        await delay(400);
        const s = await views();
        assert.equal(s.mainGroups.length, 2);
        const a = s.views.find((v) => v.path === "A.pdf" && v.visible);
        const b = s.views.find((v) => v.path === "B.pdf" && v.visible);
        assert(a && b);
        assert.notEqual(a.group, b.group);
        let current;
        for (let n = 0; n < 100; n++) {
          current = await call("desktop_pdf", { path: "B.pdf" });
          if (!current.loading && current.viewport?.size?.every((x) => x > 0))
            break;
          await delay(80);
        }
        assert(
          current.viewport?.size && !current.loading,
          "PDF did not lay out after split " + axis,
        );
        size[axis] = current.viewport.size;
        await execute("merge-groups");
        await delay(300);
        assert.equal((await views()).mainGroups.length, 1);
      }
      assert(
        size.right[0] < size.down[0] && size.right[1] > size.down[1],
        JSON.stringify(size),
      );
      console.log("attachmentCommands OK");
    } else if (scenario === "canvasGroupCommands") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Group.canvas";
      const source = await readFile(join(root, doc), "utf8");
      await call("desktop_open_document", { path: doc });
      const read = () => call("desktop_canvas", { path: doc });
      let c = await read();
      for (let i = 0; i < 100 && !c.viewport; i++) {
        await delay(80);
        c = await read();
      }
      assert(c.viewport);
      await execute("canvas-jump-group");
      c = await read();
      assert.equal(c.groupJump.count, 1);
      assert.match(c.groupJump.items[0].label, /Lab group/);
      await call("desktop_canvas_options", {
        path: doc,
        revision: c.revision,
        operation: "groupChoose",
        token: c.groupJump.token,
        groupIndex: c.groupJump.items[0].groupIndex,
      });
      c = await read();
      assert.equal(c.primaryNodeId, "g");
      assert.equal(c.groupJump.open, false);
      await execute("canvas-export-image");
      c = await read();
      assert(c.options.pngExport.pixels.every((x) => x > 0));
      const option = async (
        operation,
        token = c.options.token,
        fail = false,
      ) => {
        await call(
          "desktop_canvas_options",
          { path: doc, revision: c.revision, operation, token },
          fail,
        );
        c = await read();
      };
      const old = c.options.token;
      await option("pngPrivacy");
      assert.equal(c.options.pngExport.privacy, true);
      await option("pngCancel", old, true);
      await option("pngZoom");
      assert.equal(c.options.pngExport.zoomPercent, 25);
      await option("pngCancel");
      assert.equal(c.options.open, false);
      assert.equal(await readFile(join(root, doc), "utf8"), source);
      console.log("canvasGroupCommands OK");
    } else if (scenario === "templateCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });
      const args = {
        section: "templates",
        source: JSON.stringify({ folder: "Templates" }),
      };
      const preview = await call("desktop_journal_settings", args);
      assert(preview.canSave);
      await call("desktop_save_journal_settings", {
        ...args,
        token: preview.token,
        reviewed: true,
      });
      await select(0);
      await execute("templates");
      await delay(200);
      const p = await call("desktop_picker");
      assert.equal(p.rows[0].path, "Templates/Body.md");
      assert.equal(p.rows[0].target, "Edit.md");
      await call("desktop_choose", { index: 0, token: p.token });
      await delay(200);
      const inserted = await clean();
      assert.equal(inserted.text, "## Edit / Lab\n" + initial);
      assert.equal(
        await readFile(join(root, "Edit.md"), "utf8"),
        inserted.text,
      );
      assert.equal(
        await readFile(join(root, "Templates", "Body.md"), "utf8"),
        "## {{title}} / Lab\n",
      );
      await call("desktop_undo", { token: inserted.token });
      assert.equal((await clean()).text, initial);
      console.log("templateCommands OK");
    } else if (scenario === "recorderCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });

      assert(
        isolatedClipboard() &&
          process.env.PULSE_SERVER === "unix:/tmp/sound/socket" &&
          !require("node:fs").existsSync("/dev/snd"),
      );
      const info = () => call("desktop_recorder");
      if (!(await info()).enabled)
        await call("desktop_set_setting", {
          key: "recorder",
          expected: "false",
          value: "true",
        });
      await select(0);

      const scan = {
        token: (await info()).microphones.token,
        operation: "scan",
      };
      await call("desktop_recorder_input", scan);
      let inputs;
      for (let n = 0; n < 100; n++) {
        inputs = (await info()).microphones;
        if (!inputs.pending) break;
        await delay(80);
      }
      assert.equal(inputs.pending, false);
      assert.notEqual(inputs.token, scan.token);
      await call("desktop_recorder_input", scan, true);
      await call("desktop_recorder_input", {
        token: inputs.token,
        operation: "system",
      });
      assert.equal((await info()).microphones.selected, null);
      for (const format of ["flac", "wav"]) {
        const { formatToken: token, canSetFormat } = await info();
        assert(canSetFormat);
        await call("desktop_recorder_format", { token, format });
        assert.equal((await info()).outputFormat, format);
        await call("desktop_recorder_format", { token, format }, true);
      }
      await execute("record-start");
      await delay(4000);
      const playing = await info();

      assert.equal(playing.phase, "recording");
      assert(playing.frames > 0);
      await execute("record-pause");
      await delay(650);
      const paused = await info();
      assert.equal(paused.phase, "paused");
      const fs = require("node:fs");
      function drafts(d) {
        return fs
          .readdirSync(d, { withFileTypes: true })
          .flatMap((f) =>
            f.isDirectory()
              ? drafts(join(d, f.name))
              : f.isFile() && /^draft-.*\.wav$/.test(f.name)
                ? [join(d, f.name)]
                : [],
          );
      }
      const files = drafts(profile);
      assert.equal(files.length, 1);
      const draft = await readFile(files[0]);
      await execute("record-resume");
      await delay(700);
      assert((await info()).frames > paused.frames);
      await execute("record-cancel");
      await delay(300);
      assert.equal((await info()).phase, "idle");
      assert(!fs.existsSync(files[0]));
      assert.equal((await clean()).text, initial);
      await writeFile(
        files[0],
        Buffer.concat([draft, Buffer.from([1, 2, 3])]),
        { flag: "wx" },
      );
      await execute("record-recover");
      await delay(400);
      const recovered = await info();

      assert.equal(recovered.phase, "pending");
      assert.equal(recovered.frames, paused.frames);
      await execute("record-stop");
      await delay(800);
      const end = await clean();

      assert.equal(recovered.recoveredTailBytes, 3);
      const wav = fs.readdirSync(root).find((f) => f.endsWith(".wav"));
      assert(wav);
      assert.equal(end.text, initial + "\n![[" + wav + "]]\n");
      const bytes = await readFile(join(root, wav));
      assert.equal(bytes.length, draft.length);
      assert(bytes.subarray(44).every((b) => b === 0));
      await call("desktop_open_document", { path: wav });
      await delay(400);
      const player = () => call("desktop_playback");

      let active = await player();
      for (let i = 0; i < 80 && active.state !== "playing"; i++) {
        await delay(60);
        active = await player();
      }
      assert.equal(active.state, "playing");
      assert.equal(active.path, wav);
      assert.equal(active.endFrame, paused.frames);
      await execute("audio-pause");
      const frozen = await player();
      assert(frozen.paused);
      for (const percent of [37, frozen.volumePercent]) {
        await call("desktop_playback_control", {
          operation: "volume",
          path: wav,
          session: (await player()).session,
          percent,
        });
        const current = await player();
        assert.equal(current.volumePercent, percent);
        assert.equal(current.frame, frozen.frame);
        assert(current.paused);
      }
      await execute("audio-copy-time");
      const ms = Math.floor((frozen.frame * 1000) / frozen.framesPerSecond);
      const stamp =
        Math.floor(ms / 1000) + "." + String(ms % 1000).padStart(3, "0");
      assert(
        readIsolatedClipboard().startsWith("[[" + wav + "#t=" + stamp + "|"),
      );
      await execute("audio-pause");
      assert.equal((await player()).paused, false);
      await execute("audio-stop");
      assert.equal((await player()).state, "idle");

      console.log("recorderCommands OK");
    } else if (scenario === "pairedCommands") {
      await call("desktop_open", { path });
      await delay(400);
      for (const redo of [false, true]) {
        const from = redo ? "Again.md" : "Edit.md",
          to = redo ? "Second.md" : "Target.md";
        await call("desktop_open", { path: from });
        await delay(400);
        const editor = () => call("desktop_editor");
        async function clean() {
          for (let i = 0; i < 80; i++) {
            const s = await editor();
            if (!s.dirty && !s.saving) return s;
            await delay(100);
          }
          assert.fail("autosave");
        }
        const initial = (await clean()).text;
        const select = async (anchor, head = anchor) =>
          call("desktop_select", {
            token: (await editor()).token,
            anchor,
            head,
          });
        await focusMain(from);
        await select(initial.indexOf("]]"));
        const read = () => call("desktop_link_completions");
        const action = async (operation, args = {}, fail = false) => {
          const { token, path, revision } = await read();
          return call(
            "desktop_link_completion_control",
            { operation, token, path, revision, ...args },
            fail,
          );
        };
        await action("open");
        let s;
        for (let i = 0; i < 80; i++) {
          s = await read();
          if (!s.pending && s.items.length) break;
          await delay(70);
        }
        assert(s.items[0].writesPair);
        const { index, destination, target } = s.items[0];
        const pick = { index, destination, target };
        const preview = await action("preview", pick);
        assert.equal(destination, to);
        assert.equal(preview.marker.path, to);
        assert(preview.marker.text.includes("^"));
        const source = () => readFile(join(root, from), "utf8");
        const ref = () => readFile(join(root, to), "utf8");
        const original = "\uFEFF# Lab\r\n\r\nNeedle body.\r\n";
        const marked = original.replace(
          "body.",
          "body. ^" + target.split("^")[1],
        );
        const linked = "See [[" + target + "]]";
        assert.equal(await ref(), original);
        await action("accept", { ...pick, review: preview.review });
        assert.equal((await clean()).pairedUndoDestination, to);
        assert.equal(await source(), linked);
        assert.equal(await ref(), marked);
        if (redo) {
          await call("desktop_undo", { token: (await editor()).token });
          assert.equal((await clean()).pairedRedoDestination, to);
          assert.equal(await source(), initial);
          assert.equal(await ref(), original);
        }
        const id = redo ? "redo-link-only" : "undo-link-only";
        await call("desktop_editor_command", {
          id,
          token: (await editor()).token,
        });
        const result = await clean();
        assert.equal(result.pairedUndoDestination, null);
        assert.equal(result.pairedRedoDestination, null);
        assert.equal(result.text, redo ? linked : initial);
        assert.equal(await source(), result.text);
        assert.equal(await ref(), redo ? original : marked);
      }
      console.log("pairedCommands OK");
    } else if (scenario === "webCommands") {
      await call("desktop_open", { path });
      await delay(400);
      await execute("reveal-tree");
      await delay(200);
      const tree = await call("desktop_tree");
      assert(tree.visible);
      assert.equal(tree.cursor, path);
      assert.equal(tree.active, path);
      const web = (await call("desktop_settings")).settings.find(
        (v) => v.key === "web",
      );
      if (web.value === "false")
        await call("desktop_set_setting", {
          key: "web",
          expected: web.value,
          value: "true",
        });
      await execute("web-viewer");
      await delay(180);

      assert(
        (await call("desktop_state")).dialogs.some((d) => d.kind === "web"),
      );
      const picker = await call("desktop_picker");
      await call("desktop_dismiss", { token: picker.token });
      assert(!(await call("desktop_state")).pickerOpen);
      if (isolatedClipboard()) {
        await call("desktop_open", { path: "Edit.md" });
        await delay(400);
        const editor = () => call("desktop_editor");
        async function clean() {
          for (let i = 0; i < 80; i++) {
            const s = await editor();
            if (!s.dirty && !s.saving) return s;
            await delay(100);
          }
          assert.fail("autosave");
        }
        const initial = (await clean()).text;
        const select = async (anchor, head = anchor) =>
          call("desktop_select", {
            token: (await editor()).token,
            anchor,
            head,
          });

        const revision = (await clean()).save.baseRevision;
        async function copy(txt) {
          await call("desktop_open", { path: "Scratch.md" });
          await delay(300);
          const s = await clean();
          await call("desktop_edit", {
            token: s.token,
            offset: 0,
            before: s.text,
            after: txt,
          });
          const saved = await clean();
          assert.equal(saved.text, txt);
          await select(0, txt.length);
          await execute("copy-selection");
          assert.equal(readIsolatedClipboard(), txt);
          await call("desktop_open", { path: "Edit.md" });
          await delay(300);
        }
        const clip = {
          title: "Lab Clip",
          url: "https://example.invalid/synthetic",
          text: "Offline example",
        };
        await copy("CheKakObs-Clip/1\n" + JSON.stringify(clip));
        await execute("import-web-clip");
        await delay(200);
        const read = () => call("desktop_clip");
        const first = await read();
        assert.equal(first.phase, "input");
        assert.equal(first.title, clip.title);
        await call("desktop_clip_control", {
          operation: "preview",
          token: first.token,
        });
        const preview = await read();
        assert.equal(preview.phase, "review");
        assert.equal(preview.path, "Lab Clip.md");
        const content = preview.items.map((i) => i.text).join("");
        assert(content.includes(clip.text) && content.includes(clip.url));
        await call(
          "desktop_clip_control",
          { operation: "save", token: first.token, path: preview.path },
          true,
        );
        await assert.rejects(readFile(join(root, preview.path)), {
          code: "ENOENT",
        });
        await call("desktop_clip_control", {
          operation: "save",
          token: preview.token,
          path: preview.path,
        });
        assert.equal(await readFile(join(root, preview.path), "utf8"), content);
        const proposal = {
          format: "CheKakObs-Edit/1",
          path: "Edit.md",
          revision,
          before: "Head",
          after: "New",
          offset: 0,
        };
        await copy(JSON.stringify(proposal));
        await execute("review-mcp-edit");
        await delay(180);
        const review = await call("desktop_proposal");
        assert(review.current && review.manualApproval && !review.canDismiss);
        assert.equal(review.source, "clipboard");
        assert.deepEqual(review.proposal, proposal);
        await call(
          "desktop_dismiss_proposal",
          { token: review.token, path: "Edit.md" },
          true,
        );
        assert.equal(await readFile(join(root, "Edit.md"), "utf8"), initial);
      }
      console.log("webCommands OK");
    } else if (scenario === "launcherCommands") {
      await call("desktop_open", { path });
      await delay(400);
      assert(isolatedClipboard());
      await execute("tree-select-files");
      await delay(200);
      for (const [id, value] of [
        ["tree-copy-paths", "Copy.md\nПлан.md"],
        ["tree-copy-links", "[[Copy]]\n[[План]]"],
      ]) {
        await execute(id);
        assert.equal(readIsolatedClipboard(), value);
      }
      await execute("tree-clear-selection");
      const expected = [];
      for (const [cmd, target] of [
        ["store", "https://chekak.store/"],
        ["open-note-external", join(root, path)],
        ["reveal", root],
      ]) {
        await execute(cmd);
        expected.push(target);
        const content = expected.join("\n") + "\n";
        let actual;
        for (let i = 0; i < 80; i++) {
          await delay(80);
          actual = await readFile(log, "utf8").catch((e) => {
            if (e.code !== "ENOENT") throw e;
            return "";
          });
          if (actual === content) break;
        }
        assert.equal(actual, content, cmd);
      }
      console.log("launcherCommands OK");
    } else if (scenario === "readingRefresh") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      await execute("read");
      await delay(350);
      const code = () => call("desktop_reading_code");
      const before = await code();
      assert.equal(before.blocks[0].language, "js");
      const { index, wrap } = before.blocks[0];
      await call("desktop_reading_code_control", {
        index,
        token: before.token,
        wrap: !wrap,
      });
      await delay(200);
      const changed = await code();
      assert.equal(changed.blocks[0].wrap, !wrap);
      await execute("refresh-reading");
      await delay(350);
      const after = await code();
      assert.deepEqual(after.blocks, before.blocks);
      assert.notEqual(after.token, changed.token);
      await call(
        "desktop_reading_code_control",
        { index, token: changed.token, wrap: !wrap },
        true,
      );
      await execute("read");
      await delay(200);
      if (isolatedClipboard()) {
        await call("desktop_open", { path: "Edit.md" });
        await delay(400);
        const editor = () => call("desktop_editor");
        async function clean() {
          for (let i = 0; i < 80; i++) {
            const s = await editor();
            if (!s.dirty && !s.saving) return s;
            await delay(100);
          }
          assert.fail("autosave");
        }
        const initial = (await clean()).text;
        const select = async (anchor, head = anchor) =>
          call("desktop_select", {
            token: (await editor()).token,
            anchor,
            head,
          });

        await select(0);
        const helper = require("node:child_process").spawn(
          "python3",
          [
            "-c",
            `import ctypes as c
g=c.CDLL("libgtk-3.so.0")
g.gtk_init(None,None)
for name in ["gdk_atom_intern_static_string","gtk_clipboard_get","gdk_pixbuf_new"]:
    getattr(g,name).restype=c.c_void_p
clip=c.c_void_p(g.gtk_clipboard_get(c.c_void_p(g.gdk_atom_intern_static_string(b'CLIPBOARD'))))
image=c.c_void_p(g.gdk_pixbuf_new(0,1,8,7,5))
g.gdk_pixbuf_fill(image,c.c_uint(0x4070a0ff))
g.gtk_clipboard_set_image(clip,image)
print("ready",flush=True)
g.gtk_main()`,
          ],
          { env: { ...process.env, GDK_BACKEND: "x11" }, timeout: 15000 },
        );
        try {
          const [signal] = await require("node:events").once(
            helper.stdout,
            "data",
            { signal: AbortSignal.timeout(6000) },
          );
          assert.equal(signal.toString().trim(), "ready");
          await execute("paste-image");
          let p;
          for (let i = 0; i < 80; i++) {
            await delay(80);
            p = (await editor()).picturePaste;
            if (!["pending", "idle"].includes(p.state)) break;
          }
          assert.equal(p.state, "inserted", p.error);
          assert.equal(p.sequence, 1);
          assert.deepEqual(p.paths, [p.path]);
          const done = await clean();
          assert.equal(done.text, "![[" + p.path + "]]" + initial);
          const png = await readFile(join(root, p.path));
          assert.equal(png.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
          assert.equal(png.readUInt32BE(16), 7);
          assert.equal(png.readUInt32BE(20), 5);
          await call("desktop_undo", { token: done.token });
          assert.equal((await clean()).text, initial);
        } finally {
          helper.kill();
        }
      }
      console.log("readingRefresh OK");
    } else if (scenario === "folderPicker") {
      await call("desktop_open", { path });
      await delay(400);
      const open = () =>
        call("desktop_new_vault_control", { operation: "openFolder" });
      const before = await call("desktop_new_vault");
      assert(before.actions.includes("openFolder"));
      const cancelled = await open();
      assert.equal(cancelled.openingVault, false);
      assert.equal((await call("desktop_new_vault")).token, before.token);
      assert.equal((await call("desktop_editor")).path, path);
      const selected = await open();
      assert.equal(selected.openingVault, true);
      let response;
      for (let i = 0; i < 80; i++) {
        await delay(100);
        response = await client.callTool({
          name: "desktop_state",
          arguments: {},
        });
        if (
          response.isError &&
          response.content[0].text === "Session folder changed"
        )
          break;
      }
      assert.equal(response.isError, true);
      assert.equal(response.content[0].text, "Session folder changed");
      dispatched.add("folder");
      console.log("folderPicker OK");
    } else if (scenario === "noteInspection") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });
      const doc = "Edit.md",
        on = { path: doc },
        token = (await editor()).token;

      const disk = () => readFile(join(root, doc), "utf8"),
        raw = await disk();
      assert.equal(raw, "\uFEFF" + initial.replaceAll("\n", "\r\n"));
      assert.deepEqual((await call("list_notes", { filter: "Edit" })).paths, [
        doc,
      ]);
      assert.deepEqual(
        (await call("desktop_documents", { includeMedia: true })).documents,
        [{ path: "Lab.pdf", kind: "pdf" }],
      );
      const note = await call("read_note", on);
      assert.equal(note.text, initial);
      assert.equal(note.revision, (await editor()).save.baseRevision);
      assert.equal((await call("desktop_note_title")).title, "Edit");
      const entries = (await call("desktop_save_states")).items;
      assert.equal(
        entries.find((x) => x.path === doc).save.baseRevision,
        note.revision,
      );
      const task = (await call("note_tasks", on)).tasks[0];
      assert.equal(task.done, false);
      assert.equal(task.text, "Sample #todo");
      assert.deepEqual((await call("note_properties", on)).properties, [
        { name: "status", value: "active" },
      ]);
      assert.deepEqual((await call("note_backlinks", on)).backlinks, [
        { source: "Target.md", count: 1 },
      ]);
      assert.deepEqual((await call("unresolved_links", on)).links, [
        { source: doc, target: "Missing", count: 1 },
      ]);
      assert.deepEqual(
        (await call("desktop_note_links")).items.map((x) => x.target),
        ["Target", "Missing"],
      );
      const headings = (await call("note_outline", on)).headings;
      assert.deepEqual(
        headings.map((h) => h.title),
        ["Home", "Child"],
      );
      assert.deepEqual(
        (await call("desktop_editor_headings", { token })).items.map(
          ({ title, line, level }) => ({ title, line, level }),
        ),
        headings,
      );
      assert.equal(
        (await call("desktop_editor_code", { token })).items[0].language,
        "js",
      );
      assert.equal(
        (await call("desktop_editor_comments", { token })).items[0].preview,
        "remark",
      );
      assert.equal(
        (await call("desktop_editor_blocks", { token })).items[0].id,
        "^lab",
      );
      const query = "Sample";
      for (const [tool, key] of [
        ["search_notes", "groups"],
        ["desktop_search_vault", "items"],
      ]) {
        const result = await call(tool, { query });
        assert.equal(result.matches, 1);
        assert.equal(result[key][0].path, doc);
        assert.equal(result[key][0].lines[0].line, task.line);
      }
      const p = await call("propose_edit", {
        ...on,
        revision: note.revision,
        offset: initial.indexOf(query),
        before: query,
        after: "Draft",
      });
      assert.equal(p.before, query);
      assert.equal(p.after, "Draft");
      const opened = await call("desktop_propose_edit", p);
      assert(opened.manualApproval && opened.pending && !opened.written);
      assert.equal(opened.line, task.line);
      const review = await call("desktop_proposal", { token: opened.token });
      assert(review.current && review.canDismiss);
      assert.deepEqual(review.proposal, p);
      await call(
        "desktop_dismiss_proposal",
        { ...on, token: "0".repeat(64) },
        true,
      );
      const closed = await call("desktop_dismiss_proposal", {
        ...on,
        token: review.token,
      });
      assert(closed.dismissed && !closed.written);
      assert.equal(await disk(), raw);
      assert.equal((await editor()).text, initial);

      console.log("noteInspection OK");
    } else if (scenario === "multipleSelectionHistory") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });
      await focusMain("Edit.md");
      const act = async (name, args = {}, fail = false) =>
        call(
          "desktop_" + name,
          { token: (await editor()).token, ...args },
          fail,
        );
      const a = initial.indexOf("first"),
        b = initial.indexOf("second");
      await act("go_to_line", { position: "3:3" });
      assert.deepEqual((await editor()).selections, [{ anchor: a, head: a }]);
      await act("select_many", { anchors: [a + 5, b], heads: [a, b + 6] });
      await act("select_primary", { index: 1 });
      const selected = [
        { anchor: b, head: b + 6 },
        { anchor: a + 5, head: a },
      ];
      assert.deepEqual((await editor()).selections, selected);
      const after = ["Two", "One"];
      await act("edit_selections", { before: ["wrong", "first"], after }, true);
      assert.equal((await editor()).text, initial);
      await act("edit_selections", { before: ["second", "first"], after });
      const changed = await clean();
      assert.equal(
        changed.text,
        initial.replace("first", "One").replace("second", "Two"),
      );
      assert.deepEqual(changed.selections, [
        { anchor: b + 1, head: b + 1 },
        { anchor: a + 3, head: a + 3 },
      ]);
      await act("undo");
      const restored = await clean();
      assert.equal(restored.text, initial);
      assert.deepEqual(restored.selections, selected);
      await act("redo");
      const repeated = await clean();
      assert.equal(repeated.text, changed.text);
      assert.deepEqual(repeated.selections, changed.selections);
      await act("undo");
      assert.equal((await clean()).text, initial);
      await select(0, 4);
      await act("type_marker", { key: "*" });
      assert.equal((await clean()).text, initial.replace("Head", "*Head*"));
      await act("undo");
      assert.equal((await clean()).text, initial);
      await select(initial.indexOf("Body"));
      await act("open_slash");
      await delay(200);
      const p = await call("desktop_picker");
      assert(p.slash);
      await call("desktop_slash_literal", { token: p.token, suffix: "space" });
      assert.equal((await clean()).text, initial.replace("Body", "/ Body"));
      await act("undo");
      assert.equal((await clean()).text, initial);
      console.log("multipleSelectionHistory OK");
    } else if (scenario === "readingRoundTrip") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const status = async () => (await call("desktop_status")).note;
      const mode = async (mode) => {
        await call("desktop_set_mode", {
          token: (await status()).modeToken,
          mode,
        });
        await delay(200);
      };
      const folds = () => call("desktop_folds"),
        rf = () => call("desktop_reading_folds"),
        rs = () => call("desktop_reading_selection");

      const fold = async (action, opts = {}) =>
        call("desktop_fold_control", {
          token: (await folds()).token,
          action,
          ...opts,
        });
      const rdFold = async (opts) =>
        call("desktop_reading_fold_control", {
          token: (await rf()).token,
          ...opts,
        });
      const readSelect = async (operation, opts = {}) =>
        call("desktop_reading_selection_control", {
          token: (await rs()).token,
          operation,
          ...opts,
        });

      const file = join(root, "Edit.md"),
        bytes = await readFile(file);
      assert.equal((await status()).mode, "live");
      await mode("source");
      assert.equal((await status()).mode, "source");
      const stale = (await folds()).token;
      await fold("set", { line: 4, nested: true, folded: true });
      assert.deepEqual(
        (await folds()).folds.map((f) => [f.line, f.folded, f.hidden]),
        [
          [4, true, false],
          [8, true, true],
          [14, true, true],
        ],
      );
      await call(
        "desktop_fold_control",
        { token: stale, action: "unfoldAll" },
        true,
      );
      assert((await folds()).folds.every((f) => f.folded));
      await fold("unfoldAll");
      assert((await folds()).folds.every((f) => !f.folded && !f.hidden));
      await mode("reading");
      assert.equal((await status()).mode, "reading");
      await rdFold({ index: 0, kind: "block", folded: true, nested: true });
      assert.deepEqual(
        (await rf()).folds.map((f) => [f.label, f.folded, f.hidden]),
        [
          ["Home", true, false],
          ["Child", true, true],
        ],
      );
      assert(!(await rs()).items.some((i) => i.text.includes("Цель")));
      await rdFold({ index: 0, kind: "block", folded: false, nested: true });
      const row = (await rs()).items.find(
        (i) => i.text === "Цель and Missing.",
      ).row;
      const end = Buffer.byteLength("Цель"),
        anchor = Buffer.from(initial).indexOf("Цель"),
        expected = { anchor, head: anchor + end };
      assert(anchor > 0);
      await call(
        "desktop_reading_selection_control",
        {
          operation: "select",
          token: (await rs()).token,
          anchorRow: row,
          headRow: row,
          anchor: 0,
          head: 1,
        },
        true,
      );
      await readSelect("select", {
        anchorRow: row,
        headRow: row,
        anchor: 0,
        head: end,
      });
      const picked = await rs();
      assert.deepEqual(picked.items.find((i) => i.row === row).selectedRuns, [
        { start: 0, end },
      ]);
      assert.deepEqual(picked.sourceSelection, expected);
      assert.equal(picked.originSelection.path, "Edit.md");
      await readSelect("openSelection");
      // Reading positions use UTF-8 bytes, editor positions use Unicode scalars.
      const start = Array.from(
        initial.slice(0, initial.indexOf("Цель")),
      ).length;
      assert.deepEqual((await editor()).selections, [
        { anchor: start, head: start + Array.from("Цель").length },
      ]);
      await mode("live");
      assert.equal((await status()).mode, "live");
      assert.equal((await clean()).text, initial);
      assert.deepEqual(await readFile(file), bytes);

      console.log("readingRoundTrip OK");
    } else if (scenario === "outlineAndTasks") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;

      const doc = "Edit.md",
        outline = () => call("desktop_outline"),
        tasks = () => call("desktop_note_markers", { kind: "task" });
      const ctl = async (operation, args = {}) =>
        call("desktop_outline_control", {
          path: doc,
          token: (await outline()).token,
          operation,
          ...args,
        });
      const task = async (args) =>
        call("desktop_marker_control", {
          path: doc,
          kind: "task",
          index: 0,
          token: (await tasks()).token,
          ...args,
        });
      await execute("outline");
      await delay(400);
      const undo = async () => {
        await call("desktop_undo", { token: (await editor()).token });
        assert.equal((await clean()).text, initial);
      };
      const move = async () => {
        const { path, token, revision } = await outline();
        await call("desktop_move_section", {
          path,
          token,
          revision,
          fromLine: 18,
          ontoLine: 8,
        });
      };
      const status = async () => (await call("desktop_status")).note;
      const mode = async (mode) => {
        await call("desktop_set_mode", {
          token: (await status()).modeToken,
          mode,
        });
        await delay(200);
      };

      const file = join(root, doc),
        original = await readFile(file);
      const titles = async () => (await outline()).items.map((x) => x.title);
      assert.deepEqual(await titles(), ["Home", "Child", "Next"]);
      const old = await outline();
      await task({ done: true });
      assert.equal((await clean()).text, initial.replace("[ ]", "[x]"));
      await call(
        "desktop_move_section",
        {
          path: doc,
          token: old.token,
          revision: old.revision,
          fromLine: 18,
          ontoLine: 8,
        },
        true,
      );
      await undo();
      await ctl("foldBranch", { line: 4 });
      assert.deepEqual(await titles(), ["Home"]);
      await ctl("unfoldBranch", { line: 4 });
      await ctl("filter", { query: "Next" });
      assert.deepEqual(await titles(), ["Next"]);
      await ctl("filter", { query: "" });
      await move();
      const child = initial.indexOf("## Child"),
        next = initial.indexOf("## Next");
      assert.equal(
        (await clean()).text,
        initial.slice(0, child) +
          initial.slice(next) +
          "\n" +
          initial.slice(child, next - 1),
      );
      assert.deepEqual(await titles(), ["Home", "Next", "Child"]);
      await undo();
      assert.deepEqual(await readFile(file), original);
      await mode("reading");
      for (const [args, done] of [
        [{ done: true }, true],
        [{ taskHistory: "undo" }, false],
        [{ taskHistory: "redo" }, true],
        [{ taskHistory: "undo" }, false],
      ]) {
        await task(args);
        const expected = done
          ? original.toString().replace("[ ]", "[x]")
          : original.toString();
        for (let i = 0; i < 80; i++) {
          if ((await readFile(file, "utf8")) === expected) break;
          await delay(100);
        }
        assert.equal(await readFile(file, "utf8"), expected);
        const [item] = (await tasks()).items;
        assert.equal(item.done, done);
        assert.equal(item.canUndo, done);
        assert.equal(item.canRedo, !done);
      }
      await mode("live");
      assert.equal((await clean()).text, initial);
      assert.deepEqual(await readFile(file), original);
      console.log("outlineAndTasks OK");
    } else if (scenario === "embeddedTaskHistory") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const host = join(root, "Edit.md"),
        nested = join(root, "Nested.md");
      const hostBytes = await readFile(host),
        original = await readFile(nested, "utf8");
      async function ready(action) {
        for (let i = 0; ; i++) {
          try {
            return await action();
          } catch (error) {
            if (
              i >= 40 ||
              !/Wait for (embedded notes|Live Preview)/.test(error.message)
            )
              throw error;
            await delay(100);
          }
        }
      }
      const cards = () => ready(() => call("desktop_note_cards"));
      const control = async (operation, row, args, fail = false) =>
        ready(async () =>
          call(
            "desktop_card_control",
            { token: (await cards()).token, card: 0, operation, row, ...args },
            fail,
          ),
        );
      const before = await cards();
      assert.equal(before.cards, 1);
      assert.equal(before.items[1].task.path, "Nested.md");
      assert.equal(before.items[2].links[0].target, "Edit");
      await control("fold", 0, { collapsed: true });
      assert.equal((await cards()).items[0].fold.collapsed, true);
      await control("fold", 0, { collapsed: false });
      await control(
        "task",
        1,
        { path: "Edit.md", done: true },
        "Check task row and path",
      );
      assert.equal(await readFile(nested, "utf8"), original);
      for (const [args, done] of [
        [{ done: true }, true],
        [{ taskHistory: "undo" }, false],
        [{ taskHistory: "redo" }, true],
        [{ taskHistory: "undo" }, false],
      ]) {
        await control("task", 1, { path: "Nested.md", ...args });
        assert.equal(
          await readFile(nested, "utf8"),
          done ? original.replace("[ ]", "[x]") : original,
        );
        assert.deepEqual(await readFile(host), hostBytes);
        const task = (await cards()).items[1].task;
        assert.equal(task.done, done);
        assert.equal(task.canUndo, done);
        assert.equal(task.canRedo, !done);
      }
      await control("source", 1, { sourceAction: "jump", path: "Nested.md" });
      await delay(300);
      assert.equal((await call("desktop_status")).note.path, "Nested.md");
      console.log("embeddedTaskHistory OK");
    } else if (scenario === "tabHistory") {
      await call("desktop_open", { path });
      await delay(400);
      const views = async () => call("desktop_views"),
        closed = () => call("desktop_closed_tabs"),
        nav = (direction = "back") => call("desktop_navigation", { direction }),
        strip = () => call("desktop_tab_strip", { group: 1 });
      const open = async (path) => {
        await call("desktop_open", { path });
        await delay(220);
      };
      await open("Edit.md");
      await open("Target.md");
      const tabs = async () => (await views()).views;
      const tab = async (path) => (await tabs()).find((t) => t.path === path);
      const active = async () => (await call("desktop_status")).note.path;
      const travel = async (direction, path) =>
        call("desktop_travel", {
          direction,
          path,
          index: 0,
          token: (await nav(direction)).token,
        });
      const pin = async (path, pinned) =>
        call("desktop_pin_view", { view: (await tab(path)).view, pinned });
      const neighbors = async (preview) =>
        call("desktop_close_neighbors", {
          view: (await tab("Target.md")).view,
          side: "others",
          preview,
        });

      assert.equal((await nav()).items[0].path, "Edit.md");
      await travel("back", "Edit.md");
      assert.equal(await active(), "Edit.md");
      assert.equal((await nav("forward")).items[0].path, "Target.md");
      await travel("forward", "Target.md");
      assert.equal(await active(), "Target.md");
      const initialTabs = await tabs();
      const id = (p) => initialTabs.find((t) => t.path === p).view;
      await call("desktop_move_view", {
        view: id("Edit.md"),
        group: 1,
        after: id("Target.md"),
      });
      assert.equal(
        (await tab("Edit.md")).position,
        (await tab("Target.md")).position + 1,
      );
      await call("desktop_reveal_view", { view: (await tab("Edit.md")).view });
      await delay(200);
      const tree = await call("desktop_tree");
      assert.equal(tree.cursor, "Edit.md");
      assert(tree.focused);
      assert.equal(await active(), "Target.md");
      await pin(path, true);
      assert((await tab(path)).pinned);
      const preview = await neighbors(true);
      assert.equal(preview.count, 1);
      assert.equal(preview.closed, 0);
      assert(await tab("Edit.md"));
      assert.equal((await neighbors(false)).closed, 1);
      assert.equal(await tab("Edit.md"), undefined);
      assert((await tab(path)).pinned);
      const list = await closed();
      assert.equal(list.items[0].path, "Edit.md");
      await call("desktop_reopen", { token: list.token, index: 0 });
      assert.equal(await active(), "Edit.md");
      assert.equal((await closed()).total, list.total - 1);
      const view = (await tab("Edit.md")).view;
      assert(
        (await call("desktop_view_menu", { view })).linkTargets.includes(
          "sameWindow",
        ),
      );
      await call("desktop_link_view", { view, target: "sameWindow" });
      const pair = (await tabs()).filter((t) => t.path === "Edit.md");
      assert.equal(pair.length, 2);
      assert.equal(pair[0].saveOwner, pair[1].saveOwner);
      await call("desktop_close_view", {
        view: pair.find((t) => t.kind === "linked").view,
      });
      assert.equal((await tab("Edit.md")).kind, "note");
      const recent = await closed();
      assert.equal(recent.items[0].path, "Edit.md");
      await call("desktop_forget_closed", { index: 0, token: recent.token });
      assert.equal((await closed()).total, recent.total - 1);
      assert(await tab("Edit.md"));
      await pin(path, false);
      assert(!(await tab(path)).pinned);

      console.log("tabHistory OK");
    } else if (scenario === "overflowTabs") {
      await call("desktop_open", { path });
      await delay(400);
      const strip = () => call("desktop_tab_strip", { group: 1 });
      async function measured() {
        for (let n = 0; n < 50; n++) {
          const s = await strip();
          if (s.ready && !s.busy && s.viewsMapped) return s;
          await delay(80);
        }
        assert.fail("No measured tab strip");
      }
      for (let i = 0; i < 24; i++) {
        await call("desktop_open", { path: "Tab" + i + ".md" });
        await delay(50);
      }
      await delay(200);
      const full = await measured();
      assert(full.arrows && full.maxScrollX > 0);
      const active = (await call("desktop_status")).note.path;
      assert.equal(active, "Tab23.md");
      const scroll = async (operation, args = {}) => {
        const s = await measured();
        await call("desktop_tab_strip_control", {
          operation,
          group: 1,
          token: s.token,
          ...args,
        });
        await delay(200);
        assert.equal((await call("desktop_status")).note.path, active);
        return measured();
      };
      const left = await scroll("first");
      assert(left.canScrollRight && !left.canScrollLeft);
      const right = await scroll("last");
      assert(right.canScrollLeft && !right.canScrollRight);
      assert(right.scrollX > left.scrollX);
      const firstView = left.visibleHeaders[0].view;
      const shown = await scroll("showView", { targetView: firstView });
      assert(
        shown.visibleHeaders.some(
          (h) => h.view === firstView && h.fullyVisible,
        ),
      );
      assert((await scroll("showActive")).activeHeader.fullyVisible);
      console.log("overflowTabs OK");
    } else if (scenario === "transferAndDrop") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const tx = (operation, opts = {}, fail = false) =>
        call("desktop_transfer", { operation, ...opts }, fail);
      const { transfer } = await tx("begin", { format: "text" });
      const part = (part, chunk, last, fail = false) =>
        tx("append", { transfer, part, chunk, last, field: "text" }, fail);
      const drop = async (offset, opts, fail = false) =>
        call(
          "desktop_drop_text",
          { token: (await editor()).token, offset, ...opts },
          fail,
        );
      const first = "Первая 🌍",
        second = " часть\nКонец",
        payload = first + second;
      await part(1, second, true, true);
      await part(0, first, false);
      await part(0, first, false, true);
      assert.equal((await tx("status", { transfer })).text.nextPart, 1);
      await part(1, second, true);
      const uploaded = await tx("status", { transfer });
      assert.equal(uploaded.state, "ready");
      assert.equal(uploaded.text.bytes, Buffer.byteLength(payload));
      assert.equal(
        uploaded.text.sha256,
        createHash("sha256").update(payload).digest("hex"),
      );
      const offset = initial.indexOf("Sample"),
        args = { transferToken: uploaded.transferToken };
      await drop(initial.length + 1, args, true);
      assert.equal((await editor()).text, initial);
      assert.equal(
        (await tx("status", { transfer })).transferToken,
        args.transferToken,
      );
      await drop(offset, args);
      const inserted =
        initial.slice(0, offset) + payload + initial.slice(offset);
      assert.equal((await clean()).text, inserted);
      await drop(offset, args, true);
      assert.equal((await editor()).text, inserted);
      await call("desktop_undo", { token: (await editor()).token });
      assert.equal((await clean()).text, initial);
      const discarded = await tx("begin", { format: "html" });
      await tx("discard", { transfer: discarded.transfer });
      await tx(
        "append",
        {
          transfer: discarded.transfer,
          part: 0,
          chunk: "<b>x</b>",
          last: true,
          field: "html",
        },
        true,
      );
      await drop(offset, { documents: ["Target.md"], embed: true });
      assert.equal(
        (await clean()).text,
        initial.slice(0, offset) + "![[Target]]" + initial.slice(offset),
      );
      await call("desktop_undo", { token: (await editor()).token });
      assert.equal((await clean()).text, initial);
      console.log("transferAndDrop OK");
    } else if (scenario === "commandPickerSettings") {
      await call("desktop_open", { path });
      await delay(400);
      const palette = (filter = "outline") =>
        call("desktop_palette", { filter });
      const picker = (opts = {}) => call("desktop_picker", opts);
      const act = async (name, args) =>
        call("desktop_" + name, { token: (await picker()).token, ...args });
      await execute("palette");
      await delay(350);
      const p = await picker();
      assert(p.viewport.measured && p.viewport.maxScrollY > 0);
      await act("picker_scroll", { scrollY: 170 });
      await delay(150);
      const scrolled = await picker();
      assert(scrolled.viewport.scrollY > 0);
      assert.equal(scrolled.selected, p.selected);
      await act("picker_select", { index: 3 });
      assert.equal((await picker()).selected, 3);
      await act("filter", { query: "outline" });
      await delay(180);
      const row = (await picker()).rows.find((x) => x.command.id === "outline");
      assert(row);
      await act("picker_pin", { index: row.index, pinned: true });
      assert.equal((await palette()).items[0].pinIndex, 0);
      const btn = (await picker({ section: "buttons" })).rows.find((b) =>
        b.query.startsWith("is:pinned"),
      );
      await act("picker_button", { index: btn.index });
      await delay(180);
      const q = await picker();
      assert.equal(q.query, "is:pinned outline");
      assert.deepEqual(
        q.rows.map((x) => x.command.id),
        ["outline"],
      );
      assert(q.rows[0].pinned && q.rows[0].canConfigureHotkey);
      await act("picker_hotkey", { index: q.rows[0].index });
      await delay(200);
      for (let attempt = 0; ; attempt++) {
        const settings = await call("desktop_preferences");
        assert(settings.open && !settings.dirty);
        assert.equal(settings.hotkeyFilter.query, row.command.title);
        try {
          await call("desktop_preferences_control", {
            operation: "close",
            token: settings.token,
          });
          break;
        } catch (error) {
          if (
            attempt >= 10 ||
            !error.message.includes(
              "Refresh desktop_preferences before continuing",
            )
          )
            throw error;
          await delay(120);
        }
      }
      assert.equal((await call("desktop_preferences")).open, false);
      await call("desktop_palette_control", {
        operation: "unpin",
        token: (await palette()).token,
        kind: "command",
        id: "outline",
      });
      assert.equal((await palette()).items[0].pinIndex, null);

      console.log("commandPickerSettings OK");
    } else if (scenario === "quickTagSearch") {
      await call("desktop_open", { path });
      await delay(400);
      const quick = () => call("desktop_quick"),
        qc = async (operation, args = {}) =>
          call("desktop_quick_control", {
            operation,
            token: (await quick()).token,
            ...args,
          });
      await execute("quick");
      await delay(200);
      await qc("filter", { query: "Target" });
      await delay(200);
      assert.equal((await quick()).linkPreview.copyWiki, "[[Target]]");
      await qc("select", { path: "Target.md" });
      await qc("open", { path: "Target.md" });
      assert.equal((await call("desktop_status")).note.path, "Target.md");
      await execute("tags");
      await delay(400);
      const tags = () => call("desktop_tags"),
        tag = async (operation, args = {}) =>
          call("desktop_tags_control", {
            operation,
            token: (await tags()).token,
            ...args,
          });
      await tag("filter", { query: "todo" });
      await delay(150);
      const t = await tags();
      assert.equal(t.items.length, 1);
      assert.equal(t.items[0].name, "todo");
      assert.equal(t.items[0].directCount, 1);
      await tag("search", { index: t.items[0].index });
      async function results() {
        for (let i = 0; i < 80; i++) {
          await delay(100);
          const s = await call("desktop_search");
          if (s.state === "ready") return s;
        }
        assert.fail("pending search");
      }
      const s = await results();
      assert.equal(s.query, "tag:#todo");
      assert.deepEqual(
        s.items.map((x) => x.path),
        ["Edit.md"],
      );
      const control = async (operation, args = {}) =>
        call("desktop_search_control", {
          operation,
          token: (await results()).token,
          ...args,
        });
      await control("fold", { path: "Edit.md", enabled: true });
      assert((await results()).items[0].folded);
      await control("fold", { path: "Edit.md", enabled: false });
      assert(!(await results()).items[0].folded);
      await control("open", { path: "Edit.md", hit: 0 });
      await delay(250);
      assert.equal((await call("desktop_status")).note.path, "Edit.md");
      console.log("quickTagSearch OK");
    } else if (scenario === "propertyReviewConflict") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const props = () => call("desktop_properties");
      const plan = async (value) => {
        const { path, token, revision } = await props();
        return call("desktop_property_plan", {
          path,
          token,
          revision,
          operation: "set",
          property: "status",
          item: 0,
          value,
        });
      };
      const doc = "Edit.md",
        file = join(root, doc),
        original = await readFile(file, "utf8");
      assert(original.startsWith("\uFEFF---\r\nstatus: active\r\n"));
      const reviewed = async (value) => {
        const p = await plan(value);
        assert.equal(p.nextOffset, null);
        assert.equal(p.path, doc);
        const page = await call("desktop_document_review", {
          path: doc,
          plan: p.plan,
          offset: 0,
        });
        assert.equal(page.review, p.review);
        assert.equal(page.reviewedBytes, Buffer.byteLength(p.review));
        const diff = JSON.parse(page.review);
        assert.equal(diff.request.property, "status");
        assert.equal(diff.request.operation, "set");
        assert.equal(diff.request.path, doc);
        assert.equal(diff.persistence, "save");
        assert.equal(diff.before, "status: active");
        assert.equal(diff.after, "status: " + value);
        assert.equal(diff.removed, "active");
        assert.equal(diff.replacement, value);
        assert.equal(initial.slice(diff.start, diff.end), "active");
        assert.equal(page.approval, p.approval);
        return {
          path: doc,
          plan: p.plan,
          approval: p.approval,
          reviewed: true,
        };
      };
      const canceled = await reviewed("canceled");
      await call("desktop_document_discard", {
        path: doc,
        plan: canceled.plan,
      });
      await call("desktop_document_apply", canceled, true);
      assert.equal(await readFile(file, "utf8"), original);
      const approved = await reviewed("done");
      await call("desktop_document_apply", approved);
      assert.equal(
        (await clean()).text,
        initial.replace("status: active", "status: done"),
      );
      assert.equal(
        await readFile(file, "utf8"),
        original.replace("status: active", "status: done"),
      );
      await call("desktop_document_apply", approved, true);
      await call("desktop_undo", { token: (await editor()).token });
      assert.equal((await clean()).text, initial);
      assert.equal(await readFile(file, "utf8"), original);
      const outdated = await reviewed("stale");
      const external = original.replace("status: active", "status: external");
      await writeFile(file, external);
      await call("desktop_document_apply", outdated, true);
      await delay(600);
      assert.equal(await readFile(file, "utf8"), external);
      console.log("propertyReviewConflict OK");
    } else if (scenario === "catalogFollow") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const status = async () => (await call("desktop_status")).note;
      const mode = async (mode) => {
        await call("desktop_set_mode", {
          token: (await status()).modeToken,
          mode,
        });
        await delay(200);
      };

      const catalog = () => call("desktop_property_catalog"),
        read = () => call("desktop_reading_properties");
      await call("desktop_panel_control", {
        operation: "allProperties",
        side: "right",
        token: (await call("desktop_panels")).token,
      });
      await delay(400);
      for (let i = 0; i < 80 && (await catalog()).state !== "ready"; i++)
        await delay(100);
      assert.equal((await catalog()).state, "ready");
      const ctl = async (operation, args) =>
        call("desktop_catalog_control", {
          operation,
          token: (await catalog()).token,
          ...args,
        });
      await ctl("filter", { query: "related" });
      await delay(200);
      assert.deepEqual(
        (await catalog()).items.map((x) => x.property),
        ["related"],
      );
      await ctl("expand", { property: "related" });
      const detail = await call("desktop_property_catalog", {
        property: "related",
        token: (await catalog()).token,
      });
      assert.deepEqual(
        detail.items.map((x) => x.path),
        ["Edit.md"],
      );
      const bytes = await readFile(join(root, "Edit.md"));
      const prop = await call("desktop_properties", { property: "related" }),
        link = prop.items[0].noteLink;
      assert.equal(link.path, "Target.md");
      await call("desktop_follow_property", {
        kind: "internal",
        token: prop.token,
        property: "related",
        item: 0,
        target: link.target,
        resolvedPath: link.path,
        linkType: "noteLink",
        destination: "current",
      });
      await delay(240);
      assert.equal((await status()).path, "Target.md");
      await call("desktop_open", { path: "Edit.md" });
      await delay(300);
      await mode("reading");
      const r = await read();
      assert.equal(r.header.fields, 5);
      assert.equal(r.webLinks.length, 1);
      assert(
        JSON.stringify(r.webLinks).includes("https://example.invalid/test"),
      );
      assert(
        r.actions.some(
          (x) => x.key === "unresolved" && x.operation === "prepareNote",
        ),
      );
      await assert.rejects(readFile(join(root, "Absent.md")), {
        code: "ENOENT",
      });
      const { operation, field, item, destination } = r.actions.find(
        (x) => x.operation === "follow" && x.key === "related",
      );
      assert.equal(destination, link.path);
      await call("desktop_reading_property_control", {
        path: r.path,
        token: r.token,
        operation,
        field,
        item,
        destination,
      });
      await delay(240);
      assert.equal((await status()).path, "Target.md");
      assert.deepEqual(await readFile(join(root, "Edit.md")), bytes);
      console.log("catalogFollow OK");
    } else if (scenario === "hoverAndFollow") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Target.md" });
      await delay(400);
      const links = () => call("desktop_note_links"),
        hover = () => call("desktop_hover"),
        status = async () => (await call("desktop_status")).note;
      const l = await links();
      const { index, target } = l.items[0];
      await call("desktop_preview_link", { index, token: l.token });
      let h = await hover();
      for (let i = 0; i < 80 && h.pending; i++) {
        await delay(100);
        h = await hover();
      }
      const hctl = async (operation) =>
        call("desktop_hover_control", {
          operation,
          token: (await hover()).token,
        });
      assert.equal(h.path, "Edit.md");
      assert.equal(h.title.link, "Edit#Child");
      assert(h.active && h.rendered && !h.pending);
      await hctl("pin");
      assert((await hover()).pinned);
      await hctl("expand");
      assert((await hover()).expanded);
      await hctl("restore");
      assert(!(await hover()).expanded);
      await hctl("close");
      assert(!(await hover()).active);
      assert.equal((await status()).path, "Target.md");
      await call(
        "desktop_follow_link",
        { token: (await links()).token, index, target: "Wrong" },
        true,
      );
      assert.equal((await status()).path, "Target.md");
      await call("desktop_follow_link", {
        token: (await links()).token,
        index,
        target,
      });
      await delay(400);
      assert.equal((await status()).path, "Edit.md");
      const e = await call("desktop_editor");
      const start = e.text.indexOf("## Child");
      assert(start > 0);
      assert.deepEqual(e.selections, [{ anchor: start, head: start }]);
      console.log("hoverAndFollow OK");
    } else if (scenario === "referencePanels") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      await execute("outgoing");
      await delay(300);
      const refs = () => call("desktop_references", { panel: "outgoing" }),
        ref = async (operation, args) =>
          call("desktop_reference_control", {
            panel: "outgoing",
            path: "Edit.md",
            token: (await refs()).token,
            operation,
            ...args,
          });
      await ref("filter", { query: "Target" });
      assert.deepEqual(
        (await refs()).items.map((x) => x.target),
        ["Target"],
      );
      await ref("details", { page: 0, index: (await refs()).items[0].index });
      const row = (await refs()).items[0];
      assert.equal(row.destination.state, "resolved");
      assert.equal(row.destination.path, "Target.md");
      assert.equal(row.uses[0].matched, "[[Target]]");
      assert.equal(row.uses[0].line, 10);
      await ref("collapse", { index: row.index });
      assert.equal((await refs()).items[0].uses, null);
      await execute("backlinks");
      await delay(300);
      const back = () => call("desktop_backlinks"),
        bc = async (operation, args) => {
          const { token, path, revision } = await back();
          await call("desktop_backlink_control", {
            token,
            path,
            revision,
            operation,
            ...args,
          });
        };
      const panels = () => call("desktop_linked_panels"),
        pc = async (operation, args) =>
          call("desktop_linked_panel_control", {
            operation,
            token: (await panels()).token,
            ...args,
          });
      for (let i = 0; i < 60 && (await back()).phase !== "ready"; i++)
        await delay(100);
      const b = await back();
      assert.equal(b.phase, "ready");
      assert.deepEqual(
        b.items.map((t) => t.source),
        ["Target.md"],
      );
      for (const enabled of [true, false]) {
        await bc("foldSource", { source: "Target.md", enabled });
        assert.equal((await back()).items[0].collapsed, enabled);
      }
      const v = (await call("desktop_views")).views.find(
        (x) => x.path === "Edit.md",
      );
      await pc("open", { view: v.view });
      const pane = (await panels()).items[0];
      assert(pane.visible);
      assert.equal(pane.path, "Edit.md");
      await pc("resize", { panel: pane.panel, size: 320 });
      assert.equal((await panels()).items[0].size, 320);
      await pc("reset", { panel: pane.panel });
      assert.equal((await panels()).items[0].size, null);
      await pc("close", { panel: pane.panel });
      assert.equal((await panels()).total, 0);
      console.log("referencePanels OK");
    } else if (scenario === "unlinkedSuggestion") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      await execute("outgoing");
      await delay(300);
      const suggestions = () => call("desktop_suggestions");
      const suggest = async (operation, args = {}) => {
        const { token, path, revision } = await suggestions();
        return call("desktop_suggestion_control", {
          operation,
          token,
          path,
          revision,
          ...args,
        });
      };
      const file = join(root, "Edit.md"),
        orig = await readFile(file, "utf8");
      await suggest("search");
      let s = await suggestions();
      for (let i = 0; i < 80 && !s.items?.length; i++) {
        await delay(100);
        s = await suggestions();
      }
      assert.equal(s.items.length, 1);
      const { index, target, matched, replacement, canLink } = s.items[0];
      assert.equal(target, "Target.md");
      assert.equal(matched, "Target");
      assert.equal(replacement, "[[Target]]");
      assert(canLink);
      await suggest("select", { index, target });
      assert.equal((await suggestions()).selection, index);
      await suggest("foldSection", { enabled: true });
      assert((await suggestions()).folded);
      await suggest("foldSection", { enabled: false });
      const { token, path: note, revision } = await suggestions();
      await call(
        "desktop_suggestion_control",
        {
          operation: "link",
          token,
          path: note,
          revision,
          index,
          target,
          replacement: "[[Wrong]]",
        },
        true,
      );
      assert.equal(await readFile(file, "utf8"), orig);
      await suggest("link", { index, target, replacement });
      const expected = orig.replace("Target sample", "[[Target]] sample");
      for (
        let i = 0;
        i < 60 && (await readFile(file, "utf8")) !== expected;
        i++
      )
        await delay(100);
      assert.equal(await readFile(file, "utf8"), expected);

      console.log("unlinkedSuggestion OK");
    } else if (scenario === "templateCreationReview") {
      await call("desktop_open", { path });
      await delay(400);
      const args = {
        section: "templates",
        source: JSON.stringify({ folder: "Templates" }),
      };
      const preview = await call("desktop_journal_settings", args);
      assert(preview.canSave);
      await call("desktop_save_journal_settings", {
        ...args,
        token: preview.token,
        reviewed: true,
      });
      const picker = () => call("desktop_picker");
      const act = async (name, args = {}, fail = false) =>
        call(
          "desktop_" + name,
          { token: (await picker()).token, ...args },
          fail,
        );
      await execute("quick");
      await delay(200);
      await act("filter", { query: "Задача" });
      await delay(200);
      const made = await act("create");
      await delay(350);
      const editor = () => call("desktop_editor");
      const initial = (await editor()).text;
      await execute("templates");
      await delay(200);
      await act("preview_template", { index: 0 });
      await delay(300);
      assert(made.created);
      assert.equal(made.path, "Задача.md");
      assert.equal(initial, "");
      const file = join(root, made.path),
        expected = "---\nstatus: draft\n---\n## Задача / Lab\n";
      const review = async () => {
        const p = await picker();
        assert(p.reviewing && !p.pending);
        assert.equal(p.template.path, "Templates/Body.md");
        assert.equal(p.template.target, made.path);
        assert.equal(p.template.body, expected);
        assert.equal(p.template.selectionCount, 1);
        assert.equal(p.template.replacedSelections, 0);
        return p.token;
      };
      const old = await review();
      await act("template_back");
      assert.equal((await picker()).rows[0].path, "Templates/Body.md");
      await call("desktop_confirm_template", { token: old }, true);
      assert.equal((await editor()).text, "");
      assert.equal(await readFile(file, "utf8"), "");
      await act("preview_template", { index: 0 });
      await delay(250);
      await call("desktop_confirm_template", { token: await review() });
      for (
        let i = 0;
        i < 80 && (await readFile(file, "utf8")) !== expected;
        i++
      )
        await delay(100);
      assert.equal((await editor()).text, expected);
      assert.equal(await readFile(file, "utf8"), expected);
      assert.equal(
        await readFile(join(root, "Templates", "Body.md"), "utf8"),
        expected.replace("Задача", "{{title}}"),
      );
      await execute("quick");
      await delay(200);
      await act("filter", { query: "Задача" });
      await delay(250);
      assert.equal((await picker()).canCreate, false);
      await act("create", {}, true);
      assert.equal(await readFile(file, "utf8"), expected);
      console.log("templateCreationReview OK");
    } else if (scenario === "titleAndRename") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const title = () => call("desktop_note_title");
      const toggle = async (operation) => {
        await call("desktop_note_path_control", {
          operation,
          token: (await title()).token,
        });
        await delay(200);
      };
      const state = () => call("desktop_rename"),
        op = async (operation, args = {}) =>
          call("desktop_rename_control", {
            operation,
            token: (await state()).token,
            ...args,
          });
      const orig = await readFile(join(root, "Edit.md")),
        ref = await readFile(join(root, "Target.md"), "utf8");
      assert((await title()).livePreview);
      await toggle("toggleSourceMode");
      assert.equal((await call("desktop_status")).note.mode, "source");
      await toggle("toggleSourceMode");
      assert.equal((await call("desktop_status")).note.mode, "live");
      await call("desktop_edit_title", { token: (await title()).token });
      await delay(200);
      const start = await state();
      assert(start.inline);
      assert.equal(start.value, "Edit");
      const destination = "Новое имя",
        file = destination + ".md";
      await op("focus", { anchor: 0, head: 4 });
      await op("replaceSelection", { text: destination });
      assert.equal((await state()).value, destination);
      await op("undoInput");
      assert.equal((await state()).value, "Edit");
      await op("redoInput");
      assert.equal((await state()).value, destination);
      await op("plan", { destination });
      for (let i = 0; i < 80 && (await state()).phase !== "review"; i++)
        await delay(100);
      const plan = await state();
      assert.equal(plan.phase, "review");
      assert.equal(plan.warningCount, 0);
      assert.deepEqual(
        plan.items.find((x) => x.kind === "move"),
        { kind: "move", from: "Edit.md", to: file },
      );
      assert.equal(plan.items.find((x) => x.path === "Target.md").linkCount, 1);
      await op("apply", { warningCount: 0, policy: "once" });
      for (
        let i = 0;
        i < 80 && (await call("desktop_state")).dialogs.length;
        i++
      )
        await delay(100);
      assert.equal((await title()).path, file);
      assert.deepEqual(await readFile(join(root, file)), orig);
      assert.equal(
        await readFile(join(root, "Target.md"), "utf8"),
        ref.replace("[[Edit#Child]]", "[[Новое имя#Child]]"),
      );
      await assert.rejects(readFile(join(root, "Edit.md")), { code: "ENOENT" });
      console.log("titleAndRename OK");
    } else if (scenario === "spellingReview") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const dict = () => call("desktop_dictionary"),
        spell = () => call("desktop_spelling");
      await execute("toggle-spellcheck");
      async function ready() {
        for (let i = 0; i < 100; i++) {
          const s = await spell();
          if (s.ready) return s;
          await delay(100);
        }
        assert.fail("no spelling results");
      }
      const file = join(root, "Edit.md"),
        orig = await readFile(file, "utf8");
      const control = async (operation, word) =>
        call("desktop_dictionary_control", {
          operation,
          word,
          token: (await dict()).token,
        });
      const s = await ready();
      assert.deepEqual(
        s.items.map((x) => x.word),
        ["Helo", "wrld", "Ошбика"],
      );
      await call("desktop_spelling_control", {
        token: s.token,
        index: 2,
        operation: "learn",
      });
      assert.deepEqual((await dict()).words, ["ошбика"]);
      assert.deepEqual(
        (await ready()).items.map((x) => x.word),
        ["Helo", "wrld"],
      );
      await control("remove", "ошбика");
      await control("add", "wrld");
      assert.deepEqual(
        (await ready()).items.map((x) => x.word),
        ["Helo", "Ошбика"],
      );
      await control("remove", "wrld");
      assert.equal((await dict()).total, 0);
      const { token } = await ready();
      const options = await call("desktop_spelling", { token, index: 0 });
      assert(options.guesses.includes("Hello"));
      const fix = { token, index: 0, operation: "correct" };
      await call(
        "desktop_spelling_control",
        { ...fix, replacement: "NotOffered" },
        true,
      );
      assert.equal((await call("desktop_editor")).text, orig);
      await call("desktop_spelling_control", { ...fix, replacement: "Hello" });
      const expected = orig.replace("Helo", "Hello");
      for (
        let i = 0;
        i < 80 && (await readFile(file, "utf8")) !== expected;
        i++
      )
        await delay(100);
      assert.equal(await readFile(file, "utf8"), expected);
      await call(
        "desktop_spelling_control",
        { ...fix, replacement: "Halo" },
        true,
      );
      assert.deepEqual(
        (await ready()).items.map((x) => x.word),
        ["wrld", "Ошбика"],
      );
      await call("desktop_undo", {
        token: (await call("desktop_editor")).token,
      });
      for (let i = 0; i < 80 && (await readFile(file, "utf8")) !== orig; i++)
        await delay(100);
      assert.equal(await readFile(file, "utf8"), orig);
      await execute("toggle-spellcheck");
      assert.equal((await spell()).enabled, false);
      console.log("spellingReview OK");
    } else if (scenario === "exclusionReview") {
      await call("desktop_open", { path });
      await delay(400);
      const search = (opts = {}) => call("desktop_search_exclusions", opts),
        pair = (opts = {}) => call("desktop_pair_exclusions", opts);
      const file = join(root, "Edit.md"),
        orig = await readFile(file);
      const match = await search({ rules: "Edit.md", path: "Edit.md" });
      assert(match.changed && match.excluded);
      assert.equal(match.saved, "");
      const change = { rules: match.rules, token: match.token, reviewed: true };
      await call(
        "desktop_set_search_exclusions",
        { ...change, rules: "Other.md" },
        true,
      );
      assert.equal((await search()).saved, "");
      await call("desktop_set_search_exclusions", change);
      assert((await search({ path: "Edit.md" })).excluded);
      assert(!(await search({ path: "Other.md" })).excluded);
      const clear = await search({ rules: "" });
      await call("desktop_set_search_exclusions", {
        rules: "",
        token: clear.token,
        reviewed: true,
      });
      assert(!(await search({ path: "Edit.md" })).excluded);
      const before = await pair({
        before: "Edit.md",
        after: "Other.md",
        previewFolders: "Hidden",
        previewFiles: "Edit.md",
      });
      assert.equal(before.before.localStatus, "excludedFile");
      assert.equal(before.after.localStatus, "markdown");
      const save = {
        expectedFolders: before.folders,
        expectedFiles: before.files,
        ...before.preview,
      };
      await call("desktop_set_pair_exclusions", save);
      await call(
        "desktop_set_pair_exclusions",
        { ...save, files: "Other.md" },
        true,
      );
      const current = await pair({
        before: "Hidden/Entry.md",
        after: "Edit.md",
      });
      assert.equal(current.before.localStatus, "excludedFolder");
      assert.equal(current.after.localStatus, "excludedFile");
      await call("desktop_set_pair_exclusions", {
        expectedFolders: current.folders,
        expectedFiles: current.files,
        files: before.files,
        folders: before.folders,
      });
      assert.equal(
        (await pair({ before: "Edit.md" })).before.localStatus,
        "markdown",
      );
      assert.deepEqual(await readFile(file), orig);
      console.log("exclusionReview OK");
    } else if (scenario === "settingsImportReview") {
      await call("desktop_open", { path });
      await delay(400);
      const samples = {
        editor_settings: { tabSize: 7, foldHeading: false },
        property_types: { types: { Priority: "number", Done: "checkbox" } },
        core_plugins: { graph: false },
        shortcuts: {
          "outline:open": [{ modifiers: ["Mod", "Shift"], key: "9" }],
        },
        appearance: { accentColor: "#9966ee" },
      };
      const inspect = (key, args = {}) =>
        call("desktop_preview_" + key, {
          source: JSON.stringify(samples[key]),
          ...args,
        });
      const original = await readFile(join(root, path));
      const expected = {
        editor_settings: { tabSize: "7" },
        property_types: { Done: "boolean", Priority: "number" },
        core_plugins: { graph: "false" },
        shortcuts: { "outline:open": ["Ctrl+Shift+9"] },
        appearance: { accentColor: "#9966ee" },
      };
      for (const [key, changes] of Object.entries(expected)) {
        const args = key === "editor_settings" ? { only: ["tabSize"] } : {};
        const source = JSON.stringify(samples[key]),
          tool = "desktop_import_" + key;
        const p = await inspect(key, args);
        const entries = (rows) =>
          Object.fromEntries(
            rows.map((x) => [x.name ?? x.sourceId ?? x.source, x.after]),
          );
        assert.deepEqual(entries(p.items.filter((x) => x.selected)), changes);
        assert.equal(p.nextOffset ?? p.next ?? null, null);
        assert(p.token);
        if (key === "shortcuts") {
          assert.equal(p.conflictCount, 0);
          assert.equal(p.items[0].command, "outline");
        }
        if (key === "appearance") assert.equal(p.scope, "allVaults");
        const req = { ...args, token: p.token, source, reviewed: true };
        const bad = {
          editor_settings: { tabSize: 2 },
          property_types: { types: { Priority: "text" } },
          core_plugins: { outline: false },
          shortcuts: { "outline:open": [] },
          appearance: { accentColor: "#ffaabb" },
        };
        await call(tool, { ...req, source: JSON.stringify(bad[key]) }, true);
        const fresh = await inspect(key, args);
        assert.deepEqual(fresh.items, p.items);
        await call(tool, { ...req, token: fresh.token });
        const saved = await inspect(key);
        for (const [name, value] of Object.entries(changes)) {
          const item = saved.items.find(
            (x) => (x.name ?? x.sourceId ?? x.source) === name,
          );
          assert.deepEqual(item.before, value, key);
          assert.deepEqual(item.after, value, key);
          // Without "only", hotkey imports select all supported commands,
          // including unchanged rows. Only the changes count governs writes.
          if (key === "shortcuts") {
            assert(item.selected && item.selectable);
            assert.equal(item.status, "unchanged");
          } else assert(!item.selected);
        }
        assert.equal(saved.changes, key === "editor_settings" ? 1 : 0);
        if (key === "editor_settings")
          assert.equal(
            saved.items.find((x) => x.source === "foldHeading").before,
            "true",
          );
        assert.deepEqual(await readFile(join(root, path)), original);
      }
      console.log("settingsImportReview OK");
    } else if (scenario === "uriReviewAndOpen") {
      await call("desktop_open", { path });
      await delay(400);
      const uri =
        "obsidian://new?file=" +
        encodeURIComponent("Lab/Заметка") +
        "&content=" +
        encodeURIComponent("# Заголовок\n\nТекст.");
      const check = (uri) => call("desktop_uri", { uri }),
        dispatch = async (uri) =>
          call("desktop_open_uri", { uri, token: (await check(uri)).token }),
        review = () => call("desktop_uri_review");
      const target = "Lab/Заметка.md",
        file = join(root, target),
        expected = "# Заголовок\n\nТекст.";
      const before = await check(uri);
      assert.equal(before.operation, "create");
      assert.equal(before.path, target);
      assert.deepEqual(before.foldersToCreate, ["Lab"]);
      assert.equal(before.insert, expected);
      assert.equal(before.callback, null);
      await call(
        "desktop_open_uri",
        { uri: uri + "X", token: before.token },
        true,
      );
      for (const operation of ["cancel", "confirm"]) {
        await dispatch(uri);
        await delay(200);
        const { token, ...dialog } = await review();
        const { token: previewToken, ...plan } = before;
        assert.deepEqual(dialog, plan);
        await call(
          "desktop_uri_control",
          { operation, token, path: "Wrong.md" },
          true,
        );
        await assert.rejects(readFile(file), { code: "ENOENT" });
        await call("desktop_uri_control", { operation, token, path: target });
        if (operation === "cancel")
          await assert.rejects(readFile(file), { code: "ENOENT" });
      }
      await delay(350);
      assert.equal(await readFile(file, "utf8"), expected);
      await call("desktop_open", { path });
      await delay(300);
      await dispatch("chekakobs://open?file=" + encodeURIComponent(target));
      await delay(350);
      assert.equal((await call("desktop_status")).note.path, target);
      assert.equal(await readFile(file, "utf8"), expected);
      console.log("uriReviewAndOpen OK");
    } else if (scenario === "canvasReviewMove") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.canvas",
        file = join(root, doc),
        original = await readFile(file, "utf8");
      await call("desktop_open_document", { path: doc });
      await delay(400);
      const read = (args = {}) =>
        call("desktop_canvas", { path: doc, ...args });
      const c = await read(),
        revision = c.revision,
        at = { path: doc, revision };
      await call("desktop_canvas_navigate", { ...at, node: "a" });
      await delay(200);
      const nudge = async (operation) =>
        call("desktop_canvas_nudge", {
          ...at,
          token: (await read()).movement.token,
          operation,
        });
      const r = await read();
      const [a, b] = r.items.map((x) => x.viewportRect);
      const points = {
        x: Math.round(a.x + a.width / 2),
        y: Math.round(a.y),
        endX: Math.round(b.x + b.width / 2),
        endY: Math.round(b.y),
      };
      const wire = await call("desktop_canvas_wire", {
        ...at,
        token: r.movement.token,
        ...points,
      });
      assert.equal(wire.wireAction, "connect");
      assert.equal(wire.source.node, "a");
      assert.equal(wire.target.node, "b");
      await call("desktop_canvas_draft", {
        ...at,
        ...points,
        operation: "wirePreview",
        wireAction: wire.wireAction,
        token: wire.token,
      });
      const d = (await read()).draft;
      assert.equal(d.kind, "connection");
      assert(d.preview && d.canPlan);
      assert.equal(d.unknownFieldCount, 3);
      await call("desktop_canvas_draft", {
        ...at,
        operation: "cancel",
        token: d.token,
        discard: true,
      });
      assert.equal((await read()).draft, null);
      assert.equal(await readFile(file, "utf8"), original);
      await nudge("right");
      const m = (await read()).movement;
      assert.equal(m.preview.dx, 1);
      assert.equal(m.preview.id, "a");
      const p = await call("desktop_canvas_plan", {
        ...at,
        operation: "movePreview",
        token: m.token,
      });
      assert.equal(p.nextOffset, null);
      assert.equal(p.totalBytes, Buffer.byteLength(p.review));
      const diff = JSON.parse(p.review);
      assert.equal(diff.preservedFields, 3);
      assert.equal(diff.removedFields, 0);
      assert.equal(diff.copiedFields, 0);
      assert.deepEqual(diff.targets, [{ node: "a" }]);
      assert.equal(diff.arrangementImpact.newOverlaps, 0);
      assert(diff.preview.includes("x = 1"));
      assert(diff.preview.includes("y = 0"));
      for (const [i, field] of [
        '"custom":{"version":3}',
        '"extra":"preserve"',
        '"custom":true',
      ].entries())
        assert(diff.extraFields[i].includes(field));
      assert.equal(await readFile(file, "utf8"), original);
      const apply = {
        path: doc,
        plan: p.plan,
        approval: p.approval,
        reviewed: true,
      };
      await call("desktop_document_apply", apply);
      const expected = JSON.parse(original);
      expected.nodes[0].x = 1;
      assert.deepEqual(JSON.parse(await readFile(file, "utf8")), expected);
      await call("desktop_document_apply", apply, true);
      assert.deepEqual(JSON.parse(await readFile(file, "utf8")), expected);
      console.log("canvasReviewMove OK");
    } else if (scenario === "canvasLinkedTask") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.canvas",
        file = join(root, doc),
        original = await readFile(file, "utf8");
      await call("desktop_open_document", { path: doc });
      await delay(400);
      const read = (args = {}) =>
        call("desktop_canvas", { path: doc, ...args });
      const c = await read(),
        revision = c.revision,
        at = { path: doc, revision };
      const note = join(root, "Edit.md"),
        before = await readFile(note, "utf8");
      const tasks = await read({ revision, tasksFor: "b" });
      assert.equal(tasks.notePath, "Edit.md");
      const t = tasks.items[0];
      assert(t.display.inPreview && !t.checked);
      assert.equal(t.caption, "Первый");
      const change = {
        ...at,
        node: "b",
        notePath: tasks.notePath,
        noteRevision: tasks.noteRevision,
        line: t.line,
        checked: true,
      };
      await call(
        "desktop_canvas_note_task",
        { ...change, notePath: path },
        true,
      );
      assert.equal(await readFile(note, "utf8"), before);
      await call("desktop_canvas_note_task", change);
      const after = before.replace("[ ]", "[x]");
      assert.equal(await readFile(note, "utf8"), after);
      await call(
        "desktop_canvas_note_task",
        { ...change, checked: false },
        true,
      );
      assert.equal(await readFile(note, "utf8"), after);
      await delay(400);
      const actions = await read({ revision, actionsFor: "b" });
      const a = actions.items.find((x) => x.kind === "note");
      assert.equal(a.path, "Edit.md");
      await call("desktop_canvas_open", {
        ...at,
        node: "b",
        index: a.index,
        token: a.token,
      });
      await delay(300);
      assert.equal((await call("desktop_status")).note.path, a.path);
      assert.equal(await readFile(file, "utf8"), original);
      console.log("canvasLinkedTask OK");
    } else if (scenario === "canvasBasePreview") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.canvas",
        file = join(root, doc),
        original = await readFile(file, "utf8");
      await call("desktop_open_document", { path: doc });
      await delay(400);
      const read = (args = {}) =>
        call("desktop_canvas", { path: doc, ...args });
      const c = await read(),
        revision = c.revision,
        at = { path: doc, revision };
      const code = () => read({ revision, codeFor: "a" }),
        preview = () => read({ revision, previewFor: "a" });
      const sample = async () => {
        for (let i = 0; i < 80; i++) {
          const s = (await preview()).items[0]?.documents?.samples?.["0"];
          if (s?.state === "ready") return s.sample;
          await delay(100);
        }
        assert.fail("Canvas Bases timeout");
      };
      const initial = await sample();
      assert.equal(initial.name, "Primary");
      assert(initial.views[1].available);
      await call("desktop_canvas_base_view", {
        ...at,
        sampleId: initial.sampleId,
        viewIndex: 1,
      });
      assert.equal((await sample()).name, "Tiles");
      const control = async (action) => {
        const s = await code();
        await call("desktop_canvas_code_control", {
          ...at,
          codeFor: "a",
          codeToken: s.codeToken,
          index: 0,
          action,
        });
        return (await code()).items[0];
      };
      assert((await control("baseSource")).baseSource);
      assert((await control("collapse")).folded);
      assert(!(await control("expand")).folded);
      assert(!(await control("basePreview")).baseSource);
      assert.equal((await sample()).name, "Tiles");
      assert.equal(await readFile(file, "utf8"), original);
      console.log("canvasBasePreview OK");
    } else if (
      scenario === "baseRangeReview" ||
      scenario === "baseRangeConflict"
    ) {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.base",
        file = join(root, doc),
        original = await readFile(file, "utf8");
      await call("desktop_open_document", { path: doc });
      await delay(400);
      const read = async () => {
        for (let i = 0; i < 80; i++) {
          const b = await call("desktop_base", { path: doc });
          assert(!b.viewIssue, JSON.stringify(b.viewIssue));
          if (!b.rowsPending && !b.checking && b.tableHeader) return b;
          await delay(100);
        }
        assert.fail("pending");
      };
      const initial = await read();
      const plan = async (tool, opts) =>
        call("desktop_" + tool + "_plan", {
          path: doc,
          token: (await read()).token,
          ...opts,
        });
      const apply = async ({ path, plan, approval }, fail = false) =>
        call(
          "desktop_document_apply",
          { path, plan, approval, reviewed: true },
          fail,
        );
      const [a, b] = initial.table.rows;
      const nav = async (args) =>
        call("desktop_base_navigate", {
          path: doc,
          token: (await read()).token,
          ...args,
        });
      const cell = async () =>
        plan("cell", {
          operation: "set",
          row: a.index,
          column: 1,
          property: "status",
          notePath: a.path,
          noteRevision: (await call("read_note", { path: a.path })).revision,
          item: 0,
          value: "done",
        });
      const range = async () => {
        await nav({
          rangeAction: "rectangle",
          cellRow: a.index,
          cellColumn: 1,
          cellPath: a.path,
          endRow: b.index,
          endColumn: 1,
          endPath: b.path,
        });
        return plan("range", { mode: "values", tsv: "first\nsecond" });
      };
      const paths = [a.path, b.path];
      assert.deepEqual(paths, ["Rows/Alpha.md", "Rows/Beta.md"]);
      const content = () =>
        Promise.all(paths.map((p) => readFile(join(root, p), "utf8")));
      const [alpha, beta] = await content();
      function review(p) {
        assert.equal(p.nextOffset, null);
        assert.equal(p.totalBytes, Buffer.byteLength(p.review));
        return JSON.parse(p.review);
      }
      const single = await cell(),
        change = review(single);
      assert.equal(change.target, a.path);
      assert.equal(change.before, "status: active");
      assert.equal(change.after, "status: done");
      await apply(single);
      const done = alpha.replace("active", "done");
      assert.deepEqual(await content(), [done, beta]);
      await delay(400);
      const paste = await range(),
        diff = review(paste);
      assert.equal(diff.changeCount, 2);
      assert.deepEqual(diff.pasteArea.rowPaths, paths);
      assert.deepEqual(
        diff.notes.map((x) => x.changes),
        [
          [{ key: "status", before: "done", after: "first" }],
          [{ key: "status", before: "active", after: "second" }],
        ],
      );
      if (scenario === "baseRangeConflict") {
        const external = beta.replace("active", "external");
        await writeFile(join(root, b.path), external);
        await apply(paste, true);
        await delay(400);
        assert.deepEqual(await content(), [done, external]);
      } else {
        await apply(paste);
        assert.deepEqual(await content(), [
          alpha.replace("active", "first"),
          beta.replace("active", "second"),
        ]);
        await apply(paste, true);
        // Recreate an interruption after both file writes but before journal cleanup.
        // Revisions come from this synthetic vault, including its BOM and CRLF.
        const folder = join(profile, "CheKakObs", "base-range");
        const dirs = await require("node:fs/promises").readdir(folder);
        assert.equal(dirs.length, 1);
        assert.match(dirs[0], /^[a-f0-9]{64}$/);
        const journal = join(folder, dirs[0], "settings.json");
        assert.equal(JSON.parse(await readFile(journal, "utf8")), null);
        const entries = [];
        for (const note of diff.notes) {
          const { revision: after, text: body } = await call("read_note", {
            path: note.path,
          });
          const { before: old, after: value } = note.changes[0];
          const start = body.indexOf(value);
          assert(start > 0);
          entries.push({
            path: note.path,
            before: note.revision,
            after,
            undo: [{ key: "status", start, length: value.length, old }],
          });
        }
        // The first note may have been opened at startup. Wait for its
        // editor to receive the new revision before simulating a crash.
        async function waitForRows(field) {
          for (let n = 0; n < 100; n++) {
            const owners = await call("desktop_save_states");
            assert.equal(owners.nextOffset, null);
            if (
              owners.items.every(({ path, save, externalPending }) => {
                const row = entries.find((x) => x.path === path);
                return (
                  !row ||
                  (!externalPending &&
                    !save.dirty &&
                    save.baseRevision === row[field])
                );
              })
            )
              return;
            await delay(100);
          }
          assert.fail(
            "Open row editors did not reload " + field + " revisions",
          );
        }
        await waitForRows("after");
        await writeFile(
          journal,
          JSON.stringify({
            created: {
              secs_since_epoch: Math.floor(Date.now() / 1000),
              nanos_since_epoch: 0,
            },
            base: doc,
            revision: diff.revision,
            entries,
          }),
        );
        await nav({ refresh: true });
        const recover = async (action) => {
          let state = await read();
          for (let n = 0; n < 80 && !state.interruptedRange; n++) {
            await delay(80);
            state = await read();
          }
          assert.equal(state.interruptedRange, true);
          return call("desktop_range_recovery_plan", { path: doc, action });
        };
        const keep = review(await recover("keep"));
        assert.equal(keep.recovery.action, "keep");
        assert.deepEqual(
          keep.recovery.states.map((row) => row[1]),
          ["applied", "applied"],
        );
        const restore = await recover("restore");
        const recovery = review(restore);
        assert.equal(recovery.recovery.action, "restore");
        assert.equal(recovery.changeCount, 2);
        await apply(restore);
        assert.deepEqual(await content(), [done, beta]);
        assert.equal(JSON.parse(await readFile(journal, "utf8")), null);
        await apply(restore, true);
        await waitForRows("before");
        await nav({ refresh: true });
        let final = await read();
        for (let n = 0; n < 80 && final.interruptedRange; n++) {
          await delay(80);
          final = await read();
        }
        assert.equal(final.interruptedRange, false);
      }
      assert.equal(await readFile(file, "utf8"), original);
      console.log(scenario + " OK");
    } else if (scenario === "baseRenameReview") {
      await call("desktop_open", { path });
      await delay(400);
      const doc = "Lab.base",
        file = join(root, doc),
        original = await readFile(file, "utf8");
      await call("desktop_open_document", { path: doc });
      await delay(400);
      const read = async () => {
        for (let i = 0; i < 80; i++) {
          const b = await call("desktop_base", { path: doc });
          assert(!b.viewIssue, JSON.stringify(b.viewIssue));
          if (!b.rowsPending && !b.checking && b.tableHeader) return b;
          await delay(100);
        }
        assert.fail("pending");
      };
      const initial = await read();
      const plan = async (tool, opts) =>
        call("desktop_" + tool + "_plan", {
          path: doc,
          token: (await read()).token,
          ...opts,
        });
      const apply = async ({ path, plan, approval }, fail = false) =>
        call(
          "desktop_document_apply",
          { path, plan, approval, reviewed: true },
          fail,
        );
      assert.equal(initial.views[0], "List");
      const rename = await plan("base", { operation: "rename", name: "Tasks" });
      assert.equal(rename.nextOffset, null);
      const diff = JSON.parse(rename.review);
      assert.deepEqual(diff.extraFields, ["custom"]);
      const expected = original.replace("name: List", 'name: "Tasks"');
      assert.equal(diff.preview, expected);
      assert.equal(diff.evaluation.viewLinks.targets[0].links.count, 0);
      assert.equal(await readFile(file, "utf8"), original);
      await apply(rename);
      assert.equal(await readFile(file, "utf8"), expected);
      assert.deepEqual((await read()).views, ["Tasks", "Board"]);
      console.log("baseRenameReview OK");
    } else if (scenario === "embeddedBaseViews") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Embed.md" });
      await delay(400);
      const read = (opts = {}) => call("desktop_base_embeds", opts);
      const block = async () => {
        for (let i = 0; i < 80; i++) {
          const s = await read(),
            b = s.blocks?.[0];
          if (b?.snapshot && !b.pending && !b.rowsPending && !b.checking)
            return b;
          await delay(100);
        }
        assert.fail("pending embed");
      };
      const ctl = async (operation, args = {}) => {
        const s = await read();
        await call("desktop_base_embed_control", {
          token: s.token,
          row: s.blocks[0].row,
          operation,
          ...args,
        });
        await delay(250);
      };
      const originals = () =>
        Promise.all(
          ["Lab.base", "Embed.md"].map((p) => readFile(join(root, p))),
        );
      const before = await originals(),
        first = await block();
      assert.equal(first.file, "Lab.base");
      assert.equal(first.viewKind, "table");
      assert.equal(first.total, 2);
      await ctl("view", { viewIndex: 1 });
      assert.equal((await block()).viewKind, "cards");
      await ctl("view", { viewIndex: 0 });
      assert.equal((await block()).viewKind, "table");
      await ctl("sort", { column: 0, descending: true });
      const sorted = await block();
      assert.equal(sorted.sortColumn, 0);
      assert(sorted.descending);
      await ctl("restoreOrder");
      assert.equal((await block()).sortColumn, null);
      await ctl("source");
      assert((await block()).source);
      await ctl("table");
      assert(!(await block()).source);
      assert.deepEqual(await originals(), before);
      console.log("embeddedBaseViews OK");
    } else if (scenario === "pictureDock") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const embeds = () => call("desktop_media_embeds"),
        pic = (detached = false) =>
          call("desktop_picture", { path: "Lab.png", detached }),
        control = (operation, args = {}) =>
          call("desktop_picture_control", {
            path: "Lab.png",
            operation,
            ...args,
          });
      const e = await embeds();
      const openArgs = {
        path: "Lab.png",
        row: e.items[0].row,
        token: e.token,
        operation: "open",
      };
      await call(
        "desktop_open_embed",
        { ...openArgs, path: "wrong.png" },
        true,
      );
      await call("desktop_open_embed", openArgs);
      async function waitPicture(detached = false) {
        for (let i = 0; i < 80; i++) {
          const state = await pic(detached);
          assert.equal(state.error, null);
          if (state.ready) return state;
          await delay(100);
        }
        assert.fail("Image did not finish loading");
      }
      const initial = await waitPicture();
      assert(initial.ready && initial.fit);
      assert.deepEqual(initial.dimensions, [2048, 1536]);
      await control("native");
      await delay(250);
      const native = await pic();
      assert.equal(native.scale, 1);
      assert(!native.fit);
      assert(native.maxX > 15 && native.maxY > 25);
      await control("pan", { x: 15, y: 25 });
      await delay(200);
      const pan = await pic();
      assert.deepEqual([pan.x, pan.y], [15, 25]);
      await control("zoomIn");
      assert((await pic()).scale > 1);
      await control("zoomOut");
      assert.equal((await pic()).scale, 1);
      await control("fit");
      assert((await pic()).fit);
      await control("detach");
      const separate = await waitPicture(true);
      assert(separate.ready);
      assert.equal(separate.originWindow, null);
      await control("dock", { detached: true });
      assert.deepEqual((await waitPicture()).dimensions, initial.dimensions);
      await control("close");
      assert.equal((await call("desktop_status")).note.path, "Edit.md");
      assert.equal((await embeds()).items[0].path, "Lab.png");
      console.log("pictureDock OK");
    } else if (scenario === "silentVideo") {
      await call("desktop_open", { path });
      await delay(400);
      const media = "Lab.mp4";
      await call("desktop_open_document", { path: media });
      await delay(600);
      const videos = () => call("desktop_videos", { path: media });
      const player = (await videos()).items[0].player,
        at = { path: media, player };
      const video = () => call("desktop_video", at),
        act = (operation, args = {}, fail = false) =>
          call("desktop_video_control", { ...at, operation, ...args }, fail);
      async function until(test) {
        let s;
        for (let i = 0; i < 100; i++) {
          s = await video();
          assert(!s.engineFailed && !s.error, JSON.stringify(s));
          if (test(s)) return s;
          await delay(100);
        }
        assert.fail(JSON.stringify(s));
      }
      const initial = await until(
        (s) => s.durationMs === 8000 && s.readyState >= 2,
      );
      assert.equal(initial.hasAudioTrack, false);
      assert.equal(initial.playing, false);
      await act("speed", { speedPercent: 150 });
      await act("mute", { muted: true });
      await act("seek", { positionMs: 2400 });
      const seek = await until((s) => !s.seeking && s.timestampMs === 2400);
      assert.equal(seek.speedPercent, 150);
      assert(seek.muted);
      const link = await call("desktop_video_link", {
        ...at,
        positionMs: seek.timestampMs,
      });
      assert(link.link.includes("Lab.mp4#t=2.400"));
      assert.equal(
        new URL(link.uri).searchParams.get("file"),
        "Lab.mp4#t=2.400",
      );
      await act("seek", { positionMs: 8000 }, true);
      await act("play");
      await until((s) => s.playing && s.positionMs > 2500);
      await act("pause");
      const paused = await until((s) => !s.playing);
      await delay(250);
      assert.equal((await video()).positionMs, paused.positionMs);
      const move = async (operation) => {
        const current = (await videos()).items[0];
        await call("desktop_video_window", {
          path: media,
          player: current.player,
          operation,
        });
        await delay(400);
        return (await videos()).items;
      };
      const detached = await move("detach");
      assert.equal(detached.length, 1);
      assert.equal(detached[0].location, "window");
      const docked = await move("dock");
      assert.equal(docked[0].location, "tab");
      assert.equal(docked[0].state.playing, false);
      assert.equal((await move("close")).length, 0);
      console.log("silentVideo OK");
    } else if (scenario === "queryAndVim") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      const initial = (await clean()).text;
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });

      const icons = await call("desktop_callout_icons", { query: "book-open" });
      assert(
        icons.items.some(
          (x) => x.name === "book-open" && x.css === "lucide-book-open",
        ),
      );
      const styles = await call("desktop_css_colors");
      assert.equal(styles.theme.layer, "effective");
      assert.equal(styles.import.loadsExternalResources, false);
      assert(styles.items.some((x) => x.variable.startsWith("--callout-")));
      const readQuery = () => call("desktop_query_blocks");
      let q = await readQuery();
      for (let n = 0; n < 50 && q.blocks[0]?.pending; n++) {
        await delay(100);
        q = await readQuery();
      }
      assert.equal(q.blocks[0].query, "content:quartz");
      assert(q.blocks[0].matches >= 1);
      for (const expected of [true, false]) {
        await call("desktop_query_control", {
          operation: "toggleExplain",
          token: q.token,
          row: q.blocks[0].row,
        });
        q = await readQuery();
        assert.equal(q.blocks[0].explain, expected);
      }
      const key = "vimMode";
      await call("desktop_set_setting", {
        key,
        expected: "false",
        value: "true",
      });
      await select(0);
      const request = { token: (await editor()).token, command: "x" };
      const preview = await call("desktop_vim", request);
      assert.equal(preview.applied, false);
      assert.equal(preview.before, "A");
      assert.equal(preview.after, "");
      assert.equal((await editor()).text, initial);
      await call("desktop_vim", { ...request, confirm: preview.confirm });
      assert.equal((await clean()).text, initial.slice(1));
      await call("desktop_undo", { token: (await editor()).token });
      assert.equal((await clean()).text, initial);
      await call("desktop_set_setting", {
        key,
        expected: "true",
        value: "false",
      });
      console.log("queryAndVim OK");
    } else if (scenario === "localReader") {
      await call("desktop_open", { path });
      await delay(400);
      const html =
        "<html><head><title>Lab Notes</title></head><body><article><h1>Quartz</h1><p>Quartz is a synthetic test keyword. A second quartz occurrence for search.</p></article></body></html>";
      const server = require("node:http").createServer((req, res) => {
        res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
        res.end(html);
      });
      await new Promise((ok, fail) =>
        server.once("error", fail).listen(0, "127.0.0.1", ok),
      );
      try {
        const url = "http://127.0.0.1:" + server.address().port + "/lab";
        const opened = await call("desktop_web_open", {
          url,
          reviewed: true,
          mode: "reader",
          paneType: "tab",
        });
        assert(opened.dispatched && opened.textOnly);
        await delay(400);
        const getView = async () =>
          (await call("desktop_views")).views.find(
            (x) => x.pagePosition === opened.pagePosition,
          ).view;
        const web = async () => call("desktop_web", { view: await getView() });
        let state;
        for (let n = 0; n < 100; n++) {
          state = await web();
          if (state.failed || (state.loaded && !state.readerPending)) break;
          await delay(100);
        }
        assert.equal(state.failed, false, state.message);
        assert.equal(state.url, url);
        assert.match(state.text, /synthetic test keyword/);
        const session = await call("desktop_page_session", {
          view: state.view,
        });
        assert.equal(session.page.kind, "web");
        assert.equal(session.page.target, url);
        assert.equal(session.page.remembered, false);
        const act = async (operation, args = {}) => {
          const { view, token } = await web();
          await call("desktop_web_control", {
            view,
            token,
            operation,
            ...args,
          });
        };
        await act("openFind");
        for (const [caseSensitive, count] of [
          [false, 3],
          [true, 1],
        ]) {
          await act("find", {
            query: "quartz",
            wholeWord: true,
            caseSensitive,
          });
          assert.equal((await web()).find.count, count);
        }
        await act("closeFind");
        assert.equal((await web()).find, null);
        await act("clip");
        const clip = () => call("desktop_clip");
        const control = async (operation, args = {}) =>
          call("desktop_clip_control", {
            operation,
            token: (await clip()).token,
            ...args,
          });
        const entry = await clip();
        assert.equal(entry.url, url);
        assert.equal(entry.phase, "input");
        await control("preview");
        const review = await clip();
        assert.equal(review.phase, "review");
        await control("remember", { site: review.site });
        await control("close");
        const rules = await call("desktop_clip_rules");
        assert.deepEqual(
          rules.items.map((x) => x.site),
          [review.site],
        );
        const remove = { site: review.site, token: rules.token };
        await call("desktop_clip_forget", remove);
        assert.equal((await call("desktop_clip_rules")).total, 0);
        await call("desktop_clip_forget", remove, true);
        await assert.rejects(readFile(join(root, review.path)), {
          code: "ENOENT",
        });
        const secondUrl = url + "/other";
        const second = await call("desktop_web_open", {
          url: secondUrl,
          mode: "reader",
          paneType: "tab",
          reviewed: true,
        });
        await delay(500);
        const pages = (await call("desktop_views")).views;
        const view = pages.find(
          (p) => p.pagePosition === second.pagePosition,
        ).view;
        const before = pages.find(
          (p) => p.pagePosition === opened.pagePosition,
        ).view;
        assert.equal(
          (await call("desktop_move_page", { view, before })).changed,
          true,
        );
        assert.equal((await web()).url, secondUrl);
        await act("close");
        assert.equal((await web()).url, url);
        await act("close");
        assert(
          !(await call("desktop_views")).views.some(
            (x) => x.pagePosition === opened.pagePosition,
          ),
        );
      } finally {
        server.close();
      }
      console.log("localReader OK");
    } else if (scenario === "localMetadata") {
      await call("desktop_open", { path });
      await delay(400);
      const ext = (operation, args = {}) =>
        call("desktop_extensions", { operation, ...args });
      const list = await ext("list");
      assert.equal(list.capabilities.javascript, false);
      assert.equal(list.total, 0);
      const id = "lab";
      for (const operation of ["import", "update", "remove"]) {
        const source = JSON.stringify({
          api: 1,
          id,
          name: "Lab",
          author: "Lab",
          version: operation === "update" ? "1.0.1" : "1.0.0",
          commands: [{ id: "show", name: "Show", action: { type: "outline" } }],
        });
        const args =
          operation === "remove"
            ? { id }
            : operation === "import"
              ? { source }
              : { source, id };
        const plan = await ext(operation, args);
        const action = {
          ...args,
          operation,
          token: plan.token,
          reviewed: true,
        };
        await call("desktop_extension_control", action);
        const current = await ext("list");
        assert.equal(current.total, operation === "remove" ? 0 : 1);
        if (current.total) {
          assert.equal(current.items[0].enabled, false);
          assert.equal(
            current.items[0].package.version,
            JSON.parse(source).version,
          );
        }
        await call("desktop_extension_control", action, true);
      }
      const status = () => call("desktop_updates");
      let s = await status();
      assert.equal(s.phase, "idle");
      await call("desktop_update_control", {
        token: s.token,
        operation: "inspectInstall",
      });
      for (let n = 0; n < 200; n++) {
        s = await status();
        if (!s.busy) break;
        await delay(100);
      }
      assert.equal(s.phase, "installReport");

      console.log("localMetadata OK");
    } else if (scenario === "windowTransfer") {
      await call("desktop_open", { path });
      await delay(400);
      const tree = await call("desktop_tree");
      for (const format of ["path", "absolute"]) {
        const p = await call("desktop_tree_copy_preview", {
          token: tree.token,
          path,
          format,
        });
        assert.equal(p.state, "preview");
        if (format === "path") assert.equal(p.text, path);
        else {
          assert.equal(p.redacted, true);
          assert(!("text" in p));
        }
      }
      const views = () => call("desktop_views");
      const note = async (path) =>
        (await views()).views.find((x) => x.path === path);
      const second = "Second.md";
      if (isolatedClipboard()) {
        await call("desktop_copy_view", {
          view: (await note(path)).view,
          format: "path",
        });
        assert.equal(readIsolatedClipboard(), path);
      }
      await call("desktop_open", { path: second });
      await delay(400);
      await call("desktop_window_move", {
        view: (await note(second)).view,
        operation: "detach",
      });
      await delay(700);
      const otherView = (await views()).views.find(
        (x) => x.window !== "main" && x.path === second,
      );

      assert.notEqual(otherView.window, "main");
      await call("desktop_open", { path });
      await delay(300);
      await execute("menu");
      const menu = await call("desktop_tab_menu");
      const window = otherView.window;
      assert(menu.items.some((item) => item.window === window));
      await call("desktop_tab_menu_move", { token: menu.token, window });
      await delay(400);
      const moved = await views();
      assert(moved.views.some((x) => x.window === window && x.path === path));
      assert.equal(
        moved.windowStates[window].screen,
        moved.windowStates.main.screen,
      );
      await call("desktop_tab_menu_move", { token: menu.token, window }, true);

      console.log("windowTransfer OK");
    } else if (scenario === "nativeAlias") {
      await call("desktop_open", { path });
      await delay(400);
      // The fixture is a JSON alias for a native command. No script or plugin code.
      const id = "native-alias";
      const builtin = { type: "newTab" };
      const source = JSON.stringify({
        api: 1,
        id,
        name: "Local",
        author: "Lab",
        version: "1.0.0",
        commands: [{ id: "open", name: "New", action: builtin }],
      });
      async function change(operation, args = { id }) {
        const { token } = await call("desktop_extensions", {
          operation,
          ...args,
        });
        await call("desktop_extension_control", {
          operation,
          ...args,
          token,
          reviewed: true,
        });
      }
      await change("import", { source });
      await change("enable");
      const key = "package:" + id + ":open";
      const palette = await call("desktop_palette", { filter: key });
      const item = palette.items.find((x) => x.id === key);
      assert(item?.enabled);
      assert.deepEqual(item.builtin, builtin);
      const request = {
        id: key,
        token: palette.token,
        targetToken: item.targetToken,
        reviewed: true,
      };
      const count = async () => (await call("desktop_views")).views.length;
      const initial = await count();
      await call(
        "desktop_follow_shortcut",
        { ...request, targetToken: "0".repeat(64) },
        true,
      );
      assert.equal(await count(), initial);
      const result = await call("desktop_follow_shortcut", request);
      assert.deepEqual(result.builtin, builtin);
      assert.equal(await count(), initial + 1);
      await change("disable");
      await call("desktop_follow_shortcut", request, true);
      assert.equal(await count(), initial + 1);
      await change("remove");
      console.log("nativeAlias OK");
    } else if (scenario === "conflictKeepBoth") {
      await call("desktop_open", { path });
      await delay(400);
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const editor = () => call("desktop_editor");
      async function clean() {
        for (let i = 0; i < 80; i++) {
          const s = await editor();
          if (!s.dirty && !s.saving) return s;
          await delay(100);
        }
        assert.fail("autosave");
      }
      assert.equal((await clean()).text, "Alpha beta\n");
      const select = async (anchor, head = anchor) =>
        call("desktop_select", { token: (await editor()).token, anchor, head });

      await select(0, 5);
      await call("desktop_editor_command", {
        token: (await editor()).token,
        id: "bold",
      });
      const disk = "Changed externally\n";
      await writeFile(join(root, "Edit.md"), disk);
      const conflicts = () => call("desktop_conflicts");
      let list;
      for (let n = 0; n < 65; n++) {
        list = await conflicts();
        if (list.total || list.phase !== "list") break;
        await delay(100);
      }

      assert.equal(list.items[0].save.phase, "conflict");
      const action = async (operation, args = {}, fail = false) =>
        call(
          "desktop_conflict_control",
          {
            operation,
            token: (await conflicts()).token,
            path: "Edit.md",
            ...args,
          },
          fail,
        );
      await action("inspect");
      await delay(400);
      const review = await conflicts();
      assert.equal(review.phase, "compare");
      assert.deepEqual(
        review.items.map((x) => x.text),
        [disk.trim(), "**Alpha** beta"],
      );
      await action("choose", { block: 1, side: "disk" });
      assert.equal((await conflicts()).manualChoices, 1);
      await action("undoChoice");
      assert.equal((await conflicts()).manualChoices, 0);
      const both = await action("keepBoth");
      let receipt;
      for (let n = 0; n < 100; n++) {
        const state = await call("desktop_conflicts", {
          writeId: both.lastWrite.id,
        });
        receipt = state.lastWrite;
        if (receipt?.state !== "writing") break;
        await delay(80);
      }
      assert.equal(receipt.id, both.lastWrite.id);
      assert.equal(receipt.state, "saved");
      assert.notEqual(receipt.path, "Edit.md");
      assert.equal(await readFile(join(root, "Edit.md"), "utf8"), disk);
      assert.equal(
        await readFile(join(root, receipt.path), "utf8"),
        "**Alpha** beta\n",
      );
      assert.equal((await conflicts()).total, 0);
      console.log("conflictKeepBoth OK");
    } else if (scenario === "localSyncHistory") {
      await call("desktop_open", { path });
      await delay(400);
      const histories = async () =>
        (await call("desktop_sync_history")).windows;
      let windows = [];
      for (let n = 0; n < 100; n++) {
        windows = await histories();
        if (windows.length) break;
        await delay(80);
      }
      assert.equal(windows.length, 1);
      const { historyWindow } = windows[0];
      const readHistory = async () => {
        for (let n = 0; n < 100; n++) {
          const s = await call("desktop_sync_history", { historyWindow });
          if (!s.loading) {
            assert.equal(s.failed, false);
            assert(s.controlsAvailable);
            return s;
          }
          await delay(80);
        }
        assert.fail("Sync history loading");
      };
      const act = async (operation, args = {}, fail = false) =>
        call(
          "desktop_sync_history_control",
          {
            historyWindow,
            token: (await readHistory()).token,
            operation,
            ...args,
          },
          fail,
        );
      const first = await readHistory();
      assert.equal(first.path, path);
      assert.equal(first.remote, false);
      assert.equal(first.shareText, false);
      assert.equal(first.total, 42);
      assert.equal(first.pages, 2);
      assert.equal(first.selected, "42");
      assert.equal(first.previous, "41");
      assert(!("text" in first));
      await call(
        "desktop_sync_history",
        { historyWindow, token: first.token, includeText: true },
        true,
      );
      await act("compare");
      assert.deepEqual((await readHistory()).difference, {
        added: 1,
        removed: 1,
      });
      await act("text");
      assert.equal((await readHistory()).difference, null);
      await act("page", { index: 1 });
      assert.deepEqual(
        (await readHistory()).versions.map((x) => x.version),
        ["2", "1"],
      );
      await act("select", { version: "42" }, true);
      await act("select", { version: "1" });
      assert.equal((await readHistory()).selected, "1");
      await act("compare", {}, true);
      await act("refresh");
      assert.equal((await readHistory()).selected, "42");
      await act("close");
      assert.equal((await histories()).length, 0);
      await call("desktop_sync_history", { historyWindow }, true);
      assert.deepEqual(await readFile(syncDb), archiveBytes);
      console.log("localSyncHistory OK");
    } else if (scenario === "graphDetails" || scenario === "graphNavigation") {
      await call("desktop_open", { path });
      await delay(400);
      await execute("graph");
      await delay(200);
      async function read(part = "nodes") {
        for (let n = 0; n < 100; n++) {
          const s = await call("desktop_graph", { part });
          if (s.ready && !s.loading) return s;
          await delay(80);
        }
        assert.fail("graph not ready");
      }
      async function doGraph(operation, args = {}, part = "nodes") {
        const { token } = await read();
        console.log("graph", operation);
        await call("desktop_graph_control", { operation, token, ...args });
        await delay(100);
        return read(part);
      }
      const initial = await read();
      assert.equal(initial.nodes, 4);
      if (scenario === "graphNavigation") {
        const nodePath = "In.md";
        const find = async () =>
          (await read()).items.find((x) => x.path === nodePath).index;
        assert.equal((await doGraph("focusCanvas")).canvasFocused, true);
        assert.equal((await doGraph("zoom", { value: 200 })).zoomPercent, 200);
        const before = (await read()).pan;
        assert.notDeepEqual(
          (await doGraph("pan", { dx: 24, dy: -18 })).pan,
          before,
        );
        await doGraph("centerNode", { nodePath });
        assert((await doGraph("fit")).zoomPercent > 0);
        const index = await find();
        assert.equal((await doGraph("focus", { index })).focused, index);
        assert.equal((await doGraph("showLinks", { index: 0 })).linkOffset, 0);
        assert.notEqual(
          (await doGraph("focusLink", { index: 0 })).focused,
          index,
        );
        assert.equal((await doGraph("hideLinks")).linkOffset, null);
        await doGraph("clearFocus");
        await doGraph("moveNode", { index: await find(), dx: 14, dy: 8 });
        assert.equal((await read("pins")).items[0].path, nodePath);
        await doGraph("clearPins");
        if (isolatedClipboard()) {
          for (const op of [
            "copyPath",
            "copyWiki",
            "copyMarkdown",
            "copyLink",
            "copyUri",
            "copyObsidianUri",
          ]) {
            await doGraph(op, { index: await find() });
            const text = readIsolatedClipboard();
            if (op === "copyPath") assert.equal(text, nodePath);
            else if (op.endsWith("Uri")) {
              const uri = new URL(text);
              assert.equal(
                uri.protocol,
                op === "copyUri" ? "chekakobs:" : "obsidian:",
              );
              assert.match(uri.searchParams.get("file"), /^In(\.md)?$/);
            } else if (op === "copyMarkdown")
              assert.match(text, /^\[In\]\(In.md\)$/);
            else assert.equal(text, "[[In]]");
          }
        }
        await doGraph("panel", { visible: true });
        const groups = async (operation, opts = {}) =>
          doGraph(operation, { index: 0, ...opts }, "groups");
        const start = (await doGraph("addGroup", {}, "groups")).items[0].color;
        for (const choice of ["cancelColor", "applyColor"]) {
          await groups("beginColor");
          const state = await groups("previewColor", { color: "#ca8532" });
          assert.equal(state.colorEditor.color, "#CA8532");
          assert.equal(
            (await groups(choice)).items[0].color,
            choice === "applyColor" ? "#ca8532" : start,
          );
        }
        await groups("removeGroup");
        for (const i of [0, 1])
          if (!(await read()).sections[i])
            await doGraph("section", { index: i });
        await doGraph("focusFilter");
        await doGraph("replaceSelection", { query: "file:In" });
        assert.equal((await read()).query, "file:In");
        await doGraph("selectText", { start: 5, end: 7 });
        assert.equal(
          (await doGraph("replaceSelection", { query: "Alone" })).query,
          "file:Alone",
        );
        assert.equal((await doGraph("undoInput")).query, "file:In");
        assert.equal((await doGraph("redoInput")).query, "file:Alone");
        await doGraph("query", { query: "" });
        const { token } = await read();
        await call("desktop_graph_control", { operation: "close", token });
        await execute("local-graph");
        await delay(240);
        const local = await read();
        assert.equal(local.local, path);
        for (const key of ["incoming", "outgoing", "neighborLinks"]) {
          assert.equal((await doGraph(key))[key], !local[key]);
          assert.equal((await doGraph(key))[key], local[key]);
        }
        await call("desktop_graph_control", {
          operation: "close",
          token: (await read()).token,
        });
      } else {
        for (const key of ["tags", "attachments", "existingOnly", "arrows"]) {
          assert.equal((await doGraph(key))[key], !initial[key]);
          assert.equal((await doGraph(key))[key], initial[key]);
        }
        for (const mode of ["Incoming", "Outgoing", "Both"]) {
          assert.equal(
            (await doGraph("highlight" + mode)).highlightMode,
            mode.toLowerCase(),
          );
        }
        for (const index of [0, 3]) {
          const param = initial.parameters[index];
          const value = param.value === param.max ? param.min : param.max;
          assert.equal(
            (await doGraph("parameter", { index, value })).parameters[index]
              .value,
            value,
          );
          assert.equal(
            (await doGraph(index === 0 ? "resetDisplay" : "resetForces"))
              .parameters[index].value,
            param.value,
          );
        }
        assert.equal(
          (await doGraph("panel", { visible: true })).panelVisible,
          true,
        );
        for (const index of [0, 1, 2, 3]) {
          const before = (await read()).sections[index];
          assert.equal(
            (await doGraph("section", { index })).sections[index],
            !before,
          );
          assert.equal(
            (await doGraph("section", { index })).sections[index],
            before,
          );
        }
        const groups = (operation, args) => doGraph(operation, args, "groups");
        assert.equal((await groups("addGroup")).groups, 1);
        assert.equal(
          (await groups("groupQuery", { index: 0, query: "file:Alone" }))
            .items[0].query,
          "file:Alone",
        );
        const color = "#dca752";
        assert.equal(
          (await groups("groupColor", { index: 0, color })).items[0].color,
          color,
        );
        await groups("addGroup");
        assert.equal(
          (await groups("groupDown", { index: 0 })).items[1].color,
          color,
        );
        assert.equal(
          (await groups("groupUp", { index: 1 })).items[0].color,
          color,
        );
        assert.equal(
          (await groups("moveGroup", { index: 0, toIndex: 1 })).items[1].color,
          color,
        );
        for (const index of [1, 0])
          assert.equal((await groups("removeGroup", { index })).groups, index);
        assert.equal(
          (await doGraph("query", { query: "file:Alone" })).nodes,
          1,
        );
        assert.equal((await doGraph("query", { query: "" })).nodes, 4);
        const { index } = (await read()).items.find((x) => x.path === "In.md");
        assert.equal((await doGraph("focus", { index })).focused, index);
        assert.equal((await doGraph("clearFocus")).focused, null);
        assert.equal((await doGraph("hover", { index })).hovered, index);
        assert.equal((await doGraph("clearHover")).hovered, null);
        assert.equal((await doGraph("pin", { index })).pins, 1);
        assert.equal((await doGraph("clearPins")).pins, 0);
        assert.equal((await doGraph("refresh")).nodes, 4);
        const { token } = await read();
        await call("desktop_graph_control", { operation: "close", token });
      }
      console.log(scenario + " OK");
    } else if (scenario === "queryClipboard") {
      await call("desktop_open", { path });
      await delay(400);
      assert(isolatedClipboard());
      await call("desktop_open", { path: "Edit.md" });
      await delay(400);
      const read = () => call("desktop_query_blocks");
      async function waitBlock(check) {
        for (let i = 0; i < 100; i++) {
          const q = await read(),
            block = q.blocks[0];
          if (block && !block.pending && check(block)) {
            await delay(80);
            if ((await read()).token === q.token)
              return { row: block.row, token: q.token };
          }
          await delay(80);
        }
        assert.fail("Query block timeout");
      }
      const ready = () => waitBlock((b) => b.files === 2);
      const act = async (operation, opts = {}) => {
        console.log("query", operation);
        await call("desktop_query_control", {
          operation,
          ...(await ready()),
          ...opts,
        });
      };
      await act("collapseAll");
      await waitBlock((b) => b.collapsedFiles === 2);
      await act("expandAll");
      await waitBlock((b) => b.collapsedFiles === 0);
      const first = (await call("desktop_query_blocks", await ready()))
        .items[0];
      for (const operation of ["collapse", "expand"]) {
        await act(operation, { group: first.group, path: first.path });
        await waitBlock(
          (b) => b.collapsedFiles === (operation === "collapse" ? 1 : 0),
        );
      }
      await act("toggleSort");
      await waitBlock((b) => b.sortMenu);
      await act("sort", { order: "NameDescending" });
      await waitBlock((b) => b.order === "NameDescending");
      await act("refresh");
      await ready();
      for (const [format, operation] of Object.entries({
        paths: "copyPaths",
        absolute: "copyAbsolutePaths",
        uris: "copyUris",
        obsidianUris: "copyObsidianUris",
        wiki: "copyLinks",
        markdown: "copyMarkdown",
        numberedWiki: "copyNumberedWiki",
        numberedMarkdown: "copyNumberedMarkdown",
        plainWiki: "copyPlainWiki",
        plainMarkdown: "copyPlainMarkdown",
        bulletPaths: "copyBulletPaths",
        numberedPaths: "copyNumberedPaths",
      })) {
        if (!(await read()).blocks[0].copyMenu) await act("toggleCopy");
        const params = await waitBlock((b) => b.copyReady);
        const preview = await call("desktop_query_blocks", {
          ...params,
          format,
        });
        assert.equal(preview.total, 2);
        assert.deepEqual(preview.items.map((x) => x.path).sort(), [
          "Edit.md",
          "Quartz.md",
        ]);
        await act(operation, { token: preview.token });
        const actual = readIsolatedClipboard();
        assert.equal(actual.split("\n").length, 2);
        assert.equal(actual, preview.items.map((x) => x.copyText).join("\n"));
      }
      if ((await read()).blocks[0].copyMenu) await act("toggleCopy");
      await act("copyQuery");
      assert.equal(readIsolatedClipboard(), "```query\ncontent:quartz\n```");
      for (const operation of ["copyUri", "copyObsidianUri"]) {
        await act(operation);
        const uri = new URL(readIsolatedClipboard());
        assert.equal(
          uri.protocol,
          operation === "copyUri" ? "chekakobs:" : "obsidian:",
        );
        assert.equal(uri.searchParams.get("query"), "content:quartz");
      }
      console.log("queryClipboard OK");
    } else if (scenario === "searchActions") {
      await call("desktop_open", { path });
      await delay(400);
      const search = (args = {}) => call("desktop_search", args);
      async function waitFor(match) {
        for (let i = 0; i < 100; i++) {
          const s = await search();
          if (match(s)) return s;
          await delay(80);
        }
        assert.fail("search state timeout");
      }
      const act = async (operation, args = {}) => {
        console.log("search", operation);
        await call("desktop_search_control", {
          operation,
          token: (await search()).token,
          ...args,
        });
        await delay(150);
      };
      await act("show");
      const query = "content:quartz";
      await act("search", { query, caseSensitive: false });
      const ready = () =>
        waitFor((s) => s.state === "ready" && s.items.length === 2);
      const initial = await ready();
      assert.equal(initial.query, query);
      for (const key of ["explain", "extended"]) {
        for (const enabled of [!initial[key], initial[key]]) {
          await act(key, { enabled });
          assert.equal((await ready())[key], enabled);
        }
      }
      await act("menu", { menu: "sort" });
      const menu = await ready();
      assert.equal(menu.menu, "sort");
      assert(menu.menuItems.length > 1);
      await act("menuSelect", { index: 0 });
      if ((await search()).menu) await act("menu", { menu: "closed" });
      await act("order", { order: "NameDescending" });
      assert.equal((await ready()).order, "NameDescending");
      for (const enabled of [true, false]) {
        await act("foldAll", { enabled });
        assert((await ready()).items.every((x) => x.folded === enabled));
      }
      await act("navigate", { direction: "first" });
      assert((await ready()).navigation);
      await act("reveal", { path: "Quartz.md", hit: 0 });
      await act("scroll", { pixels: 0 });
      await act("select", { path: "Quartz.md", hit: 0 });
      assert((await ready()).navigation);
      if (isolatedClipboard()) {
        await act("copy", { format: "paths" });
        assert.deepEqual(readIsolatedClipboard().split("\n"), [
          "Quartz.md",
          "Edit.md",
        ]);
        await act("copyResult", { part: "path", path: "Quartz.md", hit: 0 });
        assert.equal(readIsolatedClipboard(), "Quartz.md");
        await act("copyQuery");
        assert.equal(readIsolatedClipboard(), "```query\ncontent:quartz\n```");
        for (const operation of ["copyUri", "copyObsidianUri"]) {
          await act(operation);
          const uri = new URL(readIsolatedClipboard());
          assert.equal(
            uri.protocol,
            operation === "copyUri" ? "chekakobs:" : "obsidian:",
          );
          assert.equal(uri.searchParams.get("query"), query);
        }
      }
      await act("refresh");
      await ready();
      await act("focus");
      assert((await search()).focused);
      await act("selectText", { start: 8, end: 14 });
      await act("replaceSelection", { text: "sample" });
      assert.equal((await search()).query, "content:sample");
      await act("undoInput");
      assert.equal((await search()).query, query);
      await act("redoInput");
      assert.equal((await search()).query, "content:sample");
      await act("returnFocus");
      assert(!(await search()).focused);
      await act("clearQuery");
      assert.equal((await search()).query, "");
      await act("hide");
      console.log("searchActions OK");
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
      } else {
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
      }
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
    portal?.stdin.end();
    await client.close();
  }
  assert(!critical, "Desktop reported a GTK critical error during " + scenario);
  // Only completed scenarios contribute. Never persist tokens, paths or document content.
  assert.deepEqual(await identity(command), candidate.file, "Binary changed");
  const report = {
    sha256: candidate.sha256,
    scenario,
    passed: [...passed].sort(),
    refused: [...refused].sort(),
    commands: [...dispatched].sort(),
  };
  await writeFile(
    join(base, "sdk-actions.json"),
    JSON.stringify(report, null, 2),
  );
  console.log("SDK actions", JSON.stringify(report));
}
