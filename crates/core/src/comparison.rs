//! Read-only line comparison. Saving is always a separate user action.
mod regions;
mod three_way;
pub use regions::{ChangeRegion, change_regions};
use similar::{ChangeTag, TextDiff};
use std::{sync::Arc, time::Duration};
pub use three_way::three_way;

#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub left: Option<usize>,
    pub right: Option<usize>,
    pub text: String,
    pub block: Option<usize>,
}
#[derive(Default, Debug)]
pub struct Comparison {
    pub lines: Vec<Line>,
    pub added: usize,
    pub removed: usize,
    blocks: Arc<Vec<Block>>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockChoice {
    Local,
    Disk,
    LocalThenDisk,
    DiskThenLocal,
    Inline,
}

#[derive(Debug, Clone)]
struct Block {
    concurrent_insert: bool,
    inline: Option<Arc<String>>,
    combined: Option<BlockChoice>,
    local: std::ops::Range<usize>,
    disk: Arc<String>,
    chosen: bool,
    pending: bool,
    initial: (bool, bool),
}
impl Comparison {
    /// Original block contents before display markers and pagination.
    /// Pass the same right-hand text used to build the comparison.
    pub fn block_text<'a>(&'a self, index: usize, right: &'a str) -> Option<(&'a str, &'a str)> {
        let block = self.blocks.get(index)?;
        Some((block.disk.as_str(), right.get(block.local.clone())?))
    }

    /// Capture before the first manual choice. The same inputs may produce
    /// different block boundaries if the diff algorithm hits its time limit.
    pub fn selection_identity(&self, base: &str, disk: &str, local: &str) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        for field in [base, disk, local] {
            h.update(&field.len().to_le_bytes());
            h.update(field.as_bytes());
        }
        for b in self.blocks.iter() {
            h.update(&b.local.start.to_le_bytes());
            h.update(&b.local.end.to_le_bytes());
            h.update(&b.disk.len().to_le_bytes());
            h.update(b.disk.as_bytes());
            if let Some(text) = &b.inline {
                h.update(&text.len().to_le_bytes());
                h.update(text.as_bytes());
            }
            h.update(&[b.chosen as u8, b.pending as u8, b.concurrent_insert as u8]);
        }
        *h.finalize().as_bytes()
    }

    pub fn can_merge_line(&self, index: usize) -> bool {
        self.inline_preview(index).is_some()
    }

    /// The exact proposed replacement before any decision or link handling.
    pub fn inline_preview(&self, index: usize) -> Option<&str> {
        self.blocks
            .get(index)?
            .inline
            .as_deref()
            .map(String::as_str)
    }

    pub fn can_combine(&self, index: usize) -> bool {
        self.blocks.get(index).is_some_and(|b| b.concurrent_insert)
    }

    pub fn choice(&self, index: usize) -> Option<BlockChoice> {
        let b = self.blocks.get(index)?;
        (!b.pending).then_some(b.combined.unwrap_or(if b.chosen {
            BlockChoice::Disk
        } else {
            BlockChoice::Local
        }))
    }

    pub fn choose(&mut self, index: usize, choice: BlockChoice) -> bool {
        let combined = matches!(
            choice,
            BlockChoice::LocalThenDisk | BlockChoice::DiskThenLocal
        );
        if (combined && !self.can_combine(index))
            || (choice == BlockChoice::Inline && !self.can_merge_line(index))
        {
            return false;
        }
        let Some(b) = Arc::make_mut(&mut self.blocks).get_mut(index) else {
            return false;
        };
        b.combined = (combined || choice == BlockChoice::Inline).then_some(choice);
        b.pending = false;
        b.chosen = choice != BlockChoice::Local;
        true
    }

    pub fn from_disk(&self, index: usize) -> bool {
        self.blocks.get(index).is_some_and(|b| b.chosen)
    }
    pub fn toggle(&mut self, index: usize) {
        if let Some(b) = Arc::make_mut(&mut self.blocks).get_mut(index) {
            b.combined = None;
            b.chosen = !b.chosen;
            b.pending = false;
        }
    }
    /// Restore the automatic side, including an unresolved three-way conflict.
    pub fn reset_block(&mut self, index: usize) {
        if let Some(b) = Arc::make_mut(&mut self.blocks).get_mut(index) {
            b.combined = None;
            (b.chosen, b.pending) = b.initial;
        }
    }

    pub fn remaining(&self) -> usize {
        self.blocks.iter().filter(|b| b.pending).count()
    }
    pub fn pending(&self, i: usize) -> bool {
        self.blocks.get(i).is_some_and(|b| b.pending)
    }
    pub fn keep_local(&mut self, i: usize) {
        if let Some(b) = Arc::make_mut(&mut self.blocks).get_mut(i) {
            b.pending = false;
            b.combined = None;
            b.chosen = false;
        }
    }
    pub fn chosen(&self) -> usize {
        self.blocks.iter().filter(|b| b.chosen).count()
    }
    pub fn preview_plan(&self) -> PreviewPlan {
        PreviewPlan(self.blocks.clone())
    }
    pub fn preview(&self, local: &str) -> Option<String> {
        self.preview_plan().render(local, || false)
    }
}

/// A stable selection for a background reader. Edits detach the block metadata
/// while the original disk fragments remain shared.
pub struct PreviewPlan(Arc<Vec<Block>>);
impl PreviewPlan {
    pub(crate) fn merged_blocks(&self) -> usize {
        self.0
            .iter()
            .filter(|block| block.combined == Some(BlockChoice::Inline))
            .count()
    }

    pub fn render(&self, local: &str, cancelled: impl Fn() -> bool) -> Option<String> {
        self.render_tracked(local, cancelled, |_| {})
    }

    pub(crate) fn render_tracked(
        &self,
        local: &str,
        cancelled: impl Fn() -> bool,
        mut from_disk: impl FnMut(std::ops::Range<usize>),
    ) -> Option<String> {
        let mut out = String::new();
        let mut append = |mut text: &str| {
            while !text.is_empty() {
                if cancelled() {
                    return None;
                }
                let n = text.floor_char_boundary(text.len().min(64 * 1024));
                out.push_str(&text[..n]);
                text = &text[n..];
            }
            Some(())
        };
        let mut cursor = 0;
        let mut written = 0;
        for block in self.0.iter() {
            if cancelled() || block.pending {
                return None;
            }
            if block.chosen {
                let prefix = local.get(cursor..block.local.start)?;
                append(prefix)?;
                written += prefix.len();
                if block.combined == Some(BlockChoice::LocalThenDisk) {
                    append(local.get(block.local.clone())?)?;
                    written += block.local.len();
                }
                // A mixed block has no single original directory. Mark the
                // entire block as touched so moved-link recovery leaves it alone.
                let fragment = if block.combined == Some(BlockChoice::Inline) {
                    block.inline.as_deref()?
                } else {
                    block.disk.as_ref()
                };
                append(fragment)?;
                from_disk(written..written + fragment.len());
                written += fragment.len();
                // Leave the local insertion in the next untouched span when
                // disk goes first. Keep its range separate for moved-link review.
                cursor = if block.combined == Some(BlockChoice::DiskThenLocal) {
                    block.local.start
                } else {
                    block.local.end
                };
            }
        }
        append(local.get(cursor..)?)?;
        Some(out)
    }
}
pub fn compare(left: &str, right: &str) -> Comparison {
    let mut result = Comparison::default();
    if left == right {
        return result;
    }
    let diff = TextDiff::configure()
        .timeout(Duration::from_millis(250))
        .diff_lines(left, right);
    let mut offsets = vec![0];
    for line in diff.new_slices() {
        offsets.push(offsets.last().unwrap() + line.len());
    }
    for group in diff.grouped_ops(3) {
        let mut block = None;
        if !result.lines.is_empty() {
            result.lines.push(Line {
                left: None,
                right: None,
                text: "⋯".into(),
                block: None,
            })
        }
        for op in group {
            for change in diff.iter_changes(&op) {
                let text = change.value();
                if change.tag() == ChangeTag::Equal {
                    block = None;
                } else {
                    let i = *block.get_or_insert_with(|| {
                        // For deletions the operation's empty new range can point
                        // past the actual gap. Count changes already consumed instead.
                        let pos = change.new_index().unwrap_or_else(|| {
                            change.old_index().unwrap() + result.added - result.removed
                        });
                        let at = offsets[pos];
                        Arc::make_mut(&mut result.blocks).push(Block {
                            concurrent_insert: false,
                            inline: None,
                            combined: None,
                            local: at..at,
                            disk: Arc::default(),
                            chosen: false,
                            pending: false,
                            initial: (false, false),
                        });
                        result.blocks.len() - 1
                    });
                    let b = &mut Arc::make_mut(&mut result.blocks)[i];
                    if change.tag() == ChangeTag::Delete {
                        Arc::make_mut(&mut b.disk).push_str(text)
                    } else {
                        b.local.end += text.len()
                    }
                }
                let text = if let Some(line) = text.strip_suffix('\n') {
                    line.to_owned()
                } else {
                    format!("{text}  ⟨нет перевода строки⟩")
                };
                match change.tag() {
                    ChangeTag::Delete => result.removed += 1,
                    ChangeTag::Insert => result.added += 1,
                    ChangeTag::Equal => (),
                }
                result.lines.push(Line {
                    left: change.old_index().map(|n| n + 1),
                    right: change.new_index().map(|n| n + 1),
                    text,
                    block,
                })
            }
        }
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mix_changes_without_reformatting() {
        let disk = "---\nx: 007\n---\n旧\n🧭\nend\n";
        let local = "---\nx: 008\n---\nновое\n🧭\nend";
        let mut d = compare(disk, local);
        assert_eq!(d.blocks.len(), 3);
        assert_eq!(d.lines[1].block, d.lines[2].block);
        d.toggle(1);
        assert_eq!(d.preview(local).unwrap(), "---\nx: 008\n---\n旧\n🧭\nend");
        d.toggle(0);
        d.toggle(2);
        assert_eq!(d.preview(local).unwrap(), disk);
        d.toggle(1);
        assert_eq!(d.chosen(), 2);
    }
    #[test]
    fn whole_blocks_reconstruct_both_versions() {
        let long = "🧭\n".repeat(90);
        for a in [
            "a\rb\rc\r",
            "",
            "a",
            "a\n",
            "\n\nb\n",
            "x\nb\na",
            "🐾\na\n",
            &long,
        ] {
            for b in [
                "a\rb\rd\r",
                "",
                "a\nb\n",
                "a\n\n",
                "b",
                "a\na\n",
                &format!("new\n{long}tail"),
            ] {
                let mut d = compare(a, b);
                assert_eq!(d.preview(b).unwrap(), b);
                for i in 0..d.blocks.len() {
                    d.toggle(i)
                }
                assert_eq!(d.preview(b).unwrap(), a);
            }
        }
    }
    #[test]
    fn line_numbers_and_context() {
        let text = (1..30).map(|i| format!("Строка {i}\n")).collect::<String>();
        let next = text
            .replace("Строка 2\n", "Локально 🧭\n")
            .replace("Строка 28\n", "");
        let diff = compare(&text, &next);
        assert_eq!((diff.removed, diff.added), (2, 1));
        assert_eq!(diff.lines[1].left, Some(2));
        assert_eq!(diff.lines[1].right, None);
        assert_eq!(diff.lines[2].right, Some(2));
        assert_eq!(diff.lines[2].text, "Локально 🧭");
        assert_eq!(
            diff.lines
                .iter()
                .filter(|l| l.left.is_none() && l.right.is_none())
                .count(),
            1
        );
        assert!(!diff.lines.iter().any(|l| l.text == "Строка 13"));
        assert_eq!(diff.lines.last().unwrap().right, Some(28));
    }
    #[test]
    fn blank_lines_and_final_newline() {
        assert!(compare("a\n", "a\n").lines.is_empty());
        assert_eq!(compare("", "a\n\n").added, 2);
        let diff = compare("текст", "текст\n");
        assert_eq!((diff.removed, diff.added), (1, 1));
        assert!(diff.lines[0].text.contains("нет перевода строки"));
    }
}
