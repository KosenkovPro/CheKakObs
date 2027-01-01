//! Ephemeral lookup keys for already open vaults.
//! Only a user-selected root can trigger filesystem access here.
use super::{Action, Request, Vault};
use std::path::Path;

fn key(kind: u8, raw: &[u8]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"CheKakObs-launch-1");
    h.update(&[kind]);
    h.update(raw);
    *h.finalize().as_bytes()
}
#[cfg(unix)]
fn absolute(input: &str) -> String {
    input.to_owned()
}
#[cfg(windows)]
fn absolute(input: &str) -> String {
    let path = input.replace('\\', "/");
    let path = path.strip_prefix("//?/").unwrap_or(&path);
    let path = if path.starts_with('/') && path.as_bytes().get(2..4) == Some(b":/") {
        &path[1..]
    } else {
        path
    };
    path.to_ascii_lowercase()
}
impl Request {
    pub fn window_keys(&self, folder: Option<&Path>) -> Result<Vec<[u8; 32]>, String> {
        if let Some(folder) = folder {
            let root = Vault::canonical_vault_root(folder)?;
            return Ok(vec![key(1, root.as_os_str().as_encoded_bytes())]);
        }
        // An unqualified Hook query can target a single already open vault.
        if self.vault.is_none() && matches!(self.action, Action::Hook(_)) {
            return Ok(vec![key(4, b"hook")]);
        }
        if let Action::Documents(files) = &self.action {
            let Some((first, rest)) = files.split_first() else {
                return Ok(Vec::new());
            };
            let mut common = Self::document(first)?.window_keys(None)?;
            for file in rest {
                let keys = Self::document(file)?.window_keys(None)?;
                let shared = common.iter().zip(&keys).take_while(|(a, b)| a == b).count();
                common.truncate(shared);
                if common.is_empty() {
                    break;
                }
            }
            return Ok(common);
        }
        let doc = match &self.action {
            Action::Open {
                file,
                absolute: true,
                ..
            } => Some(file),
            Action::New(c) if c.absolute => Some(&c.target),
            _ => None,
        };
        if let Some(doc) = doc {
            let path = absolute(doc);
            #[cfg(windows)]
            let components = path
                .get(3..)
                .filter(|_| path.as_bytes().get(1..3) == Some(b":/"));
            #[cfg(unix)]
            let components = path.strip_prefix('/');
            if components.is_none_or(|s| s.split('/').any(|p| matches!(p, "" | "." | ".."))) {
                return Ok(Vec::new());
            }
            let mut keys = Vec::new();
            for (at, _) in path.match_indices('/').skip(1) {
                if keys.len() >= 256 {
                    return Ok(Vec::new());
                }
                keys.push(key(2, &path.as_bytes()[..at]));
            }
            return Ok(keys);
        }
        Ok(self
            .vault
            .iter()
            .map(|name| key(3, name.as_bytes()))
            .collect())
    }
}
impl Vault {
    /// Opaque identifier for the existing local desktop relay. Only resolve
    /// replies against the local recent list, never a path sent over IPC.
    pub fn desktop_root_key(&self) -> Option<[u8; 32]> {
        self.name()
            .map(|_| key(1, self.root.as_os_str().as_encoded_bytes()))
    }

    pub fn recent_root_for_key(&self, candidate: &[u8; 32]) -> Result<std::path::PathBuf, String> {
        let mut matches = self
            .recent_vaults()?
            .into_iter()
            .filter(|p| key(1, p.as_os_str().as_encoded_bytes()) == *candidate);
        let path = matches
            .next()
            .ok_or("Активное хранилище вне недавних. Укажите --vault")?;
        if matches.next().is_some() {
            return Err("Повтор хранилища в недавних. Укажите --vault".into());
        }
        Ok(path)
    }

    pub fn matches_root_key(&self, candidate: &[u8; 32]) -> bool {
        !self.root.as_os_str().is_empty()
            && key(1, self.root.as_os_str().as_encoded_bytes()) == *candidate
    }

    pub fn matches_window_keys(&self, keys: &[[u8; 32]]) -> bool {
        self.window_key_index(keys).is_some()
    }

    /// Absolute document keys run from the outermost ancestor to the parent.
    /// Named, explicit and Hook requests each carry just one key.
    pub fn window_key_index(&self, keys: &[[u8; 32]]) -> Option<usize> {
        self.window_key_index_with_id(keys, "")
    }

    pub fn window_key_index_with_id(&self, keys: &[[u8; 32]], id: &str) -> Option<usize> {
        let name = self.name()?;
        let alias =
            (!id.is_empty() && super::check_vault_id(id).is_ok()).then(|| key(3, id.as_bytes()));
        let root = key(1, self.root.as_os_str().as_encoded_bytes());
        let path = self.root.to_str().map(|s| key(2, absolute(s).as_bytes()));
        let named = key(3, name.as_bytes());
        let hook = key(4, b"hook");
        keys.iter().rposition(|k| {
            *k == root || Some(*k) == path || *k == named || Some(*k) == alias || *k == hook
        })
    }
}

#[test]
fn selection_only_matches_a_vault_containing_every_document() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let child = root.join("child");
    std::fs::create_dir(&child).unwrap();
    let parent = Vault::open(root).unwrap();
    let nested = Vault::open(&child).unwrap();
    let files = [child.join("a.md"), root.join("b.pdf")].map(|p| p.to_str().unwrap().to_owned());
    let within = [
        files[0].clone(),
        child.join("b.pdf").to_str().unwrap().to_owned(),
    ];
    let shared = Request::documents(&within)
        .unwrap()
        .window_keys(None)
        .unwrap();
    let outer = parent.window_key_index(&shared).unwrap();
    let inner = nested.window_key_index(&shared).unwrap();
    assert!(inner > outer);
    assert_eq!(inner + 1, shared.len());
    let request = Request::documents(&files).unwrap();
    let keys = request.window_keys(None).unwrap();
    assert!(parent.matches_window_keys(&keys));
    assert!(!nested.matches_window_keys(&keys));
    let selected = crate::VaultFolder::select(&child).unwrap();
    assert!(request.check_selected_folder(&selected).is_err());
}

#[test]
fn migrated_id_requires_an_explicit_local_binding() {
    let dir = tempfile::tempdir().unwrap();
    let v = Vault::open(dir.path()).unwrap();
    let name = v.name().unwrap();
    let id = "abcd12340000aa99";
    let req = Request::uri(&format!("obsidian://open?vault={id}&file=Note")).unwrap();
    let keys = req.window_keys(None).unwrap();
    assert!(req.check_name(Some(&name)).is_err());
    assert!(req.check_vault(None, id).is_err());
    assert!(req.check_vault(Some(&name), id).is_ok());
    assert_eq!(v.window_key_index_with_id(&keys, id), Some(0));
    assert!(!v.matches_window_keys(&keys));
    let other = "abcd12340000aa98";
    assert!(req.check_vault(Some(&name), other).is_err());
    assert_eq!(v.window_key_index_with_id(&keys, other), None);
    assert!(super::check_vault_id("abcd12340000aa9g").is_err());
    assert!(super::check_vault_id("abc").is_err());
    assert!(super::check_vault_id("").is_ok());
    let by_name = Request {
        vault: Some(name.clone()),
        action: Action::Vault,
    };
    assert!(by_name.check_vault(Some(&name), id).is_ok());
    assert_eq!(
        v.window_key_index_with_id(&by_name.window_keys(None).unwrap(), id),
        Some(0)
    );
}

#[test]
fn active_document_requires_the_exact_root_instead_of_a_vault_alias() {
    let dir = tempfile::tempdir().unwrap();
    let child = dir.path().join("Child");
    std::fs::create_dir(&child).unwrap();
    let vault = Vault::open(&child).unwrap();
    let request = Request::cli(&["open".into()]).unwrap();
    let root = request.window_keys(Some(&child)).unwrap()[0];
    assert!(vault.matches_root_key(&root));
    assert!(!vault.matches_root_key(&request.window_keys(Some(dir.path())).unwrap()[0]));
    assert!(!vault.matches_root_key(&key(3, b"Child")));
    assert!(!vault.matches_root_key(&key(4, b"hook")));
}
