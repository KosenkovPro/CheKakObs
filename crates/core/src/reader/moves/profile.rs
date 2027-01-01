use super::*;

#[derive(Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveProfile {
    pub bookmarks: bool,
    pub journal: bool,
    pub destinations: bool,
    pub clip_rules: usize,
    pub last: bool,
    pub recent: bool,
    pub named: usize,
    pub warnings: Vec<String>,
}

// Only the summary leaves the core. Bind both versions of affected files to the token.
#[derive(Default, PartialEq, serde::Serialize)]
pub(super) struct ProfilePlan {
    pub info: MoveProfile,
    workspace: Option<(Workspace, Workspace)>,
    layouts: Option<(Layouts, Layouts)>,
}

impl ProfilePlan {
    pub fn new(v: &Vault, moves: &[(String, String)]) -> Self {
        let mut plan = Self::default();
        if moves.is_empty() {
            return plan;
        }
        let info = &mut plan.info;
        if let Ok(old) = v.workspace() {
            let mut next = old.clone();
            info.journal = next.journal.relocate_paths(moves);
            info.destinations = next.relocate_destinations(moves);
            for rule in next.clip_rules.values_mut() {
                if let Some(candidate) = rule.relocated(moves) {
                    *rule = candidate;
                    info.clip_rules += 1;
                }
            }
            match next.relocate_bookmark_paths(moves) {
                Ok(changed) => info.bookmarks = changed,
                Err(reason) => info
                    .warnings
                    .push(format!("Закладки не будут обновлены · {reason}")),
            }
            if old != next {
                plan.workspace = Some((old, next));
            }
        } else {
            info.warnings
                .push("Настройки и закладки недоступны и будут пропущены".into());
        }
        match v
            .layouts()
            .and_then(|old| Ok((old.relocated_paths(moves)?, old)))
        {
            Ok((Some(next), old)) => {
                info.named = next
                    .named
                    .iter()
                    .filter(|(k, l)| old.named.get(*k) != Some(*l))
                    .count();
                info.last = old.last != next.last;
                info.recent = old.recent != next.recent;
                plan.layouts = Some((old, next));
            }
            Ok((None, _)) => {}
            Err(_) => info.warnings.push(
                "Не удалось подготовить раскладки и недавние файлы. Они будут пропущены".into(),
            ),
        }
        plan
    }

    pub fn check(&self, v: &Vault, moves: &[(String, String)]) -> Result<()> {
        if self != &Self::new(v, moves) {
            return Err("Профиль изменился. Повторите предпросмотр".into());
        }
        Ok(())
    }

    // The file transaction has already succeeded. Never suggest repeating it.
    pub fn save(&self, v: &Vault, owner: &VaultReader) -> Vec<String> {
        let mut warnings = Vec::new();
        if let Some((old, proposed)) = &self.workspace {
            let mut next = proposed.clone();
            let skipped = next.restore_invalid_clip_moves(old, v);
            if skipped > 0 {
                warnings.push(format!(
                    "Проверьте правила веб-вырезок в настройках · Не обновлено {skipped}"
                ));
            }
            if &next != old
                && owner
                    .check()
                    .and_then(|_| v.save_workspace(old, &next))
                    .is_err()
            {
                warnings.push("Файлы перемещены. Проверьте пути настроек и закладок вручную, сохранить их не удалось".into());
            }
        }
        if let Some((old, next)) = &self.layouts
            && owner
                .check()
                .and_then(|_| v.save_layouts(old, next))
                .is_err()
        {
            warnings
                .push("Файлы перемещены. Обновить раскладки и недавние файлы не удалось".into());
        }
        warnings
    }
}
