use super::*;
use gpui_component::input::TextDecorationCollection;

pub(super) struct BracketLayer {
    layer: TextDecorationCollection,
    last: Option<(usize, usize, bool, u64)>,
}

impl BracketLayer {
    pub(super) fn new(editor: &Entity<EditorState>, cx: &mut App) -> Self {
        Self {
            layer: editor.update(cx, |field, cx| {
                field.create_decorations_collection(vec![], cx)
            }),
            last: None,
        }
    }

    pub(super) fn clear(&mut self, cx: &mut App) {
        if self.last.take().is_some() {
            self.layer.clear(cx);
        }
    }

    // The owner has checked the document identity or mirror contents.
    // A caret move within one line must not rebuild Markdown decorations.
    pub(super) fn refresh(
        &mut self,
        model: &Snapshot,
        editor: &Entity<EditorState>,
        light: bool,
        cx: &mut App,
    ) {
        let field = editor.read(cx);
        let pair = model
            .brackets
            .as_ref()
            .filter(|_| !field.is_composing() && !field.context_menu_capabilities().is_masked())
            .and_then(|index| index.at(field.cursor()));
        let Some((a, b)) = pair else {
            self.clear(cx);
            return;
        };
        let key = (a.min(b), a.max(b), light, colors::version());
        if self.last == Some(key) {
            return;
        }
        let accent = colors::color(
            light,
            "--text-accent",
            rgb(if light { 0x6841b8 } else { 0xb49bff }),
        );
        let style = HighlightStyle {
            background_color: Some(
                Rgba {
                    a: if light { 0.18 } else { 0.26 },
                    ..accent
                }
                .into(),
            ),
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(accent.into()),
                wavy: false,
            }),
            ..Default::default()
        };
        self.last = Some(key);
        self.layer.set(
            [key.0, key.1]
                .map(|i| TextDecoration::new(i..i + 1, style))
                .to_vec(),
            cx,
        );
    }
}

impl Index {
    pub(crate) fn bracket_status(
        &self,
        writer: &EditorState,
        view: &EditorState,
    ) -> (&'static str, Option<(usize, usize)>) {
        let model = self.0.borrow();
        let Some(s) = model.as_ref() else {
            return ("pending", None);
        };
        if writer.is_composing()
            || view.is_composing()
            || !ropes_are_instances(writer.text(), &s.source)
            || (!std::ptr::eq(writer, view) && writer.text() != view.text())
        {
            return ("pending", None);
        }
        let Some(index) = &s.brackets else {
            return ("unavailable", None);
        };
        ("ready", index.at(view.cursor()))
    }
}
