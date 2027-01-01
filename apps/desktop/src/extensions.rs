use super::*;
mod view;
use vault::extensions::{Action, Command, Installed, Manifest, Package};
pub(super) use view::View;

fn choose(title: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("JSON", &["json"])
        .pick_file()
}
pub(super) fn inspect(lang: vault::UiLanguage) -> vault::Result<()> {
    let Some(path) = choose(lang.text("Проверить manifest.json", "Inspect manifest.json"))
    else {
        return Ok(());
    };
    let m = Manifest::inspect(&path)?;
    let warnings = m.warnings_for(lang).join("\n");
    rfd::MessageDialog::new()
        .set_title(lang.text("Манифест Obsidian", "Obsidian manifest"))
        .set_description(format!(
            "{} · {} ({})\n{} · {}\n{} · {}\n{}\n\n{}\n\n{}",
            m.name,
            m.version,
            m.id,
            lang.text("Автор", "Author"),
            m.author,
            lang.text("Минимальная версия Obsidian", "Minimum Obsidian version"),
            m.min_app_version,
            m.description,
            warnings,
            lang.text(
                "Проверены только метаданные. Исполнение JavaScript не поддерживается.",
                "Only metadata was inspected. JavaScript execution is unsupported."
            )
        ))
        .show();
    Ok(())
}
pub(super) fn import(p: &mut vault::Workspace, lang: vault::UiLanguage) -> vault::Result<()> {
    let Some(path) = choose(lang.text("Пакет команд CheKakObs", "CheKakObs command package"))
    else {
        return Ok(());
    };
    let package = Package::load(&path)?;
    p.extensions.push(Installed {
        enabled: false,
        package,
    });
    vault::extensions::validate(&p.extensions)
}
pub(super) fn change(
    p: &mut vault::Workspace,
    key: [u8; 32],
    remove: bool,
    lang: vault::UiLanguage,
) -> vault::Result<()> {
    let i = p
        .extensions
        .iter()
        .position(|e| e.key() == key)
        .ok_or(lang.text("Список пакетов изменился", "Package list changed"))?;
    if remove {
        if rfd::MessageDialog::new()
            .set_title(lang.text("Сторонние расширения", "Community plugins"))
            .set_description(format!(
                "{} «{}» {}",
                lang.text("Удалить", "Remove"),
                p.extensions[i].package.name,
                lang.text(
                    "из настроек этого хранилища вместе с сочетаниями клавиш и закреплениями команд?",
                    "from this vault’s settings along with its shortcuts and pinned commands?"
                )
            ))
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            == rfd::MessageDialogResult::Ok
        {
            remove_package(p, i);
        }
    } else {
        p.extensions[i].enabled = !p.extensions[i].enabled;
    }
    Ok(())
}
pub(crate) fn replace_package(
    p: &mut vault::Workspace,
    i: usize,
    package: Package,
) -> vault::Result<vault::extensions::PackageUpdate> {
    let old = &p.extensions.get(i).ok_or("Пакет недоступен")?.package;
    let diff = old.preview_update(&package)?;
    let clear = old
        .commands
        .iter()
        .filter(|cmd| diff.clears_binding(&cmd.id))
        .map(|cmd| command_id(&old.id, cmd))
        .collect::<Vec<_>>();
    for id in clear {
        clear_binding(p, &id);
    }
    p.extensions[i] = Installed {
        package,
        enabled: false,
    };
    Ok(diff)
}

pub(super) fn update(
    p: &mut vault::Workspace,
    key: [u8; 32],
    lang: vault::UiLanguage,
) -> vault::Result<()> {
    let i = p
        .extensions
        .iter()
        .position(|e| e.key() == key)
        .ok_or(lang.text("Список пакетов изменился", "Package list changed"))?;
    let title = lang.text("Обновить пакет команд", "Update command package");
    let Some(path) = choose(title) else {
        return Ok(());
    };
    let package = Package::load(&path)?;
    let mut next = p.clone();
    let diff = replace_package(&mut next, i, package).map_err(|_| {
        lang.text(
            "Выберите более новую версию пакета с тем же ID",
            "Choose a newer version of the same package ID",
        )
    })?;
    let new = &next.extensions[i].package;
    let reset = diff
        .removed
        .iter()
        .chain(&diff.changed_actions)
        .map(String::as_str)
        .collect::<Vec<_>>();
    let mut message = format!(
        "{} · {}\n{} → {}\n{} → {}\n\n{} {} · {} {} · {} {} · {} {}",
        new.id,
        new.name,
        diff.previous_version,
        new.version,
        diff.previous_author,
        new.author,
        lang.text("Добавлено", "Added"),
        diff.added.len(),
        lang.text("Переименовано", "Renamed"),
        diff.renamed.len(),
        lang.text("Изменены действия", "Actions changed"),
        diff.changed_actions.len(),
        lang.text("Удалено", "Removed"),
        diff.removed.len()
    );
    if !reset.is_empty() {
        message.push_str(&format!(
            "\n\n{}\n{}",
            lang.text(
                "Сочетания, закрепления и история будут сброшены для команд",
                "Shortcuts, pins and recent entries will be cleared for these commands",
            ),
            reset.join(", ")
        ));
    }
    message.push_str(lang.text(
        "\n\nПосле обновления пакет будет выключен. Проверьте действия перед включением.",
        "\n\nThe updated package will be disabled. Review its actions before enabling it.",
    ));
    if rfd::MessageDialog::new()
        .set_title(title)
        .set_description(message)
        .set_buttons(rfd::MessageButtons::OkCancel)
        .show()
        == rfd::MessageDialogResult::Ok
    {
        *p = next;
    }
    Ok(())
}

fn clear_binding(p: &mut vault::Workspace, id: &str) {
    p.hotkeys.remove(id);
    p.pinned_commands.retain(|v| v != id);
    p.recent_commands.retain(|v| v != id);
}

pub(crate) fn remove_package(p: &mut vault::Workspace, i: usize) {
    let removed = p.extensions.remove(i);
    for command in &removed.package.commands {
        let id = command_id(&removed.package.id, command);
        clear_binding(p, &id);
    }
}

pub(crate) fn command_id(pack: &str, command: &Command) -> String {
    command.binding_id(pack)
}

pub(crate) fn command(p: &vault::Workspace, key: &str) -> Option<Cmd> {
    let (id, name) = key.strip_prefix("package:")?.split_once(':')?;
    let package = &p.extensions.iter().find(|e| e.package.id == id)?.package;
    let cmd = package.commands.iter().find(|c| c.id == name)?;
    Some(Cmd::Extension(id.to_owned(), Box::new(cmd.clone())))
}

impl Desk {
    pub(super) fn extension_action(&self, id: &str, command: &Command) -> Option<Cmd> {
        let action = self.package_builtin(id, command)?;
        if matches!(action, Cmd::PackageView(..)) {
            return (self.file_host.is_none()
                && self.graph_host.is_none()
                && self.review.is_none()
                && self.move_progress.is_none())
            .then_some(action);
        }
        let available = match action {
            Cmd::GoBack => self.active_web_history(true).unwrap_or_else(|| {
                !self.back.is_empty() || self.pdf_command_enabled("history-back")
            }),
            Cmd::GoForward => self.active_web_history(false).unwrap_or_else(|| {
                !self.ahead.is_empty() || self.pdf_command_enabled("history-forward")
            }),
            Cmd::Reopen => !self.closed.is_empty(),
            Cmd::Cycle(_) => {
                let tabs = self.file_row(self.group_tabs().len()).keys().len();
                tabs > 1
                    || tabs
                        + self
                            .graph_tabs()
                            .filter(|g| {
                                Arc::ptr_eq(&self.graph_owner(g), &self.main_links[0].group)
                            })
                            .take(2)
                            .count()
                        > 1
            }
            _ => true,
        };
        if !available {
            return None;
        }
        if matches!(action, Cmd::VisitMark(_)) {
            self.workspace.search_enabled.then_some(action)
        } else {
            if !matches!(
                action,
                Cmd::Open(_)
                    | Cmd::Tags
                    | Cmd::Quick
                    | Cmd::Bookmarks
                    | Cmd::DailyDate
                    | Cmd::Graph(false)
                    | Cmd::AllProperties
                    | Cmd::RandomNote
                    | Cmd::Layouts
                    | Cmd::FilesPane
                    | Cmd::FindTabs
                    | Cmd::RecentTabs
                    | Cmd::GoBack
                    | Cmd::GoForward
                    | Cmd::Cycle(_)
                    | Cmd::NewTab
                    | Cmd::Reopen
                    | Cmd::FindInNote(false)
                    | Cmd::Read
            ) && self.tabs.get(self.active).is_none()
            {
                return None;
            }
            self.enabled(&action).then_some(action)
        }
    }

    // Resolve only the installed definition. The target window checks availability.
    pub(crate) fn package_builtin(&self, id: &str, command: &Command) -> Option<Cmd> {
        let entry = self
            .workspace
            .extensions
            .iter()
            .find(|e| e.enabled && e.package.id == id)?;
        if !entry.package.commands.contains(command) {
            return None;
        }
        let action = match &command.action {
            Action::View { .. } => Cmd::PackageView(id.to_owned(), command.id.clone()),
            Action::Search { query } => Cmd::VisitMark(vault::Bookmark::Search {
                term: query.clone(),
                case_sensitive: false,
            }),
            Action::Open { path } if self.v.contains_note(path) => Cmd::Open(path.clone()),
            Action::Open { .. } => return None,
            Action::QuickSwitcher {} => Cmd::Quick,
            Action::Bookmarks {} => Cmd::Bookmarks,
            Action::Calendar {} => Cmd::DailyDate,
            Action::Footnotes {} => Cmd::Footnotes,
            Action::GlobalGraph {} => Cmd::Graph(false),
            Action::AllProperties {} => Cmd::AllProperties,
            Action::Tags {} => Cmd::Tags,
            Action::Templates {} => Cmd::Templates,
            Action::RandomNote {} => Cmd::RandomNote,
            Action::Slides {} => Cmd::Slides,
            Action::FileExplorer {} => Cmd::FilesPane,
            Action::FindTabs {} => Cmd::FindTabs,
            Action::RecentTabs {} => Cmd::RecentTabs,
            Action::FindInView {} => Cmd::FindInNote(false),
            Action::ToggleReading {} => Cmd::Read,
            Action::GoBack {} => Cmd::GoBack,
            Action::GoForward {} => Cmd::GoForward,
            Action::NextTab {} => Cmd::Cycle(true),
            Action::PreviousTab {} => Cmd::Cycle(false),
            Action::ReopenTab {} => Cmd::Reopen,
            Action::NewTab {} => Cmd::NewTab,
            Action::UnlinkedMentions {} => Cmd::Unlinked,
            Action::History {} => Cmd::History,
            Action::Workspaces {} => Cmd::Layouts,
            Action::Outline {} => Cmd::Outline,
            Action::Backlinks {} => Cmd::Backlinks,
            Action::Outgoing {} => Cmd::Outgoing,
            Action::Properties {} => Cmd::Properties,
            Action::LocalGraph {} => Cmd::Graph(true),
        };
        Some(action)
    }
}
