use super::*;
use gpui_component::{
    button::{Button, ButtonVariants},
    menu::DropdownMenu,
};
use std::path::PathBuf;

impl Desk {
    pub(super) fn switch_vault(
        &mut self,
        recent: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(path) = &recent {
            if self.v.is_current_vault(path) {
                return;
            }
            match self.v.recent_vaults() {
                Ok(paths) if paths.contains(path) => (),
                Ok(_) => {
                    self.status = "Список хранилищ изменился. Откройте меню заново".into();
                    return;
                }
                Err(e) => {
                    self.status = e;
                    return;
                }
            }
        }
        if !self.save_session(w, cx) {
            return;
        }
        let from_menu = recent.is_some();
        let Some(path) = recent.or_else(|| {
            rfd::FileDialog::new()
                .set_title("Открыть папку как хранилище")
                .pick_folder()
        }) else {
            return;
        };
        if from_menu && !path.canonicalize().is_ok_and(|p| p == path) {
            self.status = "Папка недоступна или путь изменился. Выберите папку заново".into();
            return;
        }
        match Vault::open(&path) {
            Ok(v) if from_menu && !v.is_current_vault(&path) => {
                self.status = "Путь изменился во время открытия".into();
            }
            Ok(v) => {
                let remembered = v.remember_vault();
                self.enter_vault(v, w, cx);
                if let Err(e) = remembered {
                    self.status = format!("Хранилище открыто. Не удалось обновить список · {e}");
                }
            }
            Err(e) => self.status = e,
        }
    }

    pub(super) fn vault_menu(&self, cx: &Context<Self>) -> impl IntoElement {
        let desk = cx.weak_entity();
        Button::new("vault-switcher")
            .ghost()
            .w(px(26.))
            .label("⌄")
            .accessibility_label("Переключить хранилище")
            .tooltip("Недавние хранилища")
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, cx| {
                let Some(owner) = desk.upgrade() else {
                    return menu;
                };
                let s = owner.read(cx);
                let vault = Arc::downgrade(&s.v);
                let action = |title: String, cmd: Cmd| {
                    let desk = desk.clone();
                    let vault = vault.clone();
                    PopupMenuItem::new(title).on_click(move |_, w, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            if vault.ptr_eq(&Arc::downgrade(&s.v)) {
                                s.action(cmd.clone(), w, cx)
                            }
                        });
                    })
                };
                let mut menu =
                    menu.item(action("Открыть папку как хранилище…".into(), Cmd::Folder));
                let paths = match s.v.recent_vaults() {
                    Ok(paths) => paths,
                    Err(e) => return menu.label(e),
                };
                if paths.is_empty() {
                    return menu.label("Нет недавних хранилищ");
                }
                menu = menu
                    .item(PopupMenuItem::separator())
                    .label("Недавние хранилища");
                for path in &paths {
                    let display = path.to_string_lossy();
                    let label = display.strip_prefix(r"\\?\").unwrap_or(&display);
                    let active = s.v.is_current_vault(path);
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let title = if label.chars().count() > 56 {
                        let tail = label
                            .chars()
                            .rev()
                            .take(35)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<String>();
                        format!("{name} · …{tail}")
                    } else {
                        label.to_string()
                    };
                    menu = menu.item(
                        action(title, Cmd::RecentVault(path.clone()))
                            .accessibility_label(label.to_string())
                            .checked(active)
                            .disabled(active),
                    );
                }
                let desk = desk.clone();
                menu.item(PopupMenuItem::separator()).item(
                    PopupMenuItem::new("Очистить список недавних").on_click(move |_, _, cx| {
                        let _ = desk.update(cx, |s, cx| {
                            if !vault.ptr_eq(&Arc::downgrade(&s.v)) {
                                return;
                            }
                            s.status = match s.v.clear_recent_vaults(&paths) {
                                Ok(()) => "Список недавних хранилищ очищен".into(),
                                Err(e) => e,
                            };
                            cx.notify();
                        });
                    }),
                )
            })
    }
}
