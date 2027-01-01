use serde_json::{Value, json};

pub(super) fn palette_changes(
    before: &crate::theme_colors::Colors,
    after: &crate::theme_colors::Colors,
) -> Vec<Value> {
    let mut items = Vec::new();
    for light in [true, false] {
        let mode = if light { "light" } else { "dark" };
        let mut compare = |key: &str, old: Option<String>, new: Option<String>| {
            if old != new {
                // Icon rules can contain entire SVG documents. Keep them out of terminal output.
                let label = |s: String| if s.contains('<') { "SVG".to_owned() } else { s };
                items.push(json!({"mode":mode,"variable":key,"before":old.map(label),"after":new.map(label)}));
            }
        };
        for key in crate::theme_colors::FONT_KEYS {
            compare(key, before.font_css(light, key), after.font_css(light, key));
        }
        for key in crate::theme_colors::TASK_KEYS {
            compare(
                key,
                before.tasks(light).css(key),
                after.tasks(light).css(key),
            );
        }
        for key in before.callout_style_keys(after) {
            compare(
                key,
                before.callout_styles(light).css(key),
                after.callout_styles(light).css(key),
            );
        }
        let hex = |c: u32| format!("#{c:08x}");
        for key in before.review_keys(after) {
            compare(
                key,
                before.get(light, key).map(hex),
                after.get(light, key).map(hex),
            );
        }
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snippet_preview_separates_modes_and_omits_unchanged_values() {
        let mut old = crate::theme_colors::Colors::default();
        old.light.insert("--text-normal".into(), 0x112233ff);
        old.dark.insert("--text-normal".into(), 0x445566ff);
        let mut new = old.clone();
        new.light.remove("--text-normal");
        assert_eq!(
            palette_changes(&old, &new),
            vec![
                json!({"mode":"light","variable":"--text-normal","before":"#112233ff","after":null})
            ]
        );
    }
}
