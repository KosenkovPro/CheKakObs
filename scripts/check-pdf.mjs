// Black-box check of the desktop PDF worker. No window, vault or fixture files.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const suffix = process.platform === "win32" ? ".exe" : "";
const exe = fileURLToPath(new URL("../target/release/CheKakObs" + suffix, import.meta.url));
const stream = s => "<< /Length " + s.length + " >>\nstream\n" + s + "\nendstream";
function document(angle, outline = false) {
  // ASCII content codes with a custom ToUnicode mapping to exercise UTF-8 byte offsets.
  const table = [..."Привет"].map((char, i) =>
    "<" + (65 + i).toString(16) + "> <" + char.codePointAt(0).toString(16).padStart(4, "0") + ">"
  ).join("\n");
  const objects = [
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Rotate " + angle +
      " /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>",
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>",
    stream("BT /F1 18 Tf 20 100 Td (ABCDEF) Tj ET"),
    stream("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n" +
      "/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n" +
      "/CMapName /Test def\n/CMapType 2 def\n1 begincodespacerange\n<00> <FF>\n" +
      "endcodespacerange\n6 beginbfchar\n" + table + "\nendbfchar\nendcmap\n" +
      "CMapName currentdict /CMap defineresource pop\nend\nend"),
  ];
  if (outline) {
    objects[0] = "<< /Type /Catalog /Pages 2 0 R /Outlines 7 0 R >>";
    objects.push("<< /Type /Outlines /First 8 0 R /Last 9 0 R /Count 2 >>",
      "<< /Parent 7 0 R /Title <FEFF04010436> /Dest [3 0 R /Fit] /Next 9 0 R >>",
      "<< /Parent 7 0 R /Title (External) /Prev 8 0 R /A << /S /GoToR /F (book.pdf) /D [0 /Fit] >> >>");
  }
  const size = objects.length + 1;
  let pdf = "%PDF-1.4\n";
  let xref = "xref\n0 " + size + "\n0000000000 65535 f \n";
  objects.forEach((s, i) => {
    xref += String(pdf.length).padStart(10, "0") + " 00000 n \n";
    pdf += (i + 1) + " 0 obj\n" + s + "\nendobj\n";
  });
  return pdf + xref + "trailer\n<< /Size " + size + " /Root 1 0 R >>\nstartxref\n" + pdf.length + "\n%%EOF";
}
function extract(pdf, page = 0, outline = false, preview = false) {
  const input = Buffer.concat([Buffer.alloc(4), Buffer.from(pdf, "ascii")]);
  input.writeUInt32LE(page);
  const args = [outline ? "--pdf-outline-stdio" : page ? "--pdf-thumbnail-stdio" : "--pdf-render-stdio"];
  // Older binaries still enter the thumbnail worker and fail the dimensions check.
  if (preview) args.push("--preview");
  const result = spawnSync(exe, args, { input, windowsHide: true, timeout: 10000, env: { ...process.env, CK_SECOND: "1" } });
  assert.ifError(result.error);
  assert.equal(result.status, 0);
  return [result.stdout.readUInt32LE(), result.stdout.subarray(4)];
}
for (const angle of [0, 90, 180, 270]) {
  const [count, body] = extract(document(angle));
  assert.equal(count, 1, body);
  const [page] = JSON.parse(body.toString("utf8"));
  const [total, png] = extract(document(angle), 1);
  assert.equal(total, 1);
  assert.equal(png.toString("ascii", 1, 4), "PNG");
  assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)],
    angle % 180 === 0 ? [256, 171] : [171, 256]);
  const [previewCount, card] = extract(document(angle), 1, false, true);
  assert.equal(previewCount, 1);
  assert.equal(card.toString("ascii", 1, 4), "PNG");
  assert.deepEqual([card.readUInt32BE(16), card.readUInt32BE(20)],
    angle % 180 === 0 ? [600, 400] : [267, 400]);
  assert.equal(page.text, "Привет");
  assert.deepEqual(page.glyphs.map(g => g[0]), [0, 2, 4, 6, 8, 10]);
  const axis = angle % 180 === 0 ? 0 : 1;
  const direction = angle < 180 ? 1 : -1;
  assert.ok((page.glyphs.at(-1)[1][axis] - page.glyphs[0][1][axis]) * direction > 0);
}
const [pages, sections] = extract(document(0, true), 0, true);
assert.equal(pages, 1);
assert.deepEqual(JSON.parse(sections.toString("utf8")), [
  { title: "Ёж", page: 1, depth: 0, view: "Fit" },
  { title: "External", page: null, depth: 0 },
]);
assert.deepEqual(JSON.parse(extract(document(0), 0, true)[1].toString("utf8")), []);
assert.equal(extract(document(0), 2)[0], 0);
assert.equal(extract(document(0), 2, false, true)[0], 0);
assert.equal(extract("%PDF-1.4\ninvalid", 1, false, true)[0], 0);
assert.equal(extract("%PDF-1.4\ninvalid")[0], 0);
console.log("PDF worker OK · Cyrillic ToUnicode · four rotations · hover previews · thumbnails · outline · invalid input");
