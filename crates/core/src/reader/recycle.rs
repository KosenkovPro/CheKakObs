use super::*;

pub struct RecycleNote {
    owner: VaultReader,
    path: String,
    revision: String,
    bytes: usize,
    key: [u64; 3],
    token: String,
}

fn available(v: &Vault, path: &str) -> Result<()> {
    if v.pending_composition()? {
        return Err("Сначала отмените прерванную компоновку".into());
    }
    if v.recovery_draft_exists(path)? {
        return Err("У заметки есть черновик. Сначала разберите его в приложении".into());
    }
    Ok(())
}

impl RecycleNote {
    pub fn preview(root: &Path, reader: &VaultReader, path: &str) -> Result<Self> {
        let BodyEditor(mut owner) = BodyEditor::open(root, reader)?;
        owner.select(path)?;
        owner.index.restricted_inputs = true;
        let v = &owner.index;
        available(v, path)?;
        let file = access::pinned_copy(&v.checked(path)?)?;
        let key = NoteLock::file_key(&file)?;
        let meta = file.metadata().map_err(err)?;
        if meta.permissions().readonly() {
            return Err("Заметка доступна только для чтения".into());
        }
        let raw = owner.read_raw(path)?;
        let revision = v.revision(path, raw.as_bytes());
        Vault::decode_note(path, &raw, revision.clone())?;
        let mut h = v.revision_hasher("ckobs-trash-v1");
        serde_json::to_writer(
            &mut h,
            &(path, &revision, key, meta.modified().map_err(err)?),
        )
        .map_err(err)?;
        owner.check()?;
        Ok(Self {
            owner,
            path: path.into(),
            revision,
            bytes: raw.len(),
            key,
            token: h.finalize().to_string(),
        })
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn commit(mut self, confirm: &str) -> Result<()> {
        if confirm != self.token {
            return Err("Подтверждение устарело. Повторите предпросмотр удаления".into());
        }
        let path = &self.path;
        self.owner.check()?;
        let mut v = std::mem::take(&mut self.owner.index);
        let lock = NoteLock::acquire(&v.checked(path)?)?;
        if lock.key()? != self.key {
            return Err("Файл заменён. Повторите предпросмотр".into());
        }
        available(&v, path)?;
        v.trash_claimed_guarded(path, &self.revision, lock, |current| {
            self.owner.check()?;
            available(current, path)
        })
    }
}
