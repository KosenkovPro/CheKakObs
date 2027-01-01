use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scheme {
    System,
    Light,
    Dark,
}

impl Scheme {
    pub(crate) fn current(a: &vault::Appearance) -> Self {
        if a.system_theme {
            Self::System
        } else if a.light {
            Self::Light
        } else {
            Self::Dark
        }
    }
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
    pub(super) fn label(self, l: vault::UiLanguage) -> &'static str {
        match self {
            Self::System => l.text("Системная", "System"),
            Self::Light => l.text("Светлая", "Light"),
            Self::Dark => l.text("Тёмная", "Dark"),
        }
    }
    pub(super) fn set(self, a: &mut vault::Appearance) {
        a.system_theme = self == Self::System;
        a.light = self == Self::Light;
    }
}

pub(crate) fn resolve_theme(a: &mut vault::Appearance, appearance: WindowAppearance) {
    if a.system_theme {
        a.light = matches!(
            appearance,
            WindowAppearance::Light | WindowAppearance::VibrantLight
        );
    }
}

impl Desk {
    pub(crate) fn observe_theme(&mut self, appearance: WindowAppearance, cx: &mut Context<Self>) {
        let old = self.appearance.light;
        resolve_theme(&mut self.appearance, appearance);
        if old != self.appearance.light {
            crate::fonts::configure(&self.appearance);
            crate::reading::colors::configure(&self.appearance.theme_colors, self.appearance.light);
            self.appearance_revision = self.appearance_revision.wrapping_add(1);
            self.sync_child_appearance(cx);
            theme(self.appearance.light, cx);
            self.refresh_theme_editors(cx);
            cx.notify();
        }
    }

    // Detached files and graphs own a separate Desk. Propagate only visual
    // preferences so their independent editor and workspace state stay intact.
    pub(crate) fn sync_child_appearance(&self, cx: &mut Context<Self>) {
        for view in self
            .files_out
            .values()
            .map(|link| &link.view)
            .chain(self.graph_windows.values().map(|link| &link.view))
        {
            view.update(cx, |child, cx| {
                if child.appearance != self.appearance {
                    child.appearance.clone_from(&self.appearance);
                    child.appearance_revision = child.appearance_revision.wrapping_add(1);
                    child.refresh_theme_editors(cx);
                    cx.notify();
                }
            });
        }
    }

    pub(super) fn refresh_theme_editors(&self, cx: &mut Context<Self>) {
        for editor in self
            .tabs
            .iter()
            .chain(self.linked_sources.values())
            .map(|t| &t.e)
            .chain(self.split.iter().map(|p| &p.mirror))
            .chain(self.grid.branches.iter().map(|(_, p)| &p.mirror))
        {
            editor.update(cx, |_, cx| cx.notify());
        }
    }
}
