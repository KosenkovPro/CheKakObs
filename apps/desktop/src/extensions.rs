use super::*;
use vault::extensions::{Action, Command, Installed, Manifest, Package};

fn choose(title: &str) -> Option<std::path::PathBuf> {
    rfd::FileDialog::new()
        .set_title(title)
        .add_filter("JSON", &["json"])
        .pick_file()
}
pub(super) fn inspect() -> vault::Result<()> {
    let Some(path) = choose("Проверить manifest.json") else {
        return Ok(());
    };
    let m = Manifest::inspect(&path)?;
    let warnings = m.warnings().join("\n");
    rfd::MessageDialog::new().set_title("Манифест Obsidian").set_description(format!(
        "{} · {} ({})\nАвтор · {}\nМинимальная версия Obsidian · {}\n{}\n\n{}\n\nПроверены только метаданные. Исполнение JavaScript не поддерживается.",
        m.name,m.version,m.id,m.author,m.min_app_version,m.description,warnings
    )).show();
    Ok(())
}
pub(super) fn import(p: &mut vault::Workspace) -> vault::Result<()> {
    let Some(path) = choose("Пакет команд CheKakObs") else {
        return Ok(());
    };
    let package = Package::load(&path)?;
    p.extensions.push(Installed {
        enabled: false,
        package,
    });
    vault::extensions::validate(&p.extensions)
}
pub(super) fn change(p: &mut vault::Workspace, key: [u8; 32], remove: bool) -> vault::Result<()> {
    let i = p
        .extensions
        .iter()
        .position(|e| e.key() == key)
        .ok_or("Список пакетов изменился")?;
    if remove {
        if rfd::MessageDialog::new()
            .set_title("Сторонние расширения")
            .set_description(format!(
                "Удалить «{}» из настроек этого хранилища?",
                p.extensions[i].package.name
            ))
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show()
            == rfd::MessageDialogResult::Ok
        {
            p.extensions.remove(i);
        }
    } else {
        p.extensions[i].enabled = !p.extensions[i].enabled;
    }
    Ok(())
}
impl Desk {
    pub(super) fn extension_action(&self, id: &str, command: &Command) -> Option<Cmd> {
        let entry = self
            .workspace
            .extensions
            .iter()
            .find(|e| e.enabled && e.package.id == id)?;
        if !entry.package.commands.contains(command) {
            return None;
        }
        let action = match &command.action {
            Action::Search { query } => Cmd::VisitMark(vault::Bookmark::Search {
                term: query.clone(),
                case_sensitive: false,
            }),
            Action::Open { path } if self.v.contains_note(path) => Cmd::Open(path.clone()),
            Action::Open { .. } => return None,
            Action::Tags {} => Cmd::Tags,
            _ if self.tabs.get(self.active).is_none() => return None,
            Action::Outline {} => Cmd::Outline,
            Action::Backlinks {} => Cmd::Backlinks,
            Action::Outgoing {} => Cmd::Outgoing,
            Action::Properties {} => Cmd::Properties,
            Action::LocalGraph {} => Cmd::Graph(true),
        };
        if matches!(action, Cmd::VisitMark(_)) {
            self.workspace.search_enabled.then_some(action)
        } else {
            self.enabled(&action).then_some(action)
        }
    }
}
