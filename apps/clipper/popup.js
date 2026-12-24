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
const drafts = new Map(), originals = new Map();
const restore = $("#restore");

// Runs in the isolated world of the top frame, only when the user opens the popup.
function collectPage() {
  const selected = window.getSelection()?.toString().trim() || "";
  const main = Array.from(document.querySelectorAll("article,main,[role=main]"))
    .find(el => el.getClientRects().length && getComputedStyle(el).visibility === "visible") || document.body;
  const article = main.innerText.trim();
  const page = main === document.body ? article : document.body.innerText.trim();
  const description = document.querySelector('meta[name="description"],meta[property="og:description"]')?.content?.trim();
  const limit = s => s.length <= 2000000 ? s : null;
  function extract(root) {
    const result = [];
    let parts = [], count = 0, size = 0, linkCount = 0, linkBytes = 0;
    const utf8 = new TextEncoder();
    const widths = [];
    function flush(context) {
      let text = "", pending = false, offset = 0;
      const links = [];
      if (context.kind === "code") {
        text = parts.map(p => p.value).join("").replace(/\r\n?/g, "\n");
      } else {
        for (const {value, anchor} of parts) {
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
      if (!text.trim()) return;
      if (result.length >= 10000) throw new RangeError();
      const block = {kind:context.kind, text};
      if (links.length) block.links = links.map(({start,end,url}) => ({start,end,url}));
      if (context.kind === "bullet" || context.kind === "number") {
        const depth = Math.min(context.depth, widths.length, 12);
        widths.length = depth;
        if (depth) block.depth = depth;
        widths.push(context.kind === "bullet" ? 2 : 3);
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
    function walk(node, context, depth, anchor = null) {
      if (++count > 80000 || depth > 96) throw new RangeError();
      if (node.nodeType === Node.TEXT_NODE) {
        size += node.length;
        if (size > 2000000) throw new RangeError();
        parts.push({value:node.data, anchor});
        return;
      }
      if (node.nodeType !== Node.ELEMENT_NODE) return;
      if (skip(node)) return;
      if (node.tagName === "A" && node.hasAttribute("href")) {
        anchor = /^https?:$/.test(node.protocol) && !node.username && !node.password ? node : null;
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
            next.depth = 0;
            for (let el = node.parentElement; el && el !== root; el = el.parentElement) {
              if (el.tagName === "LI") next.depth++;
            }
          }
        }
      }
      if (node.matches("details:not([open])")) {
        const summary = node.querySelector(":scope > summary");
        if (summary) walk(summary, next, depth + 1);
      } else {
        for (const child of node.childNodes) walk(child, next, depth + 1, anchor);
      }
      if (node.matches("td,th")) parts.push({value:" "});
      if (boundary) flush(next);
    }
    const context = {kind:"paragraph"};
    walk(root, context, 0);
    flush(context);
    return result.length ? result : null;
  }
  let structured = null;
  try { if (limit(article)) structured = extract(main); } catch { /* Plain modes remain available. */ }
  return {
    structured,
    selection: limit(selected),
    article: limit(article),
    page: limit(page),
    bookmark: limit(description || document.title || location.hostname),
    title: (document.title || location.hostname).replace(/\s+/g," ").trim().slice(0,240),
    url: location.href
  };
}

function status(message, error = false) {
  hint.textContent = message;
  hint.dataset.error = String(error);
}

function validUrl(value) {
  try {
    const url = new URL(value);
    return /^https?:$/.test(url.protocol) && !url.username && !url.password &&
      !/[\u0000-\u001f\\\u202a-\u202e\u2066-\u2069]/.test(value) && url.href.length <= 8192;
  } catch {
    return false;
  }
}

function blockName(block, index) {
  const names = {quote:"Цитата", bullet:"Список", number:"Нумерация", paragraph:"Абзац", code:"Код"};
  return (index + 1) + ". " + (names[block.kind] ?? block.kind.toUpperCase()) +
    (block.links?.length ? " · ссылки" : "") + " — " + block.text.slice(0, 52).replace(/\s+/g," ");
}

function articlePreview() {
  const widths = [];
  return blocks.map(({kind, text, depth = 0}) => {
    widths.length = depth;
    const indent = " ".repeat(widths.reduce((a,b) => a+b, 0));
    if (kind === "bullet" || kind === "number") {
      widths.push(kind === "bullet" ? 2 : 3);
      return indent + (kind === "bullet" ? "- " : "1. ") + text;
    }
    if (kind === "code") return "~~~\n" + text + "\n~~~";
    const prefix = kind === "quote" ? "> " : kind === "paragraph" ? "" : "#".repeat(Number(kind[1])) + " ";
    return prefix + text;
  }).join("\n\n");
}

function showBlock() {
  const block = blocks[picker.selectedIndex - 1];
  restore.hidden = !originals.has(picker.selectedIndex - 1);
  body.readOnly = !block;
  body.value = block ? block.text : articlePreview();
  body.scrollTop = 0;
  linkPanel.replaceChildren();
  linkPanel.hidden = !block?.links?.length;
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
  update();
}

function selectedBlocks() {
  return blocks.map(({links, ...block}) => {
    const chosen = links?.filter(link => link.include).map(({start,end,url}) => ({start,end,url}));
    if (chosen?.length) block.links = chosen;
    return block;
  });
}

function payload() {
  if (active === "structured") return "CheKakObs-Clip/2\n" + JSON.stringify({
    title: title.value.trim(), url: address.value.trim(), blocks:selectedBlocks()
  });
  return "CheKakObs-Clip/1\n" + JSON.stringify({
    title: title.value.trim(), url: address.value.trim(), text: body.value
  });
}

function update() {
  const structured = active === "structured";
  const bytes = structured ? encoder.encode(blocks.map(b => b.text).join("\n\n")).length : encoder.encode(body.value).length;
  const invalid = structured ? blocks.findIndex(b => !b.text.trim() || b.text.includes("\0")) : -1;
  $("#size").textContent = format.format(bytes) + " байт";
  let error = "";
  if (drafts.get(active) === null) error = "Слишком много текста. Выберите другой режим или выделите фрагмент на странице.";
  else if (!validUrl(address.value.trim())) error = "Укажите адрес HTTP или HTTPS без логина и пароля.";
  else if (!/[\p{L}\p{N}]/u.test(title.value)) error = "Добавьте в название буквы или цифры.";
  else if (invalid >= 0) error = "Заполните блок №" + (invalid + 1) + ".";
  else if (!body.value.trim() || body.value.includes("\0")) error = "Проверьте текст вырезки.";
  else if (bytes > 2000000 || encoder.encode(payload()).length > 4194304) error = active === "structured"
    ? "Слишком большая статья. Выберите текст без разметки или выделите фрагмент."
    : "Сократите текст до 2 МБ.";
  copy.disabled = Boolean(error);
  status(error || (active === "structured" ?
    (picker.selectedIndex === 0 ? "Выберите блок для правки и включения ссылок." : "Правка блока удаляет его ссылки.") +
    " Выбрано ссылок — " + blocks.reduce((n,b) => n + (b.links?.filter(l => l.include).length ?? 0), 0) +
    ". Копирование заменит содержимое буфера." :
    "Проверьте текст и адрес. При копировании вырезка заменит содержимое буфера обмена."), Boolean(error));
}

function switchMode() {
  if (active && active !== "structured" && drafts.get(active) !== null) drafts.set(active, body.value);
  active = mode.value;
  restore.hidden = true;
  $("#choose").hidden = active !== "structured";
  linkPanel.hidden = true;
  if (active === "structured") return showBlock();
  body.value = drafts.get(active) ?? "";
  body.readOnly = drafts.get(active) === null;
  update();
}

mode.addEventListener("change", switchMode);
restore.addEventListener("click", () => {
  const i = picker.selectedIndex - 1;
  if (!originals.has(i)) return;
  blocks[i] = originals.get(i);
  originals.delete(i);
  picker.selectedOptions[0].textContent = blockName(blocks[i], i);
  showBlock();
});
picker.addEventListener("change", showBlock);
title.addEventListener("input", update);
body.addEventListener("input", () => {
  if (active === "structured" && picker.selectedIndex > 0) {
    const i = picker.selectedIndex - 1;
    if (!originals.has(i)) {
      originals.set(i, blocks[i]);
      blocks[i] = {...blocks[i]};
    }
    restore.hidden = false;
    blocks[i].text = body.value;
    delete blocks[i].links;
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
    blocks = data.structured;
    if (blocks) {
      const choices = document.createDocumentFragment();
      choices.append(new Option("Вся статья · просмотр", "all"));
      blocks.forEach((block, i) => {
        if (block.links) block.links = block.links.filter(l => validUrl(l.url));
        choices.append(new Option(blockName(block, i), String(i)));
      });
      picker.replaceChildren(choices);
      picker.selectedIndex = 0;
    }
    for (const option of mode.options) drafts.set(option.value, data[option.value]);
    mode.querySelector('[value="structured"]').disabled = !blocks;
    mode.options[0].disabled = data.selection === "";
    mode.value = data.selection !== "" ? "selection" : data.article ? "article" : "bookmark";
    title.value = data.title;
    address.value = originalUrl = data.url;
    fields.disabled = false;
    switchMode();
  } catch {
    status("Откройте обычную страницу HTTP или HTTPS и повторите. На служебных страницах браузер запрещает захват.", true);
  }
}
init();
