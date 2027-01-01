"use strict";

const $ = selector => document.querySelector(selector);
const fields = $("fieldset"), mode = $("#kind"), title = $("#title");
const address = $("#url"), clean = $("#clean"), body = $("#body");
const hint = $("p"), copy = $("#copy");
const encoder = new TextEncoder();
const format = new Intl.NumberFormat("ru");
let originalUrl = "", active = "";
let blocks = null;
const picker = $("#block"), linkPanel = $("#links");
const drafts = new Map(), sessions = new Map();
let originals = new Map();
const formatted = () => active === "structured" || active === "fragment";
const restore = $("#restore");

// Runs in the isolated world of the top frame, only when the user opens the popup.
function collectPage() {
  const selection = window.getSelection();
  const ranges = [];
  let selected = selection?.toString().trim() || "";
  if (selection && !selection.isCollapsed && selection.rangeCount <= 32) {
    for (let i = 0; i < selection.rangeCount; i++) {
      const r = selection.getRangeAt(i);
      if (r.collapsed) continue;
      if (!document.body.contains(r.commonAncestorContainer)) {
        ranges.length = 0;
        break;
      }
      ranges.push(r);
    }
    ranges.sort((a,b) => a.compareBoundaryPoints(Range.START_TO_START,b));
    if (ranges.length > 1 && selected && selected.length <= 2000000) {
      // Preserve the browser's visible selection text, including line breaks.
      // Only insert separators when the pieces reproduce it exactly.
      const pieces = ranges.map(r => r.toString());
      if (pieces.join("").trim() === selected) selected = pieces.join("\n\n").trim();
    }
  }
  const main = Array.from(document.querySelectorAll("article,main,[role=main]"))
    .find(el => el.getClientRects().length && getComputedStyle(el).visibility === "visible") || document.body;
  const article = main.innerText.trim();
  const page = main === document.body ? article : document.body.innerText.trim();
  const description = document.querySelector('meta[name="description"],meta[property="og:description"]')?.content?.trim();
  const limit = s => s.length <= 2000000 ? s : null;
  function extract(root, spans = [null]) {
    let range = null;
    const result = [];
    let parts = [], count = 0, size = 0, linkCount = 0, linkBytes = 0;
    const utf8 = new TextEncoder();
    const widths = [];
    let markCount = 0;
    const styleTags = new Map([
      ["B","bold"], ["STRONG","bold"], ["I","italic"], ["EM","italic"],
      ["S","strike"], ["DEL","strike"], ["STRIKE","strike"], ["MARK","highlight"]
    ]);
    // Count siblings outside a partial selection too, without rescanning
    // an entire ordered list for every selected item.
    const ordinals = new WeakMap();
    let siblings = 0;
    function ordinal(item) {
      const list = item.parentElement;
      if (!ordinals.has(list)) {
        siblings += list.children.length;
        if (siblings > 80000) throw new RangeError();
        const items = Array.from(list.children).filter(el => el.tagName === "LI");
        const reversed = list.hasAttribute("reversed");
        let value = list.hasAttribute("start") ? list.start : reversed ? items.length : 1;
        const numbers = new WeakMap();
        for (const child of items) {
          if (/^\s*[+-]?\d+/.test(child.getAttribute("value") ?? "")) value = child.value;
          if (Number.isInteger(value) && value >= 0 && value <= 999999999) numbers.set(child, value);
          value += reversed ? -1 : 1;
        }
        ordinals.set(list, numbers);
      }
      return ordinals.get(list).get(item);
    }
    function takeText(context) {
      let text = "", pending = false, offset = 0;
      const links = [], marks = [], ranges = new WeakMap();
      if (context.kind === "code") {
        text = parts.map(p => p.value).join("").replace(/\r\n?/g, "\n");
      } else {
        for (const {value, anchor, styles} of parts) {
          const normalized = value.replace(/\s+/gu, " ");
          const label = normalized.trim();
          if (!label) {
            pending ||= Boolean(normalized);
            continue;
          }
          if (text && (pending || normalized.startsWith(" "))) {
            text += " ";
            offset++;
          }
          pending = normalized.endsWith(" ");
          const start = offset;
          text += label;
          offset += utf8.encode(label).length;
          // Follow element identity across descendant text nodes. Ranges use the
          // final normalized UTF-8 bytes, including spaces inside each element.
          for (const style of styles ?? []) {
            const previous = ranges.get(style);
            if (previous) previous.end = offset;
            else {
              if (++markCount > 8192) throw new RangeError();
              const mark = {kind:style.kind,start,end:offset};
              ranges.set(style,mark);
              marks.push(mark);
            }
          }
          if (!anchor) continue;
          if (links.at(-1)?.anchor === anchor && links.at(-1).end >= start - 1) {
            links.at(-1).end = offset;
          } else if (linkCount < 2048 && anchor.href.length <= 8192 && linkBytes + anchor.href.length <= 1000000) {
            linkBytes += anchor.href.length;
            linkCount++;
            links.push({anchor, start, end:offset, url:anchor.href});
          }
        }
      }
      parts = [];
      return {text, marks, links:links.map(({start,end,url}) => ({start,end,url}))};
    }
    function flush(context) {
      const {text,links,marks} = takeText(context);
      if (!text.trim()) return;
      if (result.length >= 10000) throw new RangeError();
      const block = {kind:context.kind, text};
      if (marks.length) block.marks = marks;
      if (links.length) block.links = links;
      if (context.kind === "bullet" || context.kind === "number") {
        const depth = Math.min(context.depth, widths.length, 12);
        widths.length = depth;
        if (depth) block.depth = depth;
        if (context.ordinal !== undefined) block.ordinal = context.ordinal;
        if (context.checked !== undefined) block.checked = context.checked;
        widths.push(context.kind === "bullet" ? 2 : String(block.ordinal ?? 1).length + 2);
      } else widths.length = 0;
      result.push(block);
      if (context.kind === "bullet" || context.kind === "number") context.kind = "paragraph";
    }
    function skip(node) {
      if (node.matches("script,style,noscript,template,iframe,object,embed,canvas,svg,video,audio,input,textarea,select,button,[hidden],[inert],[aria-hidden=true],[contenteditable]:not([contenteditable=false])")) return true;
      const style = getComputedStyle(node);
      if (style.display === "none" || style.visibility !== "visible" ||
          style.contentVisibility === "hidden" || style.opacity === "0") return true;
      return false;
    }
    for (let parent = root.parentElement; parent; parent = parent.parentElement) {
      if (skip(parent) || parent.matches("details:not([open])")) return null;
    }
    function tableBlock(table, depth) {
      if (table.caption) walk(table.caption, {kind:"paragraph"}, depth+1);
      flush({kind:"paragraph"});
      const rows = [], align = [], occupied = [];
      let section = null, hidden = false, width = 0, header = false, y = 0;
      for (const tr of table.rows) {
        if (++count > 80000 || rows.length >= 10000) throw new RangeError();
        if (section !== tr.parentElement) {
          section = tr.parentElement;
          hidden = section !== table && skip(section);
          occupied.length = 0;
        }
        if (hidden || skip(tr)) continue;
        const included = !range || range.intersectsNode(tr);
        const row = [];
        let x = 0;
        for (const cell of tr.cells) {
          if (++count > 80000) throw new RangeError();
          if (skip(cell)) continue;
          const selectedCell = included && (!range || range.intersectsNode(cell));
          if (selectedCell && !rows.length && (cell.tagName === "TH" || section.tagName === "THEAD")) header = true;
          while (occupied[x] > y) x++;
          const end = x + cell.colSpan;
          if (end > 128) throw new RangeError();
          for (let i=x; i<end; i++) {
            if (occupied[i] > y) throw new RangeError();
            occupied[i] = cell.rowSpan ? y + cell.rowSpan : Infinity;
          }
          if (!selectedCell) {
            x = end;
            continue;
          }
          if (cell.colSpan === 1 && !align[x]) {
            const side = getComputedStyle(cell).textAlign;
            if (["left","right","center"].includes(side)) align[x] = side;
          }
          const ctx = {kind:"cell"};
          walk(cell, ctx, depth+2);
          row[x] = takeText(ctx);
          x = end;
        }
        y++;
        if (!included) continue;
        width = Math.max(width, x);
        if (width * (rows.length+1) > 262144) throw new RangeError();
        rows.push(row);
      }
      if (!width) return;
      const lines = [], links = [], marks = [];
      let offset = 0;
      for (const row of rows) {
        const values = [];
        for (let x=0; x<width; x++) {
          const cell = row[x];
          const text = cell?.text ?? "";
          values.push(text);
          if (cell) for (const {start,end,kind} of cell.marks) {
            marks.push({start:offset+start,end:offset+end,kind});
          }
          if (cell) for (const {start,end,url} of cell.links) {
            links.push({start:offset+start,end:offset+end,url});
          }
          offset += utf8.encode(text).length + 1;
        }
        lines.push(values.join("\t"));
      }
      const text = lines.join("\n");
      if (!text.trim()) return;
      if (result.length >= 10000) throw new RangeError();
      const block = {kind:"table", text, header};
      if (marks.length) block.marks = marks;
      if (align.length) block.align = Array.from({length:width}, (_,x) => align[x] ?? null);
      if (links.length) block.links = links;
      result.push(block);
      widths.length = 0;
    }
    function walk(node, context, depth, anchor = null, styles = []) {
      if (++count > 80000 || depth > 96) throw new RangeError();
      if (range && !range.intersectsNode(node)) return;
      if (node.nodeType === Node.TEXT_NODE) {
        if (range && getComputedStyle(node.parentElement).userSelect === "none") return;
        const start = range?.startContainer === node ? range.startOffset : 0;
        const end = range?.endContainer === node ? range.endOffset : node.length;
        const value = node.data.slice(start,end);
        size += value.length;
        if (size > 2000000) throw new RangeError();
        if ((context.kind === "bullet" || context.kind === "number") && value.trim()) context.hasText = true;
        parts.push({value, anchor, styles});
        return;
      }
      if (node.nodeType !== Node.ELEMENT_NODE) return;
      // Only a static leading task marker. Never inspect a live form value.
      if ((context.kind === "bullet" || context.kind === "number") &&
          node.matches("input[type=checkbox][disabled]") && !node.form &&
          !node.matches("[hidden],[inert],[aria-hidden=true]") &&
          context.checked === undefined && !context.hasText) {
        const style = getComputedStyle(node);
        if (style.display !== "none" && style.visibility === "visible" &&
            style.contentVisibility !== "hidden" && style.opacity !== "0") {
          context.checked = node.hasAttribute("checked");
        }
      }
      if (skip(node)) return;
      const kind = styleTags.get(node.tagName);
      if (kind && !styles.some(style => style.kind === kind)) styles = [...styles,{kind}];
      if (node.tagName === "A" && node.hasAttribute("href")) {
        anchor = /^https?:$/.test(node.protocol) && !node.username && !node.password ? node : null;
      }
      if (context.kind === "cell") {
        const space = node.matches("br,p,div,section,li,blockquote,pre,td,th,tr,hr,details,summary");
        if (space) parts.push({value:" "});
        if (node.matches("details:not([open])")) {
          const summary = node.querySelector(":scope > summary");
          if (summary) walk(summary,context,depth+1,anchor,styles);
        } else {
          for (const child of node.childNodes) walk(child,context,depth+1,anchor,styles);
        }
        if (space) parts.push({value:" "});
        return;
      }
      if (node.tagName === "TABLE" && context.kind !== "code") {
        flush(context);
        tableBlock(node,depth);
        return;
      }
      if (node.tagName === "BR") {
        if (context.kind === "code") parts.push({value:"\n"});
        else flush(context);
        return;
      }
      let next = context, boundary = false;
      if (context.kind !== "code") {
        const tag = node.tagName;
        let kind;
        if (tag === "PRE") kind = "code";
        else if (/^H[1-6]$/.test(tag)) kind = tag.toLowerCase();
        else if (tag === "LI") kind = node.parentElement?.tagName === "OL" ? "number" : "bullet";
        else if (tag === "BLOCKQUOTE") kind = "quote";
        boundary = Boolean(kind) || node.matches("p,div,section,article,main,aside,nav,header,footer,figure,figcaption,ul,ol,dl,dt,dd,tr,hr,details,summary,address");
        if (boundary) {
          flush(context);
          if (kind) next = {kind};
          if (tag === "LI") {
            if (kind === "number") next.ordinal = ordinal(node);
            next.depth = 0;
            for (let el = node.parentElement; el && el !== root; el = el.parentElement) {
              if (el.tagName === "LI") next.depth++;
            }
          }
        }
      }
      if (node.matches("details:not([open])")) {
        const summary = node.querySelector(":scope > summary");
        if (summary) walk(summary, next, depth + 1, anchor, styles);
      } else {
        for (const child of node.childNodes) walk(child, next, depth + 1, anchor, styles);
      }
      if (node.matches("td,th")) parts.push({value:" "});
      if (boundary) flush(next);
    }
    // All ranges share traversal, text, block, style and link limits.
    for (range of spans) {
      const context = {kind:"paragraph"};
      widths.length = 0;
      const before = result.length;
      walk(root, context, 0);
      flush(context);
      if (range && result.length === before && range.toString().trim()) return null;
    }
    return result.length ? result : null;
  }
  let structured = null;
  try { if (limit(article)) structured = extract(main); } catch { /* Plain modes remain available. */ }
  let fragment = null;
  try {
    if (selected && limit(selected) && ranges.length) fragment = extract(document.body,ranges);
  } catch { /* The unformatted selection is still available. */ }
  return {
    structured,
    fragment,
    selection: limit(selected),
    rangeCount: ranges.length,
    article: limit(article),
    page: limit(page),
    bookmark: limit(description || document.title || location.hostname),
    title: (document.title || location.hostname).replace(/\s+/g," ").trim().slice(0,240).replace(/[\uD800-\uDBFF]$/, ""),
    url: location.href
  };
}

function status(message, error = false) {
  hint.textContent = message;
  hint.dataset.error = String(error);
}

function validUrl(value) {
  try {
    if (typeof value !== "string" || !/^https?:\/\/[^/?#@]+(?:[/?#]|$)/i.test(value) ||
        /[\u0000-\u001f\u007f-\u009f\\\u202a-\u202e\u2066-\u2069]/.test(value) ||
        encoder.encode(value).length > 8192) return false;
    const url = new URL(value);
    return Boolean(url.hostname) && !url.username && !url.password && url.href.length <= 8192;
  } catch {
    return false;
  }
}

function blockName(block, index) {
  const names = {table:"Таблица", quote:"Цитата", bullet:"Список", number:"Нумерация", paragraph:"Абзац", code:"Код"};
  return (block.excluded ? "Пропустить · " : "") + (index + 1) + ". " + (names[block.kind] ?? block.kind.toUpperCase()) +
    (block.ordinal === undefined ? "" : " " + block.ordinal) +
    (block.checked === undefined ? "" : block.checked ? " · [x]" : " · [ ]") +
    (block.marks?.length ? " · стили" : "") + (block.links?.length ? " · ссылки" : "") + " — " + block.text.slice(0, 52).replace(/\s+/g," ");
}

// Render the structural preview without changing editable source text.
function previewStyles(text, marks) {
  if (!marks?.length) return text;
  const tokens = {bold:"**",italic:"*",strike:"~~",highlight:"=="};
  const bytes = encoder.encode(text), decoder = new TextDecoder("utf-8",{ignoreBOM:true});
  const result = [], stack = [];
  let pos = 0;
  function put(at, token) {
    result.push(decoder.decode(bytes.subarray(pos,at)),token);
    pos = at;
  }
  for (const mark of marks) {
    while (stack.length && stack.at(-1).end <= mark.start) {
      const prev = stack.pop();
      put(prev.end,tokens[prev.kind]);
    }
    put(mark.start,tokens[mark.kind]);
    stack.push(mark);
  }
  while (stack.length) {
    const prev = stack.pop();
    put(prev.end,tokens[prev.kind]);
  }
  put(bytes.length,"");
  return result.join("");
}

function articlePreview() {
  const widths = [];
  return selectedBlocks().map(({kind, text, depth = 0, header, align, ordinal, checked, marks:styles}) => {
    text = previewStyles(text,styles);
    widths.length = depth;
    const indent = " ".repeat(widths.reduce((a,b) => a+b, 0));
    if (kind === "bullet" || kind === "number") {
      const marker = kind === "bullet" ? "- " : (ordinal ?? 1) + ". ";
      widths.push(marker.length);
      return indent + marker + (checked === undefined ? "" : checked ? "[x] " : "[ ] ") + text;
    }
    if (kind === "table") {
      const rows = text.split("\n").map(row => row.split("\t"));
      const width = rows[0].length;
      if (!header) rows.unshift(Array(width).fill(""));
      const marks = {left:":---", center:":---:", right:"---:"};
      const preview = rows.map(row => "| " + row.map(s => s.replaceAll("\\","\\\\").replaceAll("|","\\|")).join(" | ") + " |");
      preview.splice(1,0,"| " + rows[0].map((_,x) => marks[align?.[x]] ?? "---").join(" | ") + " |");
      return preview.join("\n");
    }
    if (kind === "code") return "~~~\n" + text + "\n~~~";
    const prefix = kind === "quote" ? "> " : kind === "paragraph" ? "" : "#".repeat(Number(kind[1])) + " ";
    return prefix + text;
  }).join("\n\n");
}

function editableBlock() {
  const i = picker.selectedIndex - 1;
  if (!originals.has(i)) {
    originals.set(i, blocks[i]);
    blocks[i] = structuredClone(blocks[i]);
  }
  restore.hidden = false;
  return blocks[i];
}

const rowNumber = $("#row");
function showRow(index) {
  const block = blocks[picker.selectedIndex - 1];
  const rows = block.text.split("\n");
  index = Math.min(rows.length-1, Math.max(0, Math.trunc(index) || 0));
  rowNumber.value = index+1;
  rowNumber.max = rows.length;
  $("#rows").textContent = "из " + rows.length;
  $("#prev").disabled = index === 0;
  $("#next").disabled = index === rows.length-1;
  $("#headerRow").checked = block.header;
  $("#csvTable").checked = Boolean(block.csv);
  const cells = rows[index].split("\t");
  const area = $("#cells");
  area.replaceChildren();
  area.scrollTop = 0;
  cells.forEach((value,x) => {
    const field = document.createElement("input");
    field.value = value;
    field.setAttribute("aria-label", "Ячейка " + (index+1) + ", " + (x+1));
    field.addEventListener("input", () => {
      const target = editableBlock();
      const start = encoder.encode(rows.slice(0,index).join("\n") + (index ? "\n" : "") +
        cells.slice(0,x).join("\t") + (x ? "\t" : "")).length;
      const end = start + encoder.encode(cells[x]).length;
      field.value = field.value.replace(/[\n\r\t]/g," ");
      cells[x] = field.value;
      rows[index] = cells.join("\t");
      target.text = rows.join("\n");
      const shift = encoder.encode(field.value).length - (end-start);
      for (const key of ["links","marks"]) {
        if (!target[key]) continue;
        target[key] = target[key].filter(span => span.end <= start || span.start >= end);
        for (const span of target[key]) {
          if (span.start >= end) {
            span.start += shift;
            span.end += shift;
          }
        }
      }
      showLinks(target);
      picker.selectedOptions[0].textContent = blockName(target,picker.selectedIndex-1);
      update();
    });
    const align = document.createElement("select");
    align.setAttribute("aria-label","Выравнивание столбца " + (x+1));
    for (const [key,label] of [["","Авто"],["left","Слева"],["center","Центр"],["right","Справа"]]) {
      align.append(new Option(label,key));
    }
    align.value = block.align?.[x] ?? "";
    align.addEventListener("change", () => {
      const target = editableBlock();
      target.align ??= Array(cells.length).fill(null);
      target.align[x] = align.value || null;
      showLinks(target);
      update();
    });
    const row = document.createElement("div");
    row.className = "cell";
    row.append(String(x+1),field,align);
    area.append(row);
  });
}
$("#prev").addEventListener("click", () => showRow(rowNumber.valueAsNumber-2));
$("#next").addEventListener("click", () => showRow(rowNumber.valueAsNumber));
rowNumber.addEventListener("change", () => showRow(rowNumber.valueAsNumber-1));
$("#csvTable").addEventListener("change", e => {
  const target = editableBlock();
  if (e.target.checked) target.csv = true;
  else delete target.csv;
  update();
});
$("#headerRow").addEventListener("change", e => {
  const target = editableBlock();
  target.header = e.target.checked;
  showLinks(target);
  update();
});

function showBlock() {
  const block = blocks[picker.selectedIndex - 1];
  restore.hidden = !originals.has(picker.selectedIndex - 1);
  $("#includeBlock").hidden = !block;
  $("#include").checked = !block?.excluded;
  $("#taskLabel").hidden = !["bullet", "number"].includes(block?.kind);
  $("#task").value = block?.checked === undefined ? "plain" : block.checked ? "done" : "todo";
  const table = block?.kind === "table";
  $("#grid").hidden = !table;
  $("#textLabel").hidden = table;
  if (table) showRow(0);
  body.readOnly = !block || table;
  body.value = block ? block.text : articlePreview();
  body.scrollTop = 0;
  showLinks(block);
  update();
}

function showLinks(block) {
  linkPanel.replaceChildren();
  linkPanel.hidden = block?.excluded || !block?.links?.length;
  if (!linkPanel.hidden) {
    linkPanel.append("Включить адреса в вырезку");
    const bytes = encoder.encode(block.text), decoder = new TextDecoder();
    for (const link of block.links) {
      const row = document.createElement("label");
      const toggle = document.createElement("input");
      toggle.type = "checkbox";
      toggle.checked = Boolean(link.include);
      toggle.addEventListener("change", () => {
        link.include = toggle.checked;
        update();
      });
      const caption = decoder.decode(bytes.subarray(link.start, link.end));
      const target = document.createElement("bdi");
      target.dir = "ltr";
      target.textContent = link.url;
      row.append(toggle, " ", caption, target);
      linkPanel.append(row);
    }
  }
}

function selectedBlocks() {
  const selected = [], parents = [];
  for (const {excluded, links, depth = 0, ...block} of blocks) {
    const list = block.kind === "bullet" || block.kind === "number";
    parents.length = list ? depth : 0;
    if (list) {
      const level = parents.filter(Boolean).length;
      if (level) block.depth = level;
      parents.push(!excluded);
    }
    if (excluded) continue;
    const chosen = links?.filter(link => link.include).map(({start,end,url}) => ({start,end,url}));
    if (chosen?.length) block.links = chosen;
    if (!$("#styles").checked) delete block.marks;
    selected.push(block);
  }
  return selected;
}

// No fetch or source URLs. Read pixels only from images the browser lets us draw and inspect.
function collectPictures(url, diagrams) {
  if (location.href !== url) return null;
  const results = [], seen = new Set();
  let budget = 1800000;
  const sources = diagrams ? document.getElementsByTagName("canvas") : document.images;
  // Reserve the limited pixel budget for the selection first. No item
  // is checked automatically, including images inside the selected text.
  const selection = window.getSelection();
  const ranges = [];
  if (selection && !selection.isCollapsed && selection.rangeCount <= 32) {
    for (let i = 0; i < selection.rangeCount; i++) {
      const range = selection.getRangeAt(i);
      if (!range.collapsed && document.body.contains(range.commonAncestorContainer)) ranges.push(range);
    }
  }
  const selected = [], other = [];
  for (let i=0; i<Math.min(sources.length,300); i++) {
    const img = sources[i];
    const inside = ranges.some(range => range.intersectsNode(img));
    (inside ? selected : other).push({img,inside});
  }
  for (const {img,inside} of [...selected,...other]) {
    if (results.length >= 12 || budget < 4096) break;
    if (!diagrams && (!img.complete || !img.currentSrc || seen.has(img.currentSrc))) continue;
    const w = diagrams ? img.width : img.naturalWidth;
    const h = diagrams ? img.height : img.naturalHeight;
    if (w < 32 || h < 32 || !img.getClientRects().length ||
        getComputedStyle(img).visibility !== "visible") continue;
    if (img.closest("[hidden],[inert],[aria-hidden=true]") ||
        (img.checkVisibility && !img.checkVisibility({opacityProperty:true,visibilityProperty:true}))) continue;
    if (diagrams) {
      const rect = img.getBoundingClientRect();
      if (rect.width < 1 || rect.height < 1 || rect.bottom <= 0 || rect.top >= innerHeight ||
          rect.right <= 0 || rect.left >= innerWidth) continue;
    } else seen.add(img.currentSrc);
    try {
      const canvas = document.createElement("canvas");
      const scale = Math.min(1, 960 / Math.max(w, h),
        Math.sqrt(Math.min(320000,budget) / (w * h)));
      const width = canvas.width = Math.floor(w * scale);
      const height = canvas.height = Math.floor(h * scale);
      if (!width || !height) continue;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(img, 0, 0, width, height);
      const pixels = ctx.getImageData(0, 0, width, height).data;
      if (diagrams && !pixels.some((value, i) => i % 4 === 3 && value)) continue;
      let binary = "";
      for (let i=0; i<pixels.length; i+=8192) binary += String.fromCharCode(...pixels.subarray(i,i+8192));
      results.push({width,height,rgba:btoa(binary),inside});
      budget -= width * height;
    } catch { /* The browser may forbid reading cross-origin pixels. */ }
  }
  return results;
}

const pictures = [];
const preview = $("#picturePreview"), fullImage = $("#picturePreview canvas");
$("#pictureClose").addEventListener("click", () => preview.close());
$("#pictureZoom").addEventListener("click", e => {
  e.currentTarget.setAttribute("aria-pressed", String(fullImage.classList.toggle("full")));
});
preview.addEventListener("close", () => {
  $("#pictureZoom").setAttribute("aria-pressed","false");
  fullImage.width = fullImage.height = 0;
  fullImage.classList.remove("full");
});
async function showPictures(target, diagrams, sourceUrl) {
  const button = $(diagrams ? "#diagrams" : "#pictures");
  const gallery = $(diagrams ? "#charts" : "#gallery");
  button.disabled = true;
  try {
    const [frame] = await chrome.scripting.executeScript({target,func:collectPictures,args:[sourceUrl,diagrams]});
    if (!frame.result) throw new Error();
    gallery.hidden = false;
    gallery.textContent = frame.result.length
      ? (diagrams ? "Проверьте снимок всего рисунка, включая области за краем окна. " : "") +
        "До 8 изображений и 4 МиБ на вырезку. Общий PDF следует порядку галерей."
      : diagrams ? "Нет доступных рисунков Canvas в видимой части страницы."
        : "Нет доступных картинок. Браузер может ограничивать чтение изображений с других сайтов.";
    for (const {inside,...picture} of frame.result) {
      const {width,height,rgba} = picture;
      const label = document.createElement("label"), box = document.createElement("input");
      label.className = "check";
      box.type = "checkbox";
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      canvas.style.maxHeight = "88px";
      const pixels = Uint8ClampedArray.from(atob(rgba), c => c.charCodeAt(0));
      canvas.getContext("2d").putImageData(new ImageData(pixels,width,height),0,0);
      const row = document.createElement("div"), format = document.createElement("select");
      row.className = "check";
      format.setAttribute("aria-label", "Формат картинки " + (pictures.length + 1));
      format.add(new Option("PNG", "png"));
      format.add(new Option("WebP", "webp"));
      const jpeg = new Option("JPEG", "jpeg");
      const bmp = new Option("BMP", "bmp");
      for (let i = 3; i < pixels.length; i += 4) {
        if (pixels[i] !== 255) {
          bmp.disabled = jpeg.disabled = true;
          bmp.textContent = "BMP недоступен для прозрачных картинок";
          jpeg.textContent = "JPEG недоступен для прозрачных картинок";
          break;
        }
      }
      format.add(jpeg);
      format.add(bmp);
      format.add(new Option("Общий PDF · белый фон", "pdf"));
      pictures.push({box,picture,format,diagrams});
      format.addEventListener("change", update);
      box.addEventListener("change", update);
      label.append(box,canvas," " + width + " × " + height + (inside ? " · в выделении" : ""));
      const inspect = document.createElement("button");
      inspect.type = "button";
      inspect.className = "inspect";
      inspect.textContent = "Просмотр";
      inspect.addEventListener("click", () => {
        $("#pictureTitle").textContent = (diagrams ? "Рисунок Canvas" : "Изображение") +
          " · " + width + " × " + height;
        fullImage.width = width;
        fullImage.height = height;
        fullImage.getContext("2d").drawImage(canvas,0,0);
        preview.showModal();
        fullImage.parentElement.scrollTo(0,0);
      });
      row.append(label,format,inspect);
      gallery.append(row);
    }
    button.hidden = true;
    update();
  } catch {
    status("Не удалось прочитать картинки. Откройте расширение заново.",true);
    button.disabled = false;
  }
}

function payload() {
  const images = pictures.filter(p => p.box.checked)
    .sort((a,b) => Number(a.diagrams) - Number(b.diagrams))
    .map(({picture,format}) =>
    format.value === "png" ? picture : {...picture,format:format.value});
  const extra = images.length ? {images} : {};
  if (formatted()) return "CheKakObs-Clip/2\n" + JSON.stringify({
    title: title.value.trim(), url: address.value.trim(), blocks:selectedBlocks(), ...extra
  });
  return "CheKakObs-Clip/1\n" + JSON.stringify({
    title: title.value.trim(), url: address.value.trim(), text: body.value, ...extra
  });
}

function update() {
  const structured = formatted();
  const included = structured ? blocks.filter(b => !b.excluded) : [];
  const bytes = structured ? encoder.encode(included.map(b => b.text).join("\n\n")).length : encoder.encode(body.value).length;
  const invalid = structured ? blocks.findIndex(b => !b.excluded && (!b.text.trim() || b.text.includes("\0"))) : -1;
  $("#size").textContent = format.format(bytes) + " байт";
  let error = "";
  if (drafts.get(active) === null) error = "Слишком много текста. Выберите другой режим или выделите фрагмент на странице.";
  else if (!validUrl(address.value.trim())) error = "Укажите адрес HTTP или HTTPS без логина и пароля.";
  else if (/[\u0000-\u001f\u007f-\u009f]/.test(title.value.trim())) error = "Удалите управляющие символы из названия.";
  else if (!/[\p{L}\p{N}]/u.test(title.value)) error = "Добавьте в название буквы или цифры.";
  else if (structured && !included.length) error = "Включите хотя бы один блок.";
  else if (invalid >= 0) error = "Заполните блок №" + (invalid + 1) + ".";
  else if (!structured && (!body.value.trim() || body.value.includes("\0"))) error = "Проверьте текст вырезки.";
  else if (included.filter(b => b.csv).length > 8) error = "Выберите до 8 таблиц для CSV.";
  else if (pictures.filter(p => p.box.checked).length > 8) error = "Оставьте до 8 картинок.";
  else if (bytes <= 2000000 && pictures.some(p => p.box.checked) && encoder.encode(payload()).length > 4194304)
    error = "Вырезка больше 4 МиБ. Снимите часть отметок с картинок или сократите текст.";
  else if (bytes > 2000000 || (!pictures.some(p => p.box.checked) && encoder.encode(payload()).length > 4194304)) error = formatted()
    ? "Слишком большая статья. Выберите текст без разметки или выделите фрагмент."
    : "Сократите текст до 2 МБ.";
  copy.disabled = Boolean(error);
  status(error || (formatted() ?
    (picker.selectedIndex === 0 ? "Выберите блок для правки и включения ссылок." :
      blocks[picker.selectedIndex-1].kind === "table" ? "Правка ячейки удаляет её ссылки и стили." : "Правка блока удаляет его ссылки и стили.") +
    " Блоков " + included.length + "/" + blocks.length + ". Ссылок " + included.reduce((n,b) => n + (b.links?.filter(l => l.include).length ?? 0), 0) +
    ". Копирование заменит содержимое буфера." :
    "Проверьте текст и адрес. При копировании вырезка заменит содержимое буфера обмена."), Boolean(error));
}

function switchMode() {
  if (formatted()) sessions.get(active).index = picker.selectedIndex;
  else if (active && drafts.get(active) !== null) drafts.set(active, body.value);
  active = mode.value;
  restore.hidden = true;
  $("#choose").hidden = !formatted();
  $("#stylesLabel").hidden = !formatted();
  $("#includeBlock").hidden = true;
  $("#taskLabel").hidden = true;
  linkPanel.hidden = true;
  if (formatted()) {
    const session = sessions.get(active);
    blocks = drafts.get(active);
    originals = session.originals;
    const choices = document.createDocumentFragment();
    choices.append(new Option(active === "fragment" ? "Всё выделение · просмотр" : "Вся статья · просмотр", "all"));
    blocks.forEach((block,i) => choices.append(new Option(blockName(block,i),String(i))));
    picker.replaceChildren(choices);
    picker.selectedIndex = session.index;
    return showBlock();
  }
  $("#grid").hidden = true;
  $("#textLabel").hidden = false;
  body.value = drafts.get(active) ?? "";
  body.readOnly = drafts.get(active) === null;
  update();
}

mode.addEventListener("change", switchMode);
$("#task").addEventListener("change", e => {
  const block = editableBlock();
  if (e.target.value === "plain") delete block.checked;
  else block.checked = e.target.value === "done";
  picker.selectedOptions[0].textContent = blockName(block, picker.selectedIndex - 1);
  update();
});
$("#include").addEventListener("change", e => {
  const i = picker.selectedIndex-1;
  const block = blocks[i];
  block.excluded = !e.target.checked;
  picker.selectedOptions[0].textContent = blockName(block,i);
  showLinks(block);
  update();
});
restore.addEventListener("click", () => {
  const i = picker.selectedIndex - 1;
  if (!originals.has(i)) return;
  const excluded = blocks[i].excluded;
  blocks[i] = originals.get(i);
  blocks[i].excluded = excluded;
  originals.delete(i);
  picker.selectedOptions[0].textContent = blockName(blocks[i], i);
  showBlock();
});
picker.addEventListener("change", showBlock);
$("#styles").addEventListener("change", () => {
  if (formatted() && picker.selectedIndex === 0) body.value = articlePreview();
  update();
});
title.addEventListener("input", update);
body.addEventListener("input", () => {
  if (formatted() && picker.selectedIndex > 0) {
    const i = picker.selectedIndex - 1;
    if (!originals.has(i)) {
      originals.set(i, blocks[i]);
      blocks[i] = {...blocks[i]};
    }
    restore.hidden = false;
    blocks[i].text = body.value;
    delete blocks[i].links;
    delete blocks[i].marks;
    linkPanel.hidden = true;
    linkPanel.replaceChildren();
    picker.selectedOptions[0].textContent = blockName(blocks[i], i);
  }
  update();
});
address.addEventListener("input", () => {
  originalUrl = address.value;
  clean.checked = false;
  update();
});
clean.addEventListener("change", () => {
  address.value = clean.checked ? originalUrl.split(/[?#]/,1)[0] : originalUrl;
  update();
});
copy.addEventListener("click", async () => {
  update();
  if (copy.disabled) return;
  try {
    await navigator.clipboard.writeText(payload());
    status("В CheKakObs откройте палитру команд и выберите «Вставить веб-вырезку из буфера обмена…».");
  } catch {
    status("Не удалось записать вырезку в буфер обмена. Проверьте разрешения браузера.", true);
  }
});

async function init() {
  try {
    const [tab] = await chrome.tabs.query({active:true, currentWindow:true});
    if (!tab?.id || !validUrl(tab.url)) throw new Error();
    const [frame] = await chrome.scripting.executeScript({
      target:{tabId:tab.id}, func:collectPage
    });
    const data = frame.result;
    if (!data || !validUrl(data.url) || data.url !== tab.url) throw new Error();
    for (const option of mode.options) drafts.set(option.value, data[option.value]);
    for (const key of ["structured","fragment"]) {
      mode.querySelector('[value="' + key + '"]').disabled = !data[key];
      if (!data[key]) continue;
      sessions.set(key,{originals:new Map(),index:0});
      for (const block of data[key]) {
        if (block.links) block.links = block.links.filter(l => validUrl(l.url));
      }
    }
    if (data.rangeCount > 1) {
      for (const option of mode.options) {
        if (option.value === "selection" || option.value === "fragment") {
          option.textContent += " · " + data.rangeCount + " фрагм.";
        }
      }
    }
    mode.options[0].disabled = data.selection === "";
    mode.value = data.selection !== "" ? "selection" : data.article ? "article" : "bookmark";
    title.value = data.title;
    address.value = originalUrl = data.url;
    if (frame.documentId) {
      const target = {tabId:tab.id,documentIds:[frame.documentId]};
      $("#pictures").addEventListener("click", () => showPictures(target,false,data.url));
      $("#diagrams").addEventListener("click", () => showPictures(target,true,data.url));
    } else $("#diagrams").hidden = $("#pictures").hidden = true;
    fields.disabled = false;
    switchMode();
  } catch {
    status("Откройте обычную страницу HTTP или HTTPS и повторите. На служебных страницах браузер запрещает захват.", true);
  }
}
init();
