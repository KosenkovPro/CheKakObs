use crate::{Bookmark, FragmentResolution, MarkItem, NoteQuery, Result, Vault, VaultReader};
use std::collections::BTreeMap;

pub struct BookmarkRequest {
    item: MarkItem,
    fragment: Option<String>,
    pub title: Option<String>,
}

impl BookmarkRequest {
    pub(super) fn parse(p: &mut BTreeMap<&str, String>) -> Result<Self> {
        let title = p.remove("title");
        if title
            .as_ref()
            .is_some_and(|s| s.trim().is_empty() || s.len() > 1024)
        {
            return Err("Проверьте подпись закладки".into());
        }
        let mut fragment = None;
        let item = match (
            p.remove("file"),
            p.remove("folder"),
            p.remove("search"),
            p.remove("url"),
        ) {
            (Some(path), None, None, None) if crate::reader::safe_name(&path) => {
                if let Some(raw) = p.remove("subpath") {
                    let sub = raw.strip_prefix('#').unwrap_or(&raw);
                    if !path.to_ascii_lowercase().ends_with(".md")
                        || sub.trim().is_empty()
                        || sub.contains('|')
                        || sub.len() > 4096
                    {
                        return Err("Для subpath выберите заголовок или блок заметки".into());
                    }
                    fragment = Some(format!("#{sub}"));
                }
                MarkItem::File(path)
            }
            (None, Some(folder), None, None) => {
                let folder = folder.strip_suffix('/').unwrap_or(&folder);
                if !crate::reader::safe_name(folder) {
                    return Err("Укажите относительный путь к папке".into());
                }
                MarkItem::Target(Bookmark::Folder(format!("{folder}/")))
            }
            (None, None, Some(term), None) => {
                if term.trim().is_empty() {
                    return Err("Введите запрос".into());
                }
                NoteQuery::parse(&term, false)?;
                MarkItem::Target(Bookmark::Search {
                    term,
                    case_sensitive: false,
                })
            }
            (None, None, None, Some(url)) => {
                MarkItem::Target(Bookmark::Link(crate::web::address(&url)?))
            }
            _ => {
                return Err(
                    "Выберите одну цель закладки через file, folder, search или url".into(),
                );
            }
        };
        Ok(Self {
            item,
            fragment,
            title,
        })
    }

    fn anchor(path: &str, body: &str, fragment: &str) -> Result<MarkItem> {
        let FragmentResolution::Found { rows, marker } = crate::resolve_fragment(body, fragment)
        else {
            return Err("Заголовок или блок не найден однозначно".into());
        };
        let mark = match marker {
            Some(row) => Bookmark::block(path, body, row)?,
            None => Bookmark::heading(path, body, rows.start)?,
        };
        if mark.row(body)? as usize != rows.start {
            return Err("Проверьте позицию закладки в заметке".into());
        }
        Ok(MarkItem::Target(mark))
    }

    pub fn check_input(&self, reader: &mut VaultReader) -> Result<()> {
        match &self.item {
            MarkItem::File(path) => {
                if let Some(fragment) = &self.fragment {
                    reader.select(path)?;
                    let (body, _) = reader.read(path)?;
                    Self::anchor(path, &body, fragment)?;
                } else {
                    reader.inventory()?.metadata(path)?;
                }
            }
            MarkItem::Target(Bookmark::Folder(folder))
                if !reader.inventory()?.folders().any(|p| p == folder) =>
            {
                return Err("Папка не найдена".into());
            }
            _ => {}
        }
        Ok(())
    }

    pub fn resolve(&self, vault: &Vault) -> Result<(MarkItem, Option<String>)> {
        if let (MarkItem::File(path), Some(fragment)) = (&self.item, &self.fragment) {
            let note = vault.read(path)?;
            return Ok((Self::anchor(path, &note.text, fragment)?, Some(note.rev)));
        }
        vault.check_mark_files(std::slice::from_ref(&self.item))?;
        if let MarkItem::Target(Bookmark::Folder(folder)) = &self.item {
            let dir = vault.root.join(folder.trim_end_matches('/'));
            if !vault.folders.contains(folder)
                || !dir.is_dir()
                || !dir.canonicalize().is_ok_and(|p| p == dir)
            {
                return Err("Папка закладки недоступна".into());
            }
        }
        Ok((self.item.clone(), None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::{Action, Request};

    #[test]
    fn cli_bookmarks_use_exact_saved_targets_without_editing_notes() {
        let dir = tempfile::Builder::new()
            .prefix("CKReader-")
            .tempdir()
            .unwrap();
        let path = "Заметка #1.md";
        let note = "# A\n## План\n\n# B\n## План\n\nСтрока\n\n^abc\n";
        let file = dir.path().join(path);
        std::fs::write(&file, note).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let mut reader = VaultReader::open(dir.path()).unwrap();
        for sub in ["#B#План", "#^abc"] {
            let args = [
                "bookmark".into(),
                format!("file={path}"),
                format!("subpath={sub}"),
                "title=Моя метка".into(),
            ];
            let Action::Bookmark(request) = Request::cli(&args).unwrap().action else {
                panic!()
            };
            request.check_input(&mut reader).unwrap();
            let (MarkItem::Target(mark), rev) = request.resolve(&vault).unwrap() else {
                panic!()
            };
            assert_eq!(rev, Some(vault.read(path).unwrap().rev));
            assert_eq!(
                mark.row(note).unwrap(),
                if sub == "#B#План" { 4 } else { 6 }
            );
        }
        assert_eq!(std::fs::read_to_string(file).unwrap(), note);
        assert!(reader.bookmark_rows().unwrap().is_empty());
    }

    #[test]
    fn bookmark_requests_reject_multiple_targets_and_nonlocal_paths() {
        for args in [
            vec!["folder=Notes", "file=A.md"],
            vec!["folder=Notes", "subpath=#A"],
            vec!["search=tag:#demo", "url=https://example.org"],
            vec!["file=../note.md"],
            vec!["file=.obsidian/note.md"],
            vec!["file=Data.base", "subpath=#list"],
            vec!["url=file:///tmp/note.md"],
        ] {
            let input = std::iter::once("bookmark")
                .chain(args)
                .map(str::to_owned)
                .collect::<Vec<_>>();
            assert!(Request::cli(&input).is_err());
        }
        assert!(Request::uri("chekakobs://bookmark?file=A.md").is_err());
    }
}
