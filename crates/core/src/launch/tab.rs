//! Group IDs are one-based visual positions, matching the CLI workspace tree.
use super::{BTreeMap, is_document_path};

pub struct TabRequest {
    pub group: Option<usize>,
    pub file: Option<String>,
    pub view: Option<String>,
}

impl TabRequest {
    pub(super) fn parse(params: &mut BTreeMap<&str, String>) -> Result<Self, String> {
        let group = params
            .remove("group")
            .map(|raw| {
                let digits = raw.strip_prefix("group-").unwrap_or(&raw);
                digits
                    .parse::<usize>()
                    .ok()
                    .filter(|&n| n > 0 && n.to_string() == digits)
                    .ok_or("Укажите группу из tabs, например group-1")
            })
            .transpose()?;
        let file = params.remove("file");
        if let Some(path) = &file
            && (!crate::reader::safe_name(path) || !is_document_path(path))
        {
            return Err("Для file нужен точный относительный путь к документу".into());
        }
        let view = params.remove("view");
        match (file.is_some(), view.as_deref()) {
            (_, None | Some("localgraph"))
            | (false, Some("empty" | "graph"))
            | (
                true,
                Some(
                    "markdown" | "canvas" | "base" | "bases" | "pdf" | "image" | "audio" | "video"
                    | "media" | "file",
                ),
            ) => {}
            _ => return Err("Проверьте сочетание file и view для tab:open".into()),
        }
        Ok(Self { group, file, view })
    }

    pub fn check_kind(&self, kind: &str) -> Result<(), String> {
        let valid = match self.view.as_deref() {
            None | Some("file") => true,
            Some("localgraph") => kind == "markdown",
            Some("bases") => kind == "base",
            Some("media") => matches!(kind, "audio" | "video"),
            Some(view) => view == kind,
        };
        if !valid {
            return Err("Тип документа не соответствует view".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Action, Request};

    #[test]
    fn cli_tab_open_binds_visual_group_and_literal_document() {
        let parse = |args: &[&str]| {
            let mut input = vec!["tab:open".to_owned()];
            input.extend(args.iter().map(|s| s.to_string()));
            Request::cli(&input)
        };
        assert!(parse(&[]).is_ok());
        let Action::Tab(tab) = parse(&["group=group-3", "file=Тест/A #1=2.base", "view=bases"])
            .unwrap()
            .action
        else {
            panic!()
        };
        assert_eq!(tab.group, Some(3));
        assert_eq!(tab.file.as_deref(), Some("Тест/A #1=2.base"));
        assert!(tab.check_kind("base").is_ok());
        assert!(tab.check_kind("markdown").is_err());
        assert!(parse(&["group=1", "view=graph"]).is_ok());
        for arg in [
            "group=group-0",
            "group=-1",
            "group=window-1",
            "group=01",
            "view=markdown",
            "view=plugin",
            "file=../note.md",
            "file=C:/file.md",
            "file=.obsidian/x.md",
            "path=A.md",
        ] {
            assert!(parse(&[arg]).is_err());
        }
        assert!(parse(&["view=empty", "file=A.md"]).is_err());
        assert!(Request::uri("chekakobs://tab:open?file=A.md").is_err());
    }
}
