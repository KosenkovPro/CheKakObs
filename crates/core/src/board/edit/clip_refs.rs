//! Clipboards contain paths, not copies of linked files. Compare the
//! destination vault's objects with those inspected for this exact review.
use super::*;
use std::collections::{BTreeMap, btree_map::Entry};

#[derive(PartialEq, Eq)]
struct Reference {
    key: [u64; 3],
    stamp: crate::index::Stamp,
}

impl Vault {
    pub(super) fn pin_canvas_input(&self, name: &str) -> Result<fs::File> {
        let path = self.canonical_file(name)?;
        let file = crate::access::pin_reference(&path)?;
        if self.restricted_inputs && !crate::reader::unique(&file) {
            return Err("Не подтверждён файл карточки".into());
        }
        Ok(file)
    }
}

impl Reference {
    fn open(v: &Vault, name: &str) -> Result<(Self, fs::File)> {
        let file = v.pin_canvas_input(name)?;
        let key = crate::NoteLock::file_key(&file)?;
        let stamp = crate::index::Stamp::new(file.metadata().map_err(err)?)
            .ok_or("Недоступно время изменения файла")?;
        Ok((Self { key, stamp }, file))
    }
}

#[derive(Default)]
pub(super) struct References(BTreeMap<String, Reference>, Option<String>);

impl References {
    pub(super) fn remember(&mut self, v: &Vault, name: &str) -> Result<()> {
        if let Entry::Vacant(slot) = self.0.entry(name.to_owned()) {
            slot.insert(Reference::open(v, name)?.0);
        }
        Ok(())
    }

    // Compute once per preview. Draft snapshots must also distinguish a new
    // preview with identical JSON after a referenced file was replaced.
    pub(super) fn seal(mut self) -> Self {
        if !self.0.is_empty() {
            let mut h = blake3::Hasher::new();
            for (name, r) in &self.0 {
                h.update(name.as_bytes()).update(&[0]);
                for part in r.key {
                    h.update(&part.to_le_bytes());
                }
                h.update(&r.stamp.size.to_le_bytes());
                h.update(format!("{:?}/{:?}", r.stamp.created, r.stamp.modified).as_bytes())
                    .update(&[0]);
            }
            self.1 = Some(h.finalize().to_hex().to_string());
        }
        self
    }

    pub(super) fn hold(&self, v: &Vault) -> Result<Vec<fs::File>> {
        self.0
            .iter()
            .map(|(name, expected)| {
                let (current, file) = Reference::open(v, name)
                    .map_err(|_| format!("Файл холста недоступен. Повторите просмотр · {name}"))?;
                if &current != expected {
                    return Err(format!(
                        "Файл холста изменился. Повторите просмотр · {name}"
                    ));
                }
                Ok(file)
            })
            .collect()
    }
}

impl CardPlan {
    pub fn clipboard_revision(&self) -> Option<&str> {
        self.clip_refs.1.as_deref()
    }

    pub fn clipboard_reference_count(&self) -> usize {
        self.clip_refs.0.len()
    }
}

impl Vault {
    /// Fail before the system clipboard is replaced. The commit checks the
    /// revision and pins the same references again after the clipboard round trip.
    pub fn check_canvas_cut(&self, plan: &CardPlan) -> Result<()> {
        if plan.cut.is_none() {
            return Err("Нет фрагмента для вырезания".into());
        }
        self.read_canvas_revision(&plan.path, &plan.rev)?;
        plan.clip_refs.hold(self).map(drop)
    }
}
