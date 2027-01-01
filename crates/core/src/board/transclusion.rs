//! Bounded note embeds in Canvas cards. Cycles remain navigable links.
//! No task in an excerpt is bound to the text node or the source note.
use super::{
    Board, CardBlock, CardPreview, CardStyle, CardWatch, HashMap, NoteExcerpt, Vault, card,
};
use crate::references;
use std::io::Read;

pub(super) fn section(text: &str, fragment: &str, cap: usize) -> Option<(String, usize)> {
    let rows = references::fragment_range(text, fragment)?;
    let lines = text.lines().skip(rows.start).take(rows.len());
    let marker = fragment
        .strip_prefix('#')
        .and_then(|part| {
            percent_encoding::percent_decode_str(part)
                .decode_utf8()
                .ok()
        })
        .filter(|part| part.starts_with('^'));
    let snippet: String = lines
        .enumerate()
        .flat_map(|(i, line)| {
            let text = if i + 1 == rows.len()
                && let Some(id) = marker.as_deref()
                && references::block_id(line) == Some(id)
            {
                line.trim_end().strip_suffix(id).unwrap_or(line).trim_end()
            } else {
                line
            };
            (i > 0).then_some('\n').into_iter().chain(text.chars())
        })
        .take(cap + 1)
        .collect();
    Some((snippet, rows.start))
}

const MAX_DEPTH: usize = 4;

struct Insert {
    node: String,
    parent: Option<usize>,
    block: usize,
    from: String,
    path: String,
    target: String,
    position: Option<card::CellPosition>,
    preview: CardPreview,
    depth: usize,
}

struct Queue {
    pending: Vec<Insert>,
    remaining: usize,
    candidates: usize,
}

impl Queue {
    fn schedule(
        &mut self,
        v: &Vault,
        watch: &mut CardWatch,
        node: &str,
        parent: Option<usize>,
        requests: Vec<card::Request>,
    ) {
        let depth = parent.map_or(1, |i| self.pending[i].depth + 1);
        if depth > MAX_DEPTH {
            return;
        }
        for (block, from, target, position) in requests {
            if self.candidates == 0 || self.remaining == 0 {
                break;
            }
            self.candidates -= 1;
            let paths = v.link_targets(&from, &target);
            let [path] = paths.as_slice() else { continue };
            // Only reject ancestors of this occurrence. Two cells can
            // independently include the same file or different sections.
            let mut ancestor = parent;
            let mut cycle = path == &from;
            while let Some(i) = ancestor {
                let owner = &self.pending[i];
                cycle |= path == &owner.from;
                ancestor = owner.parent;
            }
            if cycle {
                continue;
            }
            if let Some(preview) = read_excerpt(v, watch, &mut self.remaining, path, &target) {
                self.pending.push(Insert {
                    node: node.to_owned(),
                    parent,
                    block,
                    from,
                    path: path.clone(),
                    target,
                    position,
                    preview,
                    depth,
                });
            }
        }
    }
}

pub(super) fn expand(
    v: &Vault,
    board: &Board,
    cards: &mut HashMap<String, CardPreview>,
    watch: &mut CardWatch,
) {
    // All direct embeds on the board have priority over nested ones.
    // Charge failed attempts and share one budget across all depths.
    let mut queue = Queue {
        pending: Vec::new(),
        remaining: 2 * 1024 * 1024,
        candidates: 32,
    };
    for node in &board.nodes {
        if let Some(card) = cards.get_mut(&node.id) {
            queue.schedule(
                v,
                watch,
                &node.id,
                None,
                std::mem::take(&mut card.requested),
            );
        }
    }
    let mut i = 0;
    while i < queue.pending.len() {
        let job = &mut queue.pending[i];
        let node = job.node.clone();
        let requests = std::mem::take(&mut job.preview.requested);
        queue.schedule(v, watch, &node, Some(i), requests);
        i += 1;
    }
    // Children precede their parent on installation, and siblings are
    // inserted right-to-left to keep original anchor indices valid.
    while let Some(job) = queue.pending.pop() {
        let card = match job.parent {
            Some(i) => &mut queue.pending[i].preview,
            None => {
                let Some(card) = cards.get_mut(&job.node) else {
                    continue;
                };
                card
            }
        };
        insert_after(
            card,
            job.block,
            job.path,
            job.target,
            job.position,
            job.preview,
        );
    }
    for card in cards.values_mut().filter(|c| !c.excerpts.is_empty()) {
        if let [excerpt] = card.excerpts.as_slice() {
            card.embedded_note = Some(excerpt.path.clone());
        }
        if let Some(source) = card.fold_source {
            let mut hash = blake3::Hasher::new();
            hash.update(&source);
            hash.update(card.text.as_bytes());
            for e in &card.excerpts {
                hash.update(e.path.as_bytes()).update(&[0]);
            }
            card.fold_source = Some(*hash.finalize().as_bytes());
        }
    }
}

fn read_excerpt(
    v: &Vault,
    watch: &mut CardWatch,
    remaining: &mut usize,
    path: &str,
    target: &str,
) -> Option<CardPreview> {
    let stamp = CardWatch::stamp(v, path);
    watch.0.push((path.to_owned(), stamp));
    let Ok(file) = v
        .checked(path)
        .and_then(|p| std::fs::File::open(p).map_err(crate::err))
    else {
        return None;
    };
    let limit = (*remaining).min(256 * 1024);
    let mut bytes = Vec::new();
    let read = file.take((limit + 1) as u64).read_to_end(&mut bytes);
    *remaining = remaining.saturating_sub(bytes.len());
    if read.is_err() || bytes.len() > limit {
        return None;
    }
    let Ok(raw) = std::str::from_utf8(&bytes) else {
        return None;
    };
    let Ok(note) = Vault::decode_note(path, raw, v.revision(path, &bytes)) else {
        return None;
    };
    let address = references::address(target);
    let cap = 16 * 1024;
    let mut body = if let Some(at) = address.find('#').filter(|&i| i + 1 < address.len()) {
        section(&note.text, &address[at..], cap)?.0
    } else {
        crate::properties::body(&note.text)
            .chars()
            .take(cap + 1)
            .collect()
    };
    let truncated = if let Some((end, _)) = body.char_indices().nth(cap) {
        body.truncate(end);
        true
    } else {
        false
    };
    if body.trim().is_empty() {
        return None;
    }
    let mut preview = card::render_sourced(v, path, &body, truncated, Some(&note.rev));
    if preview.text.is_empty() {
        return None;
    }
    preview.truncated = truncated;
    Some(preview)
}

fn shift(range: &mut std::ops::Range<usize>, offset: usize) {
    range.start += offset;
    range.end += offset;
}

fn shift_block(block: &mut CardBlock, offset: usize) {
    shift(&mut block.text, offset);
    if let CardStyle::Table { cells, .. } = &mut block.style {
        for cell in cells {
            shift(cell, offset);
        }
    }
}

fn insert_after(
    card: &mut CardPreview,
    index: usize,
    path: String,
    target: String,
    position: Option<card::CellPosition>,
    mut inner: CardPreview,
) {
    let anchor = &card.blocks[index];
    let at = anchor.text.end;
    let parent = if matches!(anchor.style, CardStyle::Callout(_)) {
        Some(index)
    } else {
        anchor.parent
    };
    let first = index + 1;
    let offset = at + 1;
    let len = inner.text.len() + 1;
    if inner.blocks.is_empty() {
        inner.blocks.push(CardBlock {
            objects: Vec::new(),
            text: 0..inner.text.len(),
            style: CardStyle::Paragraph,
            parent: None,
            marker: 0,
            quote_depth: 0,
            list_depth: 0,
            list_marker: None,
            fold_end: 0,
            range_folded: false,
        });
    }
    let count = inner.blocks.len();
    // Inserted notes belong to every enclosing section and list, including a final
    // child whose old exclusive end coincides with the insertion point.
    for block in &mut card.blocks {
        if block.fold_end >= first {
            block.fold_end += count;
        }
    }
    for block in &mut card.blocks[first..] {
        shift_block(block, len);
        if let Some(p) = &mut block.parent
            && *p >= first
        {
            *p += count;
        }
    }
    for (i, _) in &mut card.note_tasks {
        if *i >= first {
            *i += count;
        }
    }
    for block in &mut inner.blocks {
        shift_block(block, offset);
        if block.fold_end != 0 {
            block.fold_end += first;
        }
        block.parent = block.parent.map(|p| p + first).or(parent);
        // Task lines in an editable source are one-based. Never let a task
        // inside a read-only excerpt resolve to an outer checkbox.
        if let CardStyle::Task { line, .. } = &mut block.style {
            *line = 0;
        }
    }
    card.blocks.splice(first..first, inner.blocks);
    fn insert_runs<T>(
        outer: &mut Vec<(std::ops::Range<usize>, T)>,
        mut runs: Vec<(std::ops::Range<usize>, T)>,
        at: usize,
        len: usize,
    ) {
        let split = outer.partition_point(|(r, _)| r.start < at);
        for (r, _) in &mut outer[split..] {
            shift(r, len);
        }
        for (r, _) in &mut runs {
            shift(r, at + 1);
        }
        outer.splice(split..split, runs);
    }
    insert_runs(&mut card.line.spans, inner.line.spans, at, len);
    insert_runs(&mut card.line.formats, inner.line.formats, at, len);
    card.line
        .text
        .insert_str(at, &format!("\n{}", inner.line.text));
    card.truncated |= inner.truncated;
    if let Some(digest) = inner.fold_source {
        let mut hash = blake3::Hasher::new();
        if let Some(outer) = card.fold_source {
            hash.update(&outer);
        }
        card.fold_source = Some(*hash.update(&digest).finalize().as_bytes());
    }
    for e in &mut card.excerpts {
        if let Some(row) = &mut e.table_block
            && *row >= first
        {
            *row += count;
        }
        e.start_byte += len;
        e.end_byte += len;
    }
    for e in &mut inner.excerpts {
        if let Some(row) = &mut e.table_block {
            *row += first;
        }
        e.depth += 1;
        e.start_byte += offset;
        e.end_byte += offset;
    }
    card.excerpts.splice(0..0, inner.excerpts);
    card.excerpts.insert(
        0,
        NoteExcerpt {
            depth: 1,
            path,
            target,
            table_block: position.as_ref().map(|_| index),
            column: position.as_ref().map(|p| p.column),
            before_slot: position.map(|p| p.before_slot),
            start_byte: offset,
            end_byte: at + len,
            truncated: inner.truncated,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Inline;
    use std::fs;

    #[test]
    fn nested_cells_track_the_innermost_source_and_stop_cycles() {
        let root = tempfile::tempdir().unwrap();
        let d = root.path();
        for (name, body) in [
            ("A.md", "| Заголовок |\n| --- |\n| ![[B]] |\n"),
            ("B.md", "Ссылка ![[A]]\n![[C]]"),
            ("C.md", "Глубина 🎯 [[A]]\n![[D]]"),
            ("D.md", "Четыре\n![[E]]"),
            ("E.md", "Запредельный текст"),
        ] {
            fs::write(d.join(name), body).unwrap();
        }
        let board: Board = serde_json::from_value(serde_json::json!({"nodes":[{
            "id":"a","type":"text","x":0,"y":0,"width":600,"height":700,
            "text":"| Имя | Данные |\n| --- | --- |\n| ![[A]] | ![[A]] |\n"
        }]}))
        .unwrap();
        let v = Vault::open(d).unwrap();
        let (cards, watch) = v.board_watched_layouts("Map.canvas", &board);
        let card = &cards["a"];
        assert_eq!(card.excerpts.len(), 8);
        assert_eq!(card.text.matches("Четыре").count(), 2);
        assert!(!card.text.contains("Запредельный текст"));
        for (col, chain) in card.excerpts.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(chain[0].column, Some(col));
            assert_eq!(chain[1].column, Some(0));
            assert_ne!(chain[0].table_block, chain[1].table_block);
            for (i, e) in chain.iter().enumerate() {
                assert_eq!(e.depth, i + 1);
                if i > 0 {
                    assert!(
                        e.start_byte > chain[i - 1].start_byte
                            && e.end_byte <= chain[i - 1].end_byte
                    );
                }
            }
            let at = chain[2].start_byte;
            let r = at..at + "Глубина".len();
            assert_eq!(card.excerpt_at(&r).unwrap().path, "C.md");
            assert_eq!(card.cell_at(&r).unwrap().path, "B.md");
        }
        assert!(!watch.changed(&v));
        fs::write(d.join("C.md"), "Изменение").unwrap();
        assert!(watch.changed(&v));
    }

    #[test]
    fn table_embeds_keep_cell_and_block_after_preceding_inserts() {
        let root = tempfile::tempdir().unwrap();
        let d = root.path();
        for (name, body) in [
            ("A.md", "Сначала\n# Глава\nТекст"),
            ("B.md", "Второй [[A]]"),
            ("Report.pdf", ""),
            ("Tasks.base", ""),
        ] {
            fs::write(d.join(name), body).unwrap();
        }
        let board: Board = serde_json::from_value(serde_json::json!({"nodes":[{
            "id":"a","type":"text","x":0,"y":0,"width":600,"height":700,
            "text":concat!("![[A]]\n\n| Имя | Данные |\n| --- | --- |\n",
                "| ![[B]] | ![[Report.pdf#page=2\\|Лист]] ![[Tasks.base#Today]] |\n",
                "| ![[Report.pdf#page=3]] | ![[B]] |\n")
        }]}))
        .unwrap();
        let cards = Vault::open(d)
            .unwrap()
            .board_card_layouts("Map.canvas", &board);
        let card = &cards["a"];
        assert_eq!(card.excerpts.len(), 3);
        assert!(card.excerpts[0].table_block.is_none());
        for (i, e) in card.excerpts[1..].iter().enumerate() {
            assert_eq!(e.column, Some(i));
            assert_eq!(e.before_slot, Some(i));
            assert_eq!(&card.text[e.start_byte..e.end_byte], "Второй A");
            let row = &card.blocks[e.table_block.unwrap()];
            let CardStyle::Table {
                cells,
                object_columns,
                ..
            } = &row.style
            else {
                panic!()
            };
            assert!(card.text[cells[i].clone()].contains('↳'));
            assert_eq!(
                object_columns.as_slice(),
                if i == 0 { &[1, 1][..] } else { &[0][..] }
            );
            assert!(
                matches!(&row.objects[0], crate::board::CardObject::Pdf(t) if t.page as usize == i + 2)
            );
            if i == 0 {
                assert!(matches!(&row.objects[1], crate::board::CardObject::Base(_)));
            }
        }
    }

    #[test]
    fn list_bounds_follow_inserted_excerpts() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("Inner.md"), "- Parent\n  - [[Child]]").unwrap();
        let board: Board = serde_json::from_str(r#"{"nodes":[
            {"id":"a","type":"text","text":"- A\n  - ![[Inner]]\n- [[Outside]]","x":0,"y":0,"width":200,"height":120}
        ]}"#).unwrap();
        let v = Vault::open(root.path()).unwrap();
        let mut cards = v.board_card_layouts("Map.canvas", &board);
        let card = cards.get_mut("a").unwrap();
        assert_eq!(card.excerpts.len(), 1);
        assert!(card.blocks[2].set_fold(true));
        assert!(card.blocks[0].set_fold(true));
        let labels = card
            .visible_spans()
            .map(|(r, _)| &card.text[r.clone()])
            .collect::<Vec<_>>();
        assert_eq!(labels, ["Outside"]);
        assert!(card.blocks[0].set_fold(false));
        assert!(
            card.visible_spans()
                .all(|(r, _)| &card.text[r.clone()] != "Child")
        );
        assert!(card.blocks[2].set_fold(false));
        assert!(
            card.visible_spans()
                .any(|(r, _)| &card.text[r.clone()] == "Child")
        );
    }

    #[test]
    fn mixed_cards_preserve_outer_tasks_and_folded_ranges() {
        let root = tempfile::tempdir().unwrap();
        let d = root.path();
        fs::write(d.join("A.md"), "- [ ] Вложено\n[[B|Путь]]").unwrap();
        fs::write(d.join("B.md"), "Второй").unwrap();
        fs::write(d.join("Parent.md"), "![[A]]\n- [x] Снаружи").unwrap();
        let board: Board = serde_json::from_str(r##"{"nodes":[
            {"id":"a","type":"text","text":"- [ ] Своя\nДо ![[A]] и ![[B]]\nПосле [[A|Назад]]","x":0,"y":0,"width":200,"height":120},
            {"id":"b","type":"text","text":"> [!note]- Файлы\n> ![[A]]\n\n[[B|Видно]]","x":0,"y":0,"width":200,"height":120},
            {"id":"c","type":"file","file":"Parent.md","x":0,"y":0,"width":200,"height":120}
        ]}"##).unwrap();
        let v = Vault::open(d).unwrap();
        let cards = v.board_card_layouts("Map.canvas", &board);
        let a = &cards["a"];
        assert_eq!(a.excerpts.len(), 2);
        let bodies = a
            .excerpts
            .iter()
            .map(|e| &a.text[e.start_byte..e.end_byte])
            .collect::<Vec<_>>();
        assert!(bodies[0].contains("Вложено"));
        assert_eq!(bodies[1], "Второй");
        assert!(
            a.visible_spans()
                .any(|(r, _)| &a.text[r.clone()] == "Назад")
        );
        assert_eq!(a.tasks.rows().len(), 1);
        let lines = a
            .blocks
            .iter()
            .filter_map(|b| match b.style {
                CardStyle::Task { line, .. } => Some(line),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(lines, [1, 0]);
        let b = &cards["b"];
        assert_eq!(b.excerpts.len(), 1);
        assert!(
            b.visible_spans()
                .all(|(r, _)| &b.text[r.clone()] == "Видно")
        );
        let c = &cards["c"];
        assert_eq!(c.note_tasks.len(), 1);
        let block = &c.blocks[c.note_tasks[0].0];
        assert!(c.text[block.text.clone()].contains("Снаружи"));
    }

    #[test]
    fn embedded_note_ranges_are_display_only_and_watched() {
        let root = tempfile::tempdir().unwrap();
        let d = root.path();
        fs::create_dir(d.join("Docs")).unwrap();
        let path = d.join("Docs/Log.md");
        let raw = "\u{feff}---\r\nkey: secret\r\n---\r\n# Start\r\n- [ ] План\r\n[[Day|День]]\r\n![[Log]]\r\n# Other\r\nМоре ^sea\r\n";
        fs::write(&path, raw).unwrap();
        fs::write(d.join("Docs/Day.md"), "Tomorrow").unwrap();
        let board: Board = serde_json::from_str(r##"{"nodes":[
            {"id":"a","type":"text","text":"![[Docs/Log#Start|Журнал]]","x":0,"y":0,"width":200,"height":120},
            {"id":"b","type":"text","text":"![[Docs/Log#^sea]]","x":0,"y":0,"width":200,"height":120},
            {"id":"c","type":"text","text":"До ![[Docs/Log]]","x":0,"y":0,"width":200,"height":120},
            {"id":"d","type":"text","text":"![[Docs/Log#Missing]]","x":0,"y":0,"width":200,"height":120}
        ]}"##).unwrap();
        let v = Vault::open(d).unwrap();
        let (cards, watch) = v.board_watched_layouts("Map.canvas", &board);
        let a = &cards["a"];
        assert_eq!(a.embedded_note.as_deref(), Some("Docs/Log.md"));
        assert!(a.text.starts_with("↳ Журнал\n") && a.text.contains("План"));
        assert!(!a.text.contains("secret") && !a.text.contains("Море"));
        assert!(a.tasks.rows().is_empty() && a.note_tasks.is_empty());
        assert!(a.visible_spans().any(|(r, action)| {
            &a.text[r.clone()] == "День"
                && matches!(action, Inline::Link { from, .. } if from == "Docs/Log.md")
        }));
        assert_eq!(a.text.matches("План").count(), 1);
        assert!(cards["b"].text.trim_end().ends_with("Море"));
        assert!(cards["c"].text.contains("Море") && cards["d"].embedded_note.is_none());
        assert_eq!(fs::read(&path).unwrap(), raw.as_bytes());
        assert!(!watch.changed(&v));
        fs::write(&path, "Changed").unwrap();
        assert!(watch.changed(&v));
    }
}
