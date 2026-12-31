//! Literal references only. Never evaluate formulas when composing notes.
use super::{Definition, Result, Value, Vault, expr, rename};
use std::collections::BTreeSet;

type References = BTreeSet<(String, String)>;

fn expression(src: &str, place: &str, out: &mut Review) -> Result<()> {
    let tokens = expr::Parser::tokens(src)?;
    let mut dynamic = false;
    for (i, &token) in tokens.iter().enumerate() {
        if matches!(token, "link" | "file" | "hasLink" | "linksTo" | "image")
            && tokens.get(i + 1) == Some(&"(")
        {
            let arg = &tokens[i + 2..];
            let literal = matches!(arg, [s, ","|")",..] if s.starts_with(['\'','"']));
            // A nested link() is checked when the loop reaches its own token.
            if !literal
                && !matches!(
                    arg,
                    ["link", "(", ..] | ["file", ")", ..] | ["this", ".", "file", ")", ..]
                )
            {
                dynamic = true;
            }
        }
        if token == "inFolder"
            && tokens.get(i + 1) == Some(&"(")
            && !matches!(&tokens[i+2..], [s, ")", ..] if s.starts_with(['\'', '"']))
        {
            dynamic = true;
        }
        if !token.starts_with(['\'', '"']) {
            continue;
        }
        let text = expr::string(token)?;
        let before = &tokens[..i];
        let after = &tokens[i + 1..];
        if (before.ends_with(&["inFolder", "("]) && after.starts_with(&[")"]))
            || matches!(before, [.., "file", ".", "folder", "==" | "!="])
            || matches!(after, ["==" | "!=", "file", ".", "folder", ..])
        {
            out.folders.insert((place.into(), text.clone()));
        }
        let property = |s: &str| matches!(s, "path" | "name" | "basename");
        let argument = matches!(
            before,
            [.., "hasLink" | "linksTo" | "link" | "file" | "image", "("]
                | [.., "links", ".", "contains", "("]
        ) && matches!(after, ["," | ")", ..]);
        let direct = argument
            || matches!(before,[..,"file",".",key,"=="|"!="] if property(key))
            || matches!(after,["=="|"!=","file",".",key,..] if property(key));
        if direct && !text.starts_with("[[") {
            out.references.insert((place.into(), text.clone()));
        }
        for (_, _, raw) in crate::graph::visible_links(&text, &text) {
            out.references
                .insert((place.into(), crate::references::address(raw).into()));
        }
    }
    if dynamic {
        return Err("Адрес вычисляется при выполнении запроса".into());
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Review {
    pub references: References,
    pub folders: References,
    pub incomplete: BTreeSet<String>,
}

impl Review {
    fn filter(&mut self, v: &Value, place: &str, depth: usize) {
        if depth <= 20 {
            match v {
                Value::Null => return,
                Value::String(s) => {
                    if expression(s, place, self).is_ok() {
                        return;
                    }
                }
                Value::Array(values) => {
                    for value in values {
                        self.filter(value, place, depth + 1);
                    }
                    return;
                }
                Value::Object(map) => {
                    for value in map.values() {
                        self.filter(value, place, depth + 1);
                    }
                    return;
                }
                _ => (),
            }
        }
        self.incomplete.insert(place.to_string());
    }
}

impl Vault {
    pub(crate) fn base_references(&self, path: &str) -> Result<Review> {
        let source = self.read_definition(path)?;
        Self::base_references_in(&source)
    }

    pub(crate) fn base_references_in(source: &str) -> Result<Review> {
        if source.len() > 1_048_576 {
            return Err("Описание базы больше 1 МиБ".into());
        }
        let def: Definition = rename::parse(source.trim_start_matches('\u{feff}'))?;
        let mut out = Review::default();
        out.filter(&def.filters, "Общий фильтр", 0);
        for (name, value) in def.formulas {
            let place = format!("Формула «{}»", name.chars().take(80).collect::<String>());
            if !value
                .as_str()
                .is_some_and(|s| expression(s, &place, &mut out).is_ok())
            {
                out.incomplete.insert(place);
            }
        }
        for (name, value) in def.summaries {
            let place = format!("Сводка «{}»", name.chars().take(80).collect::<String>());
            if !value
                .as_str()
                .is_some_and(|s| expression(s, &place, &mut out).is_ok())
            {
                out.incomplete.insert(place);
            }
        }
        for (index, view) in def.views.iter().enumerate() {
            let name = view["name"].as_str().unwrap_or("Без названия");
            let place = format!(
                "Фильтр {} «{}»",
                index + 1,
                name.chars().take(80).collect::<String>()
            );
            out.filter(&view["filters"], &place, 0);
        }
        Ok(out)
    }
}
