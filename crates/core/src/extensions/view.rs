//! Native view schema. Event subscriptions have exactly one effect: updating
//! the activity and counter widgets in the open view. Buttons are explicit.
use super::{Action, Command, label};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    ActiveNote,
    ActiveViewChanged,
    LayoutChanged,
    DocumentChanged,
    SelectionChanged,
    SaveStateChanged,
    RevisionChanged,
    ConflictChanged,
    ModeChanged,
    ThemeChanged,
    AppearanceChanged,
    ModulesChanged,
    TabsChanged,
    VaultCreate,
    VaultModify,
    VaultRename,
    VaultDelete,
}

impl Event {
    pub fn watches_vault(self) -> bool {
        matches!(
            self,
            Self::VaultCreate | Self::VaultModify | Self::VaultRename | Self::VaultDelete
        )
    }
    pub fn title(self, l: crate::UiLanguage) -> &'static str {
        match self {
            Self::VaultCreate => l.text("Создание", "Created"),
            Self::VaultModify => l.text("Изменение файла", "File changed"),
            Self::VaultRename => l.text("Переименование", "Renamed"),
            Self::VaultDelete => l.text("Удаление", "Removed"),
            Self::ActiveViewChanged => l.text("Смена вкладки", "Active view changed"),
            Self::LayoutChanged => l.text("Изменение раскладки", "Layout changed"),
            Self::ActiveNote => l.text("Смена заметки", "Active note changed"),
            Self::DocumentChanged => l.text("Изменение текста", "Text changed"),
            Self::SelectionChanged => l.text("Изменение выделения", "Selection changed"),
            Self::SaveStateChanged => l.text("Состояние сохранения", "Save state changed"),
            Self::RevisionChanged => l.text("Новая ревизия", "Revision changed"),
            Self::ConflictChanged => l.text("Изменение конфликта", "Conflict changed"),
            Self::ModeChanged => l.text("Смена режима", "Mode changed"),
            Self::ThemeChanged => l.text("Смена темы", "Theme changed"),
            Self::AppearanceChanged => l.text("Изменение оформления", "Appearance changed"),
            Self::ModulesChanged => l.text("Изменение модулей", "Core modules changed"),
            Self::TabsChanged => {
                l.text("Изменение числа вкладок заметок", "Note tab count changed")
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum Widget {
    Text { text: String },
    Note {},
    ActiveView {},
    Workspace {},
    Appearance {},
    Modules {},
    Metrics {},
    Selection {},
    SaveState {},
    Counter { event: Event, label: String },
    Actions { commands: Vec<String> },
    Activity { events: Vec<Event> },
}

pub(super) fn validate(widgets: &[Widget], commands: &[Command]) -> crate::Result<()> {
    if !(1..=12).contains(&widgets.len()) {
        return Err("Панель должна содержать от 1 до 12 блоков".into());
    }
    let mut ids = BTreeSet::new();
    let mut activity = false;
    for widget in widgets {
        match widget {
            Widget::Text { text } if !label(text, 512) => {
                return Err("Проверьте текст блока панели".into());
            }
            Widget::Counter { label: title, .. } if !label(title, 120) => {
                return Err("Проверьте подпись счётчика событий".into());
            }
            Widget::Actions { commands: buttons } => {
                if buttons.is_empty()
                    || buttons.iter().any(|id| {
                        !ids.insert(id)
                            || !commands
                                .iter()
                                .any(|c| c.id == *id && !matches!(c.action, Action::View { .. }))
                    })
                    || ids.len() > 16
                {
                    return Err("Для панели нужны разные команды пакета без переходов в другие панели, до 16 кнопок".into());
                }
            }
            Widget::Activity { events } => {
                if activity
                    || events.is_empty()
                    || events.iter().collect::<BTreeSet<_>>().len() != events.len()
                {
                    return Err("Укажите один журнал и неповторяющиеся события".into());
                }
                activity = true;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn view_and_layout_signals_do_not_request_file_access() {
    let source = serde_json::json!([
        {"type":"activeView"},
        {"type":"workspace"},
        {"type":"appearance"},
        {"type":"modules"},
        {"type":"activity","events":["activeViewChanged","layoutChanged","modulesChanged","appearanceChanged"]},
        {"type":"counter","event":"activeViewChanged","label":"Switched"}
    ]);
    let widgets: Vec<Widget> = serde_json::from_value(source.clone()).unwrap();
    validate(&widgets, &[]).unwrap();
    assert_eq!(serde_json::to_value(widgets).unwrap(), source);
    assert!(!Event::ActiveViewChanged.watches_vault());
    assert!(!Event::LayoutChanged.watches_vault());
    assert!(!Event::ModulesChanged.watches_vault());
    assert!(serde_json::from_str::<Widget>(r#"{"type":"activeView","url":true}"#).is_err());
}
