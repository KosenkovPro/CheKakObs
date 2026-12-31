//! Ephemeral lookup keys for already open vaults on Windows.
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
            if path.as_bytes().get(1..3) != Some(b":/")
                || path.split('/').any(|p| matches!(p, "" | "." | ".."))
            {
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
    pub fn matches_window_keys(&self, keys: &[[u8; 32]]) -> bool {
        let Some(name) = self.name() else {
            return false;
        };
        keys.contains(&key(1, self.root.as_os_str().as_encoded_bytes()))
            || self
                .root
                .to_str()
                .is_some_and(|s| keys.contains(&key(2, absolute(s).as_bytes())))
            || keys.contains(&key(3, name.as_bytes()))
    }
}
