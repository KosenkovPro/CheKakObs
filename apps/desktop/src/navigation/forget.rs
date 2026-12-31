use super::*;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Forget {
    Entry(usize),
    Direction,
}

impl Forget {
    pub(super) fn parse(a: &Value, index: usize) -> Result<Option<Self>, &'static str> {
        if a.get("forget").is_none() {
            if a.get("reviewed").is_some() {
                return Err("reviewed requires forget=direction");
            }
            return Ok(None);
        }
        if a.get("preview").is_some() {
            return Err("Cannot combine forget and preview");
        }
        match a["forget"].as_str() {
            Some("entry") if a.get("reviewed").is_none() => Ok(Some(Self::Entry(index))),
            Some("direction") if index == 0 && a["reviewed"] == true => Ok(Some(Self::Direction)),
            _ => Err("Use forget=entry, or forget=direction with index=0 and reviewed=true"),
        }
    }

    pub(crate) fn apply<T>(self, stack: &mut Vec<T>) -> chekakobs_mcp::Reply {
        let n = stack.len();
        if n == 0 {
            return Err("No navigation entries");
        }
        match self {
            Self::Entry(distance) => {
                let index = (n - 1)
                    .checked_sub(distance)
                    .ok_or("Invalid history index")?;
                stack.remove(index);
            }
            Self::Direction => stack.clear(),
        }
        Ok(
            json!({"moved":false,"positionRestored":null,"removed":n-stack.len(),"remaining":stack.len()}),
        )
    }
}

impl VisitMenu {
    pub(super) fn forget(
        &self,
        action: Forget,
        d: &mut Desk,
        cx: &mut Context<Desk>,
    ) -> chekakobs_mcp::Reply {
        if !self.current(d) {
            return Err("Navigation changed. Read desktop_navigation again.");
        }
        // Never activate an inactive group just to change its history.
        let stack = if self.pane == PaneTarget::Active {
            if self.back { &mut d.back } else { &mut d.ahead }
        } else {
            let pane = self.pane.pane_mut(d).ok_or("Group closed")?;
            if self.back {
                &mut pane.state.back
            } else {
                &mut pane.state.ahead
            }
        };
        let result = action.apply(stack)?;
        cx.notify();
        Ok(result)
    }
}

pub(crate) fn label(index: usize, point: &trail::Point<'_>, lang: vault::UiLanguage) -> String {
    let mut label = format!("{} · {}", index + 1, point.path);
    if point.linked.is_some() {
        label.push_str(" · ↗");
    }
    if let Some(byte) = point.offset() {
        label.push_str(&format!(" · {} {byte}", lang.text("байт", "byte")));
    }
    label
}

pub(crate) fn menu(
    menu: PopupMenu,
    back: bool,
    labels: Vec<String>,
    lang: vault::UiLanguage,
    w: &mut Window,
    cx: &mut Context<PopupMenu>,
    run: impl Fn(Forget, &mut App) + Clone + 'static,
) -> PopupMenu {
    if labels.is_empty() {
        return menu;
    }
    let clear = if back {
        lang.text("Очистить переходы назад", "Clear back history")
    } else {
        lang.text("Очистить переходы вперёд", "Clear forward history")
    };
    menu.separator().submenu(
        lang.text(
            "Удалить из истории переходов",
            "Remove from navigation history",
        ),
        w,
        cx,
        move |mut sub, _, _| {
            sub = sub
                .min_w(px(220.))
                .max_w(px(460.))
                .max_h(px(420.))
                .scrollable(true);
            let all = run.clone();
            sub = sub
                .item(
                    PopupMenuItem::new(format!("{clear} ({})", labels.len()))
                        .on_click(move |_, _, cx| all(Forget::Direction, cx)),
                )
                .separator();
            for (i, label) in labels.iter().enumerate() {
                let one = run.clone();
                sub = sub.item(
                    PopupMenuItem::new(label.clone())
                        .on_click(move |_, _, cx| one(Forget::Entry(i), cx)),
                );
            }
            sub
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remove_nearest_first_preserves_duplicates_and_requires_explicit_clear() {
        let mut stack = vec!["A", "B", "A", "C"];
        let reply = Forget::Entry(1).apply(&mut stack).unwrap();
        assert_eq!(reply["remaining"], 3);
        assert_eq!(stack, ["A", "B", "C"]);
        assert!(Forget::Entry(usize::MAX).apply(&mut stack).is_err());
        assert_eq!(stack, ["A", "B", "C"]);
        for args in [
            json!({"forget":"direction"}),
            json!({"forget":"direction","reviewed":false}),
            json!({"forget":"entry","preview":true}),
            json!({"reviewed":true}),
        ] {
            assert!(Forget::parse(&args, 0).is_err());
        }
        let clear = json!({"forget":"direction","reviewed":true});
        assert!(Forget::parse(&clear, 1).is_err());
        let reply = Forget::parse(&clear, 0)
            .unwrap()
            .unwrap()
            .apply(&mut stack)
            .unwrap();
        assert_eq!(reply["removed"], 3);
        assert!(stack.is_empty());
    }
}
