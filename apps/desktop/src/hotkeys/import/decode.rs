use super::*;
use vault::shortcut_import::KeyItem;

pub(crate) struct Problem {
    pub index: Option<usize>,
    /// Inclusive zero-based end for a whole over-limit list. Do not inflate
    /// a bounded import preview into thousands of identical diagnostics.
    pub last_index: Option<usize>,
    pub input: String,
    pub normalized: Option<String>,
    pub reason: &'static str,
}

fn key(shortcut: &Shortcut) -> Result<String, &'static str> {
    let mut m = gpui::Modifiers::default();
    for modifier in &shortcut.modifiers {
        let flag = match modifier.as_str() {
            "Mod" | "Ctrl" => &mut m.control,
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
        code if matches!(code.as_bytes(), [b'K', b'e', b'y', b'A'..=b'Z']) => &code[3..],
        code if code.starts_with("Digit")
            && code.len() == 6
            && code.as_bytes()[5].is_ascii_digit() =>
        {
            &code[5..]
        }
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
    // A macOS Mod binding means Command. Never silently change a system
    // Command shortcut into a physical Control assignment.
    if cfg!(target_os = "macos")
        && mac_control_only(&chord)
        && shortcut.modifiers.iter().any(|name| name == "Mod")
    {
        return Err("systemCommand");
    }
    Ok(chord)
}

fn input_label(shortcut: &Shortcut) -> String {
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
            if c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                '�'
            } else {
                c
            }
        })
        .collect();
    if raw.chars().nth(80).is_some() {
        input.push('…');
    }
    input
}

pub(super) fn decode(
    entry: Entry,
    indices: &mut BTreeMap<String, Vec<usize>>,
) -> (Vec<String>, Vec<Problem>) {
    let keys = match entry {
        Entry::Keys(keys) if keys.len() <= 16 => keys,
        other => {
            let last_index = match other {
                Entry::Keys(keys) => keys.len().checked_sub(1),
                Entry::Unsupported(_) => None,
            };
            return (
                Vec::new(),
                vec![Problem {
                    index: last_index.map(|_| 0),
                    last_index,
                    input: String::new(),
                    normalized: None,
                    reason: if last_index.is_some() {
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
                last_index: None,
                input: String::new(),
                normalized: None,
                reason: "invalidEntry",
            });
            continue;
        };
        match key(&shortcut) {
            Ok(chord) => {
                indices.entry(chord.clone()).or_default().push(index);
                if reserved(&chord) {
                    problems.push(Problem {
                        index: Some(index),
                        last_index: None,
                        input: input_label(&shortcut),
                        normalized: Some(chord),
                        reason: "reserved",
                    });
                } else if !chords.contains(&chord) {
                    chords.push(chord);
                }
            }
            Err(reason) => {
                let input = input_label(&shortcut);
                problems.push(Problem {
                    index: Some(index),
                    last_index: None,
                    input,
                    normalized: None,
                    reason,
                });
            }
        }
    }
    (chords, problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shortcut(name: &str, mods: &[&str]) -> Shortcut {
        Shortcut {
            key: name.into(),
            modifiers: mods.iter().map(|m| m.to_string()).collect(),
        }
    }

    #[test]
    fn oversized_import_reports_every_position_without_applying_a_prefix() {
        let keys = (0..17)
            .map(|_| KeyItem::Valid(shortcut("KeyP", &["Mod"])))
            .collect();
        let mut indices = BTreeMap::new();
        let (accepted, problems) = decode(Entry::Keys(keys), &mut indices);
        assert!(accepted.is_empty() && indices.is_empty());
        assert_eq!(problems.len(), 1);
        assert_eq!(
            (
                problems[0].index,
                problems[0].last_index,
                problems[0].reason
            ),
            (Some(0), Some(16), "tooMany")
        );
    }

    #[test]
    fn p3_system_commands_keep_physical_control_distinct() {
        for raw in ["Q", "H", "M", "Tab"] {
            let ctrl = key(&shortcut(raw, &["Ctrl"])).unwrap();
            let primary = key(&shortcut(raw, &["Mod"]));
            if cfg!(target_os = "macos") {
                assert_eq!(primary, Err("systemCommand"));
            } else {
                assert_eq!(primary, Ok(ctrl));
            }
        }
        assert_eq!(
            key(&shortcut("M", &["Mod", "Shift"])).unwrap(),
            "Ctrl+Shift+M"
        );
    }

    #[test]
    fn import_keeps_positions_for_equivalent_physical_keys() {
        let keys = ["KeyP", "З", "p"].map(|name| KeyItem::Valid(shortcut(name, &["Mod"])));
        let mut indices = BTreeMap::new();
        let (accepted, problems) = decode(Entry::Keys(keys.into()), &mut indices);
        assert!(problems.is_empty());
        assert_eq!(accepted, ["Ctrl+P"]);
        assert_eq!(indices["Ctrl+P"], [0, 1, 2]);
    }

    #[test]
    fn import_uses_physical_keys_and_reports_the_whole_row() {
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
        let mut indices = BTreeMap::new();
        let (valid, errors) = decode(entry, &mut indices);
        assert_eq!(indices["Ctrl+P"], [0]);
        assert_eq!(indices["Ctrl+C"], [1]);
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
