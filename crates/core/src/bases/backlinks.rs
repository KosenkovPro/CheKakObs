//! Build the reverse relation before sorting, filtering or limiting rows.
//! The query owns only the edges. Paths are borrowed from the vault index.
use super::{File, Result, RowWatch, Vault, outgoing::Links};
use crate::index::Scan;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Relations<'a> {
    pub incoming: BTreeMap<&'a str, Vec<&'a str>>,
    pub outgoing: BTreeMap<&'a str, Links>,
    pub failed: BTreeSet<&'a str>,
    pub partial: BTreeSet<&'a str>,
}

impl<'a> Relations<'a> {
    pub fn build(
        v: &'a Vault,
        watch: &mut RowWatch,
        scan: &mut Scan,
        retain_links: bool,
        cancelled: &impl Fn() -> bool,
    ) -> Result<Self> {
        let mut result = Self::default();
        let mut bytes = 0usize;
        for path in v.paths.iter().chain(&v.canvases) {
            if cancelled() {
                return Err("Отменено".into());
            }
            let mut source = File::new(path, v);
            if watch.load(&mut source, v, false, true, Some(scan)).is_err() {
                result.failed.insert(path);
                continue;
            }
            if source.incomplete_yaml {
                result.partial.insert(path);
            }
            for target in source.links.targets() {
                if target == path {
                    continue;
                }
                let Some(dest) = v
                    .paths
                    .get(target)
                    .or_else(|| v.canvases.get(target))
                    .or_else(|| v.assets.get(target))
                    .or_else(|| v.bases.get(target))
                else {
                    continue;
                };
                let list = result.incoming.entry(dest).or_default();
                if list.is_empty() {
                    bytes += 96;
                }
                bytes += 32;
                list.push(path);
            }
            if retain_links && source.links.targets().next().is_some() {
                bytes += 192 + source.links.cost();
                result.outgoing.insert(path, source.links);
            }
            if bytes > 64 * 1024 * 1024 {
                return Err("Индекс обратных ссылок Bases превысил 64 МиБ".into());
            }
        }
        Ok(result)
    }
}
