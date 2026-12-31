use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct CopyText {
    source: &'static str,
    block: Option<usize>,
}

impl CopyText {
    pub(crate) fn label(self, lang: vault::UiLanguage) -> &'static str {
        match (self.source, self.block) {
            ("editor", _) => lang.text("Копировать блок редактора", "Copy editor block"),
            ("right", Some(_)) => lang.text("Копировать блок Б", "Copy block B"),
            (_, Some(_)) => lang.text("Копировать блок А", "Copy block A"),
            ("right", None) => lang.text("Копировать текст Б", "Copy text B"),
            _ => lang.text("Копировать текст А", "Copy text A"),
        }
    }

    pub(super) fn describe(self, bytes: usize) -> Value {
        let mut item = json!({"textSource":self.source,"bytes":bytes});
        if let Some(block) = self.block {
            item["block"] = json!(block + 1);
        }
        item
    }
}

impl Loaded {
    pub(crate) fn choices(&self, cursor: &Cursor) -> Vec<(CopyText, &str)> {
        let mut choices = Vec::new();
        match cursor.mode {
            HistoryPage::Right => {
                if let Some(other) = &self.other {
                    choices.push((
                        CopyText {
                            source: "right",
                            block: None,
                        },
                        other.text.as_str(),
                    ));
                }
            }
            HistoryPage::Left | HistoryPage::Diff
                if self.other.is_none() || cursor.mode == HistoryPage::Left =>
            {
                choices.push((
                    CopyText {
                        source: "left",
                        block: None,
                    },
                    self.snapshot.text.as_str(),
                ));
            }
            _ => {}
        }
        if cursor.mode == HistoryPage::Diff
            && let Some(i) = cursor.selected
        {
            let right = self
                .other
                .as_ref()
                .map(|v| v.text.as_str())
                .or_else(|| self.editor.as_ref().map(|v| v.as_ref()));
            if let Some((a, b)) = right.and_then(|r| self.diff.block_text(i, r)) {
                choices.push((
                    CopyText {
                        source: "left",
                        block: Some(i),
                    },
                    a,
                ));
                choices.push((
                    CopyText {
                        source: if self.other.is_some() {
                            "right"
                        } else {
                            "editor"
                        },
                        block: Some(i),
                    },
                    b,
                ));
            }
        }
        choices.retain(|(_, text)| !text.is_empty());
        choices
    }

    pub(crate) fn clipboard_target(
        &self,
        cursor: &Cursor,
        a: &Value,
    ) -> Result<CopyText, &'static str> {
        if a["overwriteClipboard"] != true
            || !a.as_object().is_some_and(|obj| {
                obj.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "token"
                            | "operation"
                            | "view"
                            | "path"
                            | "textSource"
                            | "block"
                            | "overwriteClipboard"
                    )
                })
            })
        {
            return Err("Confirm overwriteClipboard and use only the selected source");
        }
        self.choices(cursor)
            .into_iter()
            .map(|(t, _)| t)
            .find(|t| {
                a["textSource"] == t.source
                    && match t.block {
                        Some(i) => a["block"].as_u64() == Some(i as u64 + 1),
                        None => a.get("block").is_none(),
                    }
            })
            .ok_or("Refresh clipboardChoices")
    }

    pub(crate) fn copy_text(
        &self,
        cursor: &Cursor,
        target: CopyText,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        let (_, text) = self
            .choices(cursor)
            .into_iter()
            .find(|(t, _)| *t == target)
            .ok_or("Refresh clipboardChoices")?;
        if text.contains('\0') {
            return Err("Clipboard cannot preserve NUL characters");
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
        Ok(())
    }
}
