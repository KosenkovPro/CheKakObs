use super::*;
use vault::shortcut_import::KeyItem;

pub(crate) struct Problem {
    pub index: Option<usize>,
    pub input: String,
    pub reason: &'static str,
}

fn key(shortcut: &Shortcut) -> Result<String, &'static str> {
    let mut m = gpui::Modifiers::default();
    for modifier in &shortcut.modifiers {
        let flag = match modifier.as_str() {
            "Mod" => &mut m.control,
            "Ctrl" if !cfg!(target_os = "macos") => &mut m.control,
            "Alt" => &mut m.alt,
            "Shift" => &mut m.shift,
            _ => return Err("unsupportedModifier"),
        };
        if *flag {
            return Err("duplicateModifier");
        }
        *flag = true;
    }
    let raw = match shortcut.key.as_str() {
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        #[cfg(windows)]
        code if matches!(code.as_bytes(), [b'K', b'e', b'y', b'A'..=b'Z']) => &code[3..],
        #[cfg(windows)]
        code if code.starts_with("Digit")
            && code.len() == 6
            && code.as_bytes()[5].is_ascii_digit() =>
        {
            &code[5..]
        }
        #[cfg(windows)]
        symbol if symbol.len() == 1 => {
            if let Some(base) = keys::shifted_base(symbol.as_bytes()[0] as char) {
                m.shift = true;
                base
            } else {
                symbol
            }
        }
        other => other,
    };
    let chord = named_chord(raw, m)
        .filter(|s| parse_chord(s).is_some())
        .ok_or("unsupportedKey")?;
    if reserved(&chord) {
        return Err("reserved");
    }
    Ok(chord)
}

pub(super) fn decode(entry: Entry) -> (Vec<String>, Vec<Problem>) {
    let keys = match entry {
        Entry::Keys(keys) if keys.len() <= 16 => keys,
        other => {
            return (
                Vec::new(),
                vec![Problem {
                    index: None,
                    input: String::new(),
                    reason: if matches!(other, Entry::Keys(_)) {
                        "tooMany"
                    } else {
                        "invalidEntry"
                    },
                }],
            );
        }
    };
    let mut chords = Vec::new();
    let mut problems = Vec::new();
    for (index, item) in keys.into_iter().enumerate() {
        let KeyItem::Valid(shortcut) = item else {
            problems.push(Problem {
                index: Some(index),
                input: String::new(),
                reason: "invalidEntry",
            });
            continue;
        };
        match key(&shortcut) {
            Ok(chord) => {
                if !chords.contains(&chord) {
                    chords.push(chord);
                }
            }
            Err(reason) => {
                let raw = shortcut
                    .modifiers
                    .iter()
                    .chain([&shortcut.key])
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join("+");
                let mut input: String = raw
                    .chars()
                    .take(80)
                    .map(|c| {
                        if c.is_control()
                            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
                        {
                            '�'
                        } else {
                            c
                        }
                    })
                    .collect();
                if raw.chars().nth(80).is_some() {
                    input.push('…');
                }
                problems.push(Problem {
                    index: Some(index),
                    input,
                    reason,
                });
            }
        }
    }
    (chords, problems)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn shortcut(name: &str, mods: &[&str]) -> Shortcut {
        Shortcut {
            key: name.into(),
            modifiers: mods.iter().map(|m| m.to_string()).collect(),
        }
    }

    #[test]
    fn windows_import_uses_physical_keys_and_reports_the_whole_row() {
        for (raw, expected) in [
            ("KeyP", "Ctrl+P"),
            ("З", "Ctrl+P"),
            ("Digit8", "Ctrl+8"),
            ("?", "Ctrl+Shift+/"),
            ("+", "Ctrl+Shift+="),
        ] {
            assert_eq!(key(&shortcut(raw, &["Mod"])).unwrap(), expected);
        }
        assert_eq!(
            key(&shortcut("+", &["Mod", "Shift"])).unwrap(),
            "Ctrl+Shift+="
        );
        let entry = serde_json::from_str(
            r#"[
            {"key":"KeyP","modifiers":["Mod"]},
            {"key":"KeyC","modifiers":["Mod"]},
            {"key":"KeyZ","modifiers":["Ctrl","Mod"]},
            {"key":"Digit99","modifiers":["Alt"]},
            {"key":"KeyQ","modifiers":["Mod"],"extra":true}
        ]"#,
        )
        .unwrap();
        let (valid, errors) = decode(entry);
        assert_eq!(valid, ["Ctrl+P"]);
        assert_eq!(errors.len(), 4);
        assert_eq!(
            (errors[3].index, errors[3].reason),
            (Some(4), "invalidEntry")
        );
        assert_eq!((errors[0].index, errors[0].reason), (Some(1), "reserved"));
        assert_eq!(errors[1].reason, "duplicateModifier");
        assert_eq!(errors[2].reason, "unsupportedKey");
    }
}
