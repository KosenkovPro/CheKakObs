use super::*;

impl Picker {
    pub(crate) fn can_pick_creation_folder(&self) -> bool {
        self.parent_folder.is_none()
            && self.graph_plan.is_none()
            && matches!(
                self.mode,
                Mode::NewFolder | Mode::NewNote | Mode::NewCanvas | Mode::Base { .. }
            )
    }

    pub(crate) fn choosing_creation_folder(&self) -> bool {
        self.creation_origin.is_some()
    }

    pub(crate) fn creation_folder_value(&self, folder: &str, cx: &App) -> Option<String> {
        let original = self.creation_origin.as_ref()?;
        let value = original.input.read(cx).value().trim().replace('\\', "/");
        let leaf = value.rsplit('/').next().unwrap_or_default();
        let prefix =
            if folder.is_empty() && matches!(original.mode, Mode::NewNote | Mode::NewCanvas) {
                "./"
            } else {
                folder
            };
        Some(format!("{prefix}{leaf}"))
    }
}

impl Desk {
    pub(super) fn creation_folder_button(
        &self,
        p: &Picker,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let id = p.input.entity_id();
        let label = self
            .appearance
            .language
            .text("Выбрать папку", "Choose folder");
        let button = div()
            .id("creation-folder")
            .text_xs()
            .text_color(self.accent())
            .rounded_md()
            .px_2()
            .py_1()
            .child(format!("{label}  F4"));
        if p.input.read(cx).is_composing() {
            return button.opacity(0.5);
        }
        button
            .role(Role::Button)
            .aria_label(label)
            .cursor_pointer()
            .hover(|r| r.bg(rgba(0x98989a33)))
            .on_mouse_down(MouseButton::Left, |_, w, cx| {
                w.prevent_default();
                cx.stop_propagation();
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                cx.stop_propagation();
                if s.picker.as_ref().is_some_and(|p| p.input.entity_id() == id) {
                    let _ = s.pick_creation_folder(w, cx);
                }
            }))
    }

    pub(crate) fn pick_creation_folder(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.picker.as_ref().ok_or("Picker closed")?;
        if !p.can_pick_creation_folder() || p.input.read(cx).is_composing() || p.pending {
            return Err("Folder selection unavailable");
        }
        let input = p.input.clone();
        // Keep the original editor, selection and any Bases insertion target alive.
        let original = self.picker.take();
        self.start_picker(
            Mode::Destination {
                input,
                excluded: Default::default(),
            },
            w,
            cx,
        );
        let Some(p) = self.picker.as_mut() else {
            self.picker = original;
            return Err("Could not open folder selection");
        };
        p.creation_origin = original.map(Box::new);
        Ok(())
    }

    pub(crate) fn return_to_creation(
        &mut self,
        folder: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let p = self.picker.as_mut().ok_or("Picker closed")?;
        if let Some(folder) = folder
            && !folder.is_empty()
            && !self.v.all_folder_paths().contains(folder)
        {
            p.error = self
                .appearance
                .language
                .text(
                    "Папка недоступна. Выберите другую папку",
                    "Folder unavailable. Choose another folder",
                )
                .into();
            cx.notify();
            return Err("Folder unavailable. Refresh the folder search");
        }
        let next = folder.and_then(|folder| p.creation_folder_value(folder, cx));
        let mut original = p.creation_origin.take().ok_or("Creation dialog closed")?;
        let input = original.input.clone();
        original.tab_generation = original.tab_generation.wrapping_add(1);
        self.picker = Some(*original);
        if let Some(value) = next {
            if input.read(cx).value().as_ref() != value {
                input.update(cx, |field, cx| field.replace_all(value.clone(), w, cx));
            }
            self.filter_picker(value, 0, cx);
        }
        input.update(cx, |field, cx| field.focus(w, cx));
        cx.notify();
        Ok(())
    }
}
