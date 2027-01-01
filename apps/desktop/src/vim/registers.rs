//! Registers belong to the editor. Cloning a proposal shares the text, never
//! crosses tabs and never accesses the OS clipboard.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub(super) struct Registers {
    pub(super) values: Arc<BTreeMap<char, (Arc<str>, bool)>>,
    pub(super) selected: Option<char>,
    pub(super) awaiting: bool,
    pub(super) numbered_motion: bool,
}

impl Registers {
    pub(super) fn supported(name: char) -> bool {
        name.is_ascii_alphanumeric() || matches!(name, '"' | '_' | '-')
    }

    pub(super) fn clear_choice(&mut self) {
        self.selected = None;
        self.awaiting = false;
    }

    pub(super) fn read(&self) -> Option<&(Arc<str>, bool)> {
        self.values
            .get(&self.selected.unwrap_or('"').to_ascii_lowercase())
    }

    pub(super) fn save(&mut self, op: char, text: String, lines: bool) -> bool {
        if self.selected == Some('_') {
            return true;
        }
        let values = Arc::make_mut(&mut self.values);
        let large = lines || text.contains('\n');
        let raw: (Arc<str>, bool) = (text.into(), lines);
        let mut current = raw.clone();
        if let Some(name) = self.selected {
            let slot = if name == '"' {
                '0'
            } else {
                name.to_ascii_lowercase()
            };
            if name.is_ascii_uppercase()
                && let Some((old, rows)) = values.get(&slot)
            {
                let size = old
                    .len()
                    .saturating_add(raw.0.len())
                    .saturating_add(usize::from(*rows));
                if size > 16 * 1024 * 1024 {
                    return false;
                }
                let mut joined = String::with_capacity(size);
                joined.push_str(old);
                if *rows {
                    joined.push('\n');
                }
                joined.push_str(&raw.0);
                current = (joined.into(), lines || *rows);
            }
            values.insert(slot, current.clone());
        } else if op == 'y' {
            values.insert('0', raw.clone());
        } else if !large {
            values.insert('-', raw.clone());
        }
        if op != 'y' && (large || self.numbered_motion) {
            for number in (b'1'..b'9').rev() {
                let dest = char::from(number + 1);
                if let Some(previous) = values.remove(&char::from(number)) {
                    values.insert(dest, previous);
                } else {
                    values.remove(&dest);
                }
            }
            values.insert('1', raw);
        }
        values.insert('"', current);
        true
    }
}

impl State {
    pub(super) fn waiting(&self) -> bool {
        !self.pending.is_empty() || self.registers.awaiting || self.registers.selected.is_some()
    }

    pub(super) fn pending_label(&self) -> String {
        if self.registers.awaiting {
            format!("{}\"", self.pending)
        } else if let Some(name) = self.registers.selected {
            format!("\"{name}{}", self.pending)
        } else {
            self.pending.clone()
        }
    }

    pub(super) fn register_key(&mut self, key: char) -> bool {
        if self.registers.awaiting {
            self.registers.awaiting = false;
            if registers::Registers::supported(key) {
                self.registers.selected = Some(key);
            } else {
                self.pending.clear();
                self.registers.clear_choice();
            }
            return true;
        }
        if key == '"' && self.pending.bytes().all(|b| b.is_ascii_digit()) {
            self.registers.awaiting = true;
            return true;
        }
        false
    }
}
