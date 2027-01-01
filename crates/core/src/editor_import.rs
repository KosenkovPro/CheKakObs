//! Import an explicit subset of user-supplied app.json. Never open the source configuration or run plugins.
use crate::{LinkPath, PropertyDisplay, Vault, Workspace};
use serde_json::Value;
mod modules;
pub use modules::Module;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Module(Module, bool),
    DefaultView(crate::DefaultView),
    Header(bool),
    Live(bool),
    Numbers(bool),
    Guides(bool),
    HardTabs(bool),
    Indent(u8),
    CloseBrackets(bool),
    PairMarkdown(bool),
    ConvertHtml(bool),
    SmartLists(bool),
    Vim(bool),
    Spellcheck(bool),
    SpellingLanguages(crate::SpellingLanguages),
    FoldHeading(bool),
    FoldIndent(bool),
    Readable(bool),
    Title(bool),
    Strict(bool),
    Properties(PropertyDisplay),
    Markdown(bool),
    LinkPath(LinkPath),
    Notes(String),
    Attachments(String),
    Exclusions(String),
    OtherFiles(bool),
}

#[derive(Clone, Debug)]
pub struct Item {
    pub source: &'static str,
    pub setting: &'static str,
    pub before: Change,
    pub after: Option<Change>,
    pub selected: bool,
}

#[derive(Clone, Debug)]
pub struct Preview {
    /// An enabled-ID list can suggest switches absent from the source.
    pub enabled_list: bool,
    pub items: Vec<Item>,
    pub ignored: usize,
}

impl Change {
    pub fn value(&self) -> String {
        match self {
            Self::Notes(path) | Self::Attachments(path) | Self::Exclusions(path) => path.clone(),
            Self::Indent(v) => v.to_string(),
            Self::SpellingLanguages(v) => v.key().into(),
            Self::Properties(v) => v.key().into(),
            Self::LinkPath(v) => format!("{v:?}"),
            Self::DefaultView(v) => v.key().into(),
            Self::Header(v)
            | Self::OtherFiles(v)
            | Self::Module(_, v)
            | Self::Live(v)
            | Self::Numbers(v)
            | Self::Guides(v)
            | Self::HardTabs(v)
            | Self::Spellcheck(v)
            | Self::FoldHeading(v)
            | Self::FoldIndent(v)
            | Self::Vim(v)
            | Self::SmartLists(v)
            | Self::ConvertHtml(v)
            | Self::PairMarkdown(v)
            | Self::CloseBrackets(v)
            | Self::Readable(v)
            | Self::Title(v)
            | Self::Strict(v)
            | Self::Markdown(v) => v.to_string(),
        }
    }

    fn set(&self, w: &mut Workspace) {
        match *self {
            Self::Notes(ref path) => w.new_note_folder.clone_from(path),
            Self::Exclusions(ref rules) => w.search.excluded.clone_from(rules),
            Self::Attachments(ref path) => w.attachment_folder.clone_from(path),
            Self::Module(module, v) => module.set(w, v),
            Self::DefaultView(v) => w.default_view = v,
            Self::Header(v) => w.header = v,
            Self::OtherFiles(v) => w.show_other_files = v,
            Self::Live(v) => w.live = v,
            Self::Numbers(v) => w.numbers = v,
            Self::Guides(v) => w.indent_guides = (!v).then_some(false),
            Self::HardTabs(v) => w.hard_tabs = v,
            Self::Indent(v) => w.indent = v,
            Self::Spellcheck(v) => w.spellcheck = v,
            Self::SpellingLanguages(v) => w.spelling_languages = v,
            Self::FoldHeading(v) => w.fold_heading = (!v).then_some(false),
            Self::FoldIndent(v) => w.fold_indent = (!v).then_some(false),
            Self::Vim(v) => w.vim_mode = v,
            Self::SmartLists(v) => w.smart_lists = (!v).then_some(false),
            Self::ConvertHtml(v) => w.auto_convert_html = (!v).then_some(false),
            Self::PairMarkdown(v) => w.auto_pair_markdown = (!v).then_some(false),
            Self::CloseBrackets(v) => w.auto_close = v,
            Self::Readable(v) => w.readable = v,
            Self::Title(v) => w.inline_title = (!v).then_some(false),
            Self::Strict(v) => w.strict_line_breaks = v,
            Self::Properties(v) => w.property_display = v,
            Self::Markdown(v) => w.links.markdown = v,
            Self::LinkPath(v) => w.links.path = v,
        }
    }
}

fn fields(w: &Workspace) -> [(&'static str, &'static str, Change); 26] {
    use Change::*;
    [
        (
            "defaultViewMode",
            "defaultView",
            DefaultView(w.default_view),
        ),
        ("showViewHeader", "header", Header(w.header)),
        ("livePreview", "livePreview", Live(w.live)),
        (
            "spellcheckLanguages",
            "spellcheckLanguages",
            SpellingLanguages(w.spelling_languages),
        ),
        ("spellcheck", "spellcheck", Spellcheck(w.spellcheck)),
        (
            "foldHeading",
            "foldHeading",
            FoldHeading(w.folding().headings),
        ),
        ("foldIndent", "foldIndent", FoldIndent(w.folding().indents)),
        ("showLineNumber", "lineNumbers", Numbers(w.numbers)),
        (
            "showIndentGuide",
            "indentGuides",
            Guides(w.show_indent_guides()),
        ),
        ("useTab", "hardTabs", HardTabs(w.hard_tabs)),
        ("tabSize", "indent", Indent(w.indent)),
        ("autoPairBrackets", "autoClose", CloseBrackets(w.auto_close)),
        (
            "autoPairMarkdown",
            "autoPairMarkdown",
            PairMarkdown(w.pair_markdown()),
        ),
        (
            "autoConvertHtml",
            "autoConvertHtml",
            ConvertHtml(w.convert_html()),
        ),
        ("vimMode", "vimMode", Vim(w.vim_mode)),
        (
            "smartIndentList",
            "smartLists",
            SmartLists(w.smart_lists_enabled()),
        ),
        ("readableLineLength", "readable", Readable(w.readable)),
        ("showInlineTitle", "inlineTitle", Title(w.show_title())),
        (
            "strictLineBreaks",
            "strictLineBreaks",
            Strict(w.strict_line_breaks),
        ),
        (
            "propertiesInDocument",
            "propertiesInDocument",
            Properties(w.property_display),
        ),
        (
            "useMarkdownLinks",
            "markdownLinks",
            Markdown(w.links.markdown),
        ),
        ("newLinkFormat", "linkPath", LinkPath(w.links.path)),
        (
            "showUnsupportedFiles",
            "showOtherFiles",
            OtherFiles(w.show_other_files),
        ),
        (
            "newFileLocation",
            "newNoteFolder",
            Notes(w.new_note_folder.clone()),
        ),
        (
            "attachmentFolderPath",
            "attachmentFolder",
            Attachments(w.attachment_folder.clone()),
        ),
        (
            "userIgnoreFilters",
            "excluded",
            Exclusions(w.search.excluded.clone()),
        ),
    ]
}

// Each array item must remain one complete rule in the settings field.
// Never silently split a literal semicolon or drop a malformed exclusion.
fn exclusions(value: &Value) -> Option<String> {
    let mut result = String::new();
    for entry in value.as_array()? {
        let rule = folder(entry)?;
        if !rule.starts_with('/') && rule.ends_with("//") {
            return None;
        }
        if !result.is_empty() {
            result.push_str("; ");
        }
        result.push_str(&rule.replace(';', "\\;"));
        if result.len() > 8192 {
            return None;
        }
    }
    crate::Exclusions::parse(&result).ok()?;
    Some(result)
}

fn folder(value: &Value) -> Option<&str> {
    let path = value.as_str()?;
    if path.is_empty()
        || path.trim() != path
        || path.len() > 4096
        || path.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{2028}'|'\u{2029}')
        })
    {
        return None;
    }
    Some(path)
}

fn parse_value(
    vault: &Vault,
    field: &Change,
    v: &Value,
    note_folder: Option<&Value>,
) -> Option<Change> {
    Some(match field {
        Change::Notes(_) => {
            let path = match v.as_str()? {
                "root" => "/",
                "current" => "./",
                "folder" => {
                    let path = folder(note_folder?)?;
                    if path.starts_with("./") {
                        return None;
                    }
                    path
                }
                _ => return None,
            };
            vault.check_new_note_folder(path).ok()?;
            Change::Notes(path.to_owned())
        }
        Change::Attachments(_) => {
            let path = folder(v)?;
            vault.check_attachment_folder(path).ok()?;
            Change::Attachments(path.to_owned())
        }
        Change::Exclusions(_) => Change::Exclusions(exclusions(v)?),
        Change::Module(..) => return None,
        Change::DefaultView(_) => Change::DefaultView(match v.as_str()? {
            "preview" => crate::DefaultView::Read,
            "source" => crate::DefaultView::Edit,
            _ => return None,
        }),
        Change::Header(_) => Change::Header(v.as_bool()?),
        Change::OtherFiles(_) => Change::OtherFiles(v.as_bool()?),
        Change::Live(_) => Change::Live(v.as_bool()?),
        Change::Numbers(_) => Change::Numbers(v.as_bool()?),
        Change::Guides(_) => Change::Guides(v.as_bool()?),
        Change::HardTabs(_) => Change::HardTabs(v.as_bool()?),
        Change::Indent(_) => Change::Indent(v.as_u64().filter(|n| (1..=8).contains(n))? as u8),
        Change::SpellingLanguages(_) => {
            Change::SpellingLanguages(crate::SpellingLanguages::from_locales(v.as_array()?)?)
        }
        Change::Spellcheck(_) => Change::Spellcheck(v.as_bool()?),
        Change::FoldHeading(_) => Change::FoldHeading(v.as_bool()?),
        Change::FoldIndent(_) => Change::FoldIndent(v.as_bool()?),
        Change::Vim(_) => Change::Vim(v.as_bool()?),
        Change::SmartLists(_) => Change::SmartLists(v.as_bool()?),
        Change::ConvertHtml(_) => Change::ConvertHtml(v.as_bool()?),
        Change::PairMarkdown(_) => Change::PairMarkdown(v.as_bool()?),
        Change::CloseBrackets(_) => Change::CloseBrackets(v.as_bool()?),
        Change::Readable(_) => Change::Readable(v.as_bool()?),
        Change::Title(_) => Change::Title(v.as_bool()?),
        Change::Strict(_) => Change::Strict(v.as_bool()?),
        Change::Markdown(_) => Change::Markdown(v.as_bool()?),
        Change::Properties(_) => Change::Properties(match v.as_str()? {
            "visible" => PropertyDisplay::Visible,
            "hidden" => PropertyDisplay::Hidden,
            "source" => PropertyDisplay::Source,
            _ => return None,
        }),
        Change::LinkPath(_) => Change::LinkPath(match v.as_str()? {
            "shortest" => LinkPath::Shortest,
            "relative" => LinkPath::Relative,
            "absolute" => LinkPath::Vault,
            _ => return None,
        }),
    })
}

impl Preview {
    pub fn parse(vault: &Vault, w: &Workspace, source: &str) -> Result<Self, &'static str> {
        if source.len() > 65536 {
            return Err("app.json exceeds 64 KiB");
        }
        let crate::shortcut_import::UniqueEntries(mut input) =
            serde_json::from_str::<crate::shortcut_import::UniqueEntries<Value>>(
                source.trim_start_matches('\u{feff}'),
            )
            .map_err(|_| "Expected app.json with up to 512 unique fields")?;
        // A remembered folder is inactive in current/root mode.
        let note_folder = if input.get("newFileLocation").and_then(Value::as_str) == Some("folder")
        {
            input.remove("newFileFolderPath")
        } else {
            None
        };
        let mut items = Vec::new();
        for (key, setting, before) in fields(w) {
            if let Some(value) = input.remove(key) {
                let after = parse_value(vault, &before, &value, note_folder.as_ref());
                // Require a separate choice for changes that may reveal more files.
                let selected = !matches!(&before, Change::Exclusions(s) if !s.is_empty())
                    && !matches!(&after, Some(Change::OtherFiles(true)))
                    && after.as_ref().is_some_and(|v| *v != before);
                items.push(Item {
                    source: key,
                    setting,
                    before,
                    after,
                    selected,
                });
            }
        }
        Ok(Self {
            enabled_list: false,
            items,
            ignored: input.len(),
        })
    }
    pub fn count(&self) -> usize {
        self.items.iter().filter(|item| item.selected).count()
    }
    pub fn apply(&self, w: &mut Workspace) -> Result<(), &'static str> {
        let current: Vec<_> = fields(w).into_iter().chain(Module::fields(w)).collect();
        if self.items.iter().any(|i| {
            !current.iter().any(|(key, setting, value)| {
                *key == i.source && *setting == i.setting && *value == i.before
            }) || (i.selected
                && match (&i.before, &i.after) {
                    (_, None) => true,
                    (Change::Exclusions(_), Some(Change::Exclusions(raw))) => {
                        crate::Exclusions::parse(raw).is_err()
                    }
                    (Change::Exclusions(_), _) | (_, Some(Change::Exclusions(_))) => true,
                    (Change::OtherFiles(_), Some(Change::OtherFiles(_))) => false,
                    (Change::OtherFiles(_), _) | (_, Some(Change::OtherFiles(_))) => true,
                    (Change::Module(a, _), Some(Change::Module(b, _))) => a != b,
                    (Change::Module(..), _) | (_, Some(Change::Module(..))) => true,
                    _ => false,
                })
        }) {
            return Err("Settings changed. Preview again");
        }
        if self.count() == 0 {
            return Err("No changes selected");
        }
        for item in &self.items {
            if item.selected
                && let Some(after) = &item.after
            {
                after.set(w)
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_exclusions_preserves_existing_filters_until_selected() {
        let root = tempfile::tempdir().unwrap();
        let v = Vault::open(root.path()).unwrap();
        let mut w = v.workspace().unwrap();
        w.search.excluded = "Old".into();
        let mut plan = Preview::parse(
            &v,
            &w,
            r#"{"userIgnoreFilters":["Archive/","Личное/План.md","/draft[0-9]+/"]}"#,
        )
        .unwrap();
        assert_eq!(plan.count(), 0);
        assert_eq!(plan.ignored, 0);
        plan.items[0].selected = true;
        w.search.excluded = "Changed".into();
        assert!(plan.apply(&mut w).is_err());
        assert_eq!(w.search.excluded, "Changed");
        w.search.excluded = "Old".into();
        plan.apply(&mut w).unwrap();
        let rules = crate::Exclusions::parse(&w.search.excluded).unwrap();
        assert!(rules.matches("Archive/Note.md"));
        assert!(rules.matches("Личное/План.md"));
        assert!(rules.matches("Other/draft42.md"));
        assert!(!rules.matches("Archive2/Note.md"));
        let mut clear = Preview::parse(&v, &w, r#"{"userIgnoreFilters":[]}"#).unwrap();
        assert_eq!(clear.count(), 0);
        clear.items[0].selected = true;
        clear.apply(&mut w).unwrap();
        assert!(w.search.excluded.is_empty());
    }

    #[test]
    fn import_exclusions_preserves_literal_separators_and_context() {
        let raw = exclusions(&serde_json::json!([
            "A;B/",
            r"/(?<=A;B/)draft(?=\.md$)/",
            "/[;]x/",
            "Keep"
        ]))
        .unwrap();
        let rules = crate::Exclusions::parse(&raw).unwrap();
        assert_eq!(
            rules.matching_rules("A;B/draft.md"),
            ["A;B", r"/(?<=A;B/)draft(?=\.md$)/"]
        );
        assert!(rules.matches("Other/;x.md"));
        assert!(rules.matches("Keep"));
        assert!(!rules.matches("A/draft.md"));
        assert!(!rules.matches("B/draft.md"));
        let only = crate::Exclusions::parse(r"/draft(?=\.md$)/").unwrap();
        assert!(!only.is_empty());
        assert!(only.matches("draft.md"));
        assert!(!only.matches("draft.md.bak"));
        assert!(!only.same_rules(&crate::Exclusions::parse(r"/draft(?=\.txt$)/").unwrap()));
    }

    #[test]
    fn import_exclusions_rejects_the_whole_unrepresentable_list() {
        for unsupported in ["", "../X", "Bad\npath", "/[/", "/absolute", " X", "X//"] {
            assert!(exclusions(&serde_json::json!(["Keep", unsupported])).is_none());
        }
        assert!(exclusions(&serde_json::json!(["Keep", false])).is_none());
        assert!(exclusions(&serde_json::json!(["a".repeat(4096), "b".repeat(4096)])).is_none());
    }
}
