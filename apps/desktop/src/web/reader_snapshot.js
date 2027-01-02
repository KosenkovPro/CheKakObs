// Shared WebView2 and WebKit host script. Read only the loaded document and do not mutate it.
// Keep the selection and the document in one navigation snapshot.
((fullPage, readSelection) => {
    const limit = 500000;
    const tooLarge = [0, true, ""];
    const selection = fullPage ? ["", "", ""] : readSelection(false);
    if (!selection.length) return [tooLarge, ["", "", ""]];
    let body = document.body;
    if (!body) return [[0, false, ""], selection];
    const escape = s => s.replaceAll("&", "&amp;").replaceAll("<", "&lt;")
        .replaceAll(">", "&gt;").replaceAll('"', "&quot;");
    const blocks = new Set(["p","br","hr","div","section","article","header","footer",
        "blockquote","li","pre","tr","td","th","h1","h2","h3","h4","h5","h6","dt","dd","a","img"]);
    const excluded = new Set(["script","style","iframe","noscript","textarea","template",
        "xmp","noembed","object","embed","input","select","button","canvas","svg","audio","video","datalist"]);
    // A reader should prefer the main content. Find and explicit selections
    // need the whole page, including header and footer text.
    if (!fullPage && !selection[0]) {
        const mains = body.querySelectorAll('main, [role="main"]');
        if (mains.length === 1) {
            const main = mains[0];
            let visible = main.getClientRects().length > 0;
            for (let node = main; visible && node; node = node.parentElement) {
                const style = getComputedStyle(node);
                visible = !node.hidden && !excluded.has(node.localName)
                    && !(node.localName === "details" && !node.open)
                    && style.display !== "none" && style.visibility !== "hidden"
                    && style.visibility !== "collapse" && style.contentVisibility !== "hidden";
            }
            if (visible && main.firstChild) body = main;
        }
    }
    const attribute = (node, key, max) => {
        const value = node.getAttribute(key);
        return value && value.length <= max ? ' ' + key + '="' + escape(value) + '"' : "";
    };
    const base = document.querySelector("base[href]");
    // On markup overflow retry without attributes, never with unfiltered innerText.
    const capture = plain => {
        const budget = plain ? limit : 1300000;
        const overflow = plain ? tooLarge : null;
        let html = !plain && base ? "<base" + attribute(base, "href", 8192) + ">" : "";
        let count = 0, characters = 0;
        // Keep only the traversal spine. Never serialize forms, scripts or raw DOM.
        const stack = [];
        let node = body;
        while (node) {
            if (++count > 100000) return tooLarge;
            if (html.length > budget) return overflow;
            if (node.nodeType === Node.TEXT_NODE) {
                characters += node.length;
                if (characters > limit) return tooLarge;
                html += plain ? node.data : escape(node.data);
            } else if (node.nodeType === Node.ELEMENT_NODE && !excluded.has(node.localName)) {
                const style = getComputedStyle(node);
                if (!node.hidden && style.display !== "none" && style.visibility !== "hidden" &&
                    style.visibility !== "collapse" && style.contentVisibility !== "hidden") {
                    const tag = blocks.has(node.localName) ? node.localName : "span";
                    let close = "";
                    if (plain) {
                        if (tag === "img") html += (node.getAttribute("alt") || "").slice(0, 4096);
                        else if (tag !== "a" && tag !== "span") {
                            if (html && !html.endsWith("\n")) html += "\n";
                            if (tag !== "br" && tag !== "hr") close = "\n";
                        }
                    } else {
                        let attrs = attribute(node, "id", 1024);
                        if (tag === "a") attrs += attribute(node, "href", 8192) + attribute(node, "name", 1024);
                        if (tag === "img") attrs += attribute(node, "alt", 4096);
                        const emit = tag !== "span" || attrs;
                        if (emit) html += "<" + tag + attrs + ">";
                        close = emit && tag !== "br" && tag !== "hr" && tag !== "img" ? "</" + tag + ">" : "";
                    }
                    const first = node.localName === "details" && !node.open
                        ? node.querySelector(":scope > summary") : node.firstChild;
                    if (first) {
                        stack.push([node, close]);
                        node = first;
                        continue;
                    }
                    html += close;
                }
            }
            while (stack.length) {
                const parent = stack[stack.length - 1][0];
                if (node.nextSibling && !(parent.localName === "details" && !parent.open)) break;
                const [up, close] = stack.pop();
                html += close;
                node = up;
            }
            node = node === body ? null : node.nextSibling;
        }
        if (body !== document.body && characters === 0) {
            body = document.body;
            return capture(plain);
        }
        return html.length > budget ? overflow : [plain ? 2 : 0, false, html];
    };
    return [capture(false) ?? capture(true), selection];
})
