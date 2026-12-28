//! A journal snapshot, not an assertion about current disk contents.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UndoState {
    Complete,
    Interrupted,
    Undone,
}

pub struct UndoFile {
    pub path: String,
    pub published: Option<String>,
    pub original: Option<String>,
}

pub struct UndoPlan {
    pub revision: String,
    pub state: UndoState,
    pub source: String,
    pub destination: String,
    pub skipped_links: bool,
    /// From the published name back to the original name.
    pub moves: Vec<(String, String)>,
    pub files: Vec<UndoFile>,
    pub warnings: Vec<String>,
    pub details: Vec<String>,
}

impl UndoPlan {
    pub fn change(&self, index: usize) -> Option<(&str, Option<&str>, Option<&str>)> {
        let f = self.files.get(index)?;
        Some((&f.path, f.published.as_deref(), f.original.as_deref()))
    }
}
