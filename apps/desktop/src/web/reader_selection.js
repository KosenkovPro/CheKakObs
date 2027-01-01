// WebKit displays a sanitized snapshot. On a live page only inspect the
// selected text and its two boundary text nodes, never surrounding forms.
(snapshot => {
    const s = window.getSelection();
    if (!s || s.isCollapsed || !s.rangeCount) return ["", "", ""];
    const text = s.toString();
    if (text.length > 500000) return [];
    if (!text.trim()) return ["", "", ""];
    const r = s.getRangeAt(0);
    const left = r.startContainer, right = r.endContainer;
    let before = "", after = "";
    if (snapshot && document.body) {
        const a = document.createRange();
        a.selectNodeContents(document.body);
        a.setEnd(left, r.startOffset);
        before = a.toString().slice(-160);
        a.selectNodeContents(document.body);
        a.setStart(right, r.endOffset);
        after = a.toString().slice(0, 160);
    } else {
        if (left.nodeType === Node.TEXT_NODE)
            before = left.data.slice(Math.max(0, r.startOffset - 160), r.startOffset);
        if (right.nodeType === Node.TEXT_NODE)
            after = right.data.slice(r.endOffset, r.endOffset + 160);
    }
    // A clipped UTF-16 surrogate pair must not invalidate the JSON result.
    return [text, before.replace(/^[\uDC00-\uDFFF]/, ""), after.replace(/[\uD800-\uDBFF]$/, "")];
})
