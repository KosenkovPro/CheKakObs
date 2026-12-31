use super::*;
use crate::references::{self, FragmentResolution};

impl VaultReader {
    /// Local CLI only. Attachment names are discarded before returning and
    /// never enter the Markdown index used by MCP.
    pub fn unresolved_local(
        &mut self,
        fragments: bool,
        mut emit: impl FnMut(&str, String, usize),
    ) -> Result<()> {
        let mut files = self.refresh_local(
            || false,
            |v| Vault {
                assets: std::mem::take(&mut v.assets),
                canvases: std::mem::take(&mut v.canvases),
                other_files: std::mem::take(&mut v.other_files),
                bases: std::mem::take(&mut v.bases),
                ..Vault::default()
            },
        )?;
        files.assets.append(&mut files.bases);
        files.assets.append(&mut files.other_files);
        for source in self.paths() {
            let (body, _) = self.read(source).map_err(|e| format!("{source} · {e}"))?;
            let mut missing = BTreeMap::<String, usize>::new();
            let mut checks = BTreeMap::<String, BTreeMap<String, usize>>::new();
            for (_, _, raw) in crate::defined_links::occurrences(&body) {
                let address = references::address(raw);
                let name = references::path_part(raw);
                let Ok(path) = percent_encoding::percent_decode_str(name).decode_utf8() else {
                    continue;
                };
                if path.starts_with('/')
                    || path.contains([':', '?', '\\', '|'])
                    || path.chars().any(char::is_control)
                    || path.ends_with('/')
                {
                    continue;
                }
                if let Some(target) = self.index.resolve(source, raw) {
                    if fragments && address.contains('#') && !address.ends_with('#') {
                        *checks
                            .entry(target)
                            .or_default()
                            .entry(address.to_owned())
                            .or_default() += 1;
                    }
                    continue;
                }
                if path.is_empty()
                    || files
                        .indexed_file_with(source, name, false, |short| {
                            files
                                .attachment_candidates(short)
                                .next()
                                .map(|p| Ok::<_, ()>(p.to_owned()))
                        })
                        .is_some()
                {
                    continue;
                }
                *missing.entry(path.into_owned()).or_default() += 1;
            }
            // Read each distinct target once per source. Repeated links share a lookup.
            for (target, addresses) in checks {
                let other;
                let text = if target == source {
                    &body
                } else {
                    other = self
                        .read(&target)
                        .map_err(|e| format!("{source} → {target} · {e}"))?
                        .0;
                    &other
                };
                for (address, count) in addresses {
                    if !matches!(
                        references::resolve_fragment(text, &address),
                        FragmentResolution::Found { .. }
                    ) {
                        let key = if address.starts_with('#') {
                            format!("{source}{address}")
                        } else {
                            address
                        };
                        *missing.entry(key).or_default() += count;
                    }
                }
            }
            for (address, count) in missing {
                emit(source, address, count);
            }
        }
        self.check()
    }
}
