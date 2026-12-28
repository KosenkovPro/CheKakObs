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
    pub items: Vec<Item>,
    pub ignored: usize,
}

impl Change {
    pub fn value(&self) -> String {
        match self {
            Self::Notes(path) | Self::Attachments(path) => path.clone(),
            Self::Indent(v) => v.to_string(),
            Self::SpellingLanguages(v) => v.key().into(),
            Self::Properties(v) => v.key().into(),
            Self::LinkPath(v) => format!("{v:?}"),
            Self::DefaultView(v) => v.key().into(),
            Self::Header(v)
            | Self::Module(_, v)
            | Self::Live(v)
            | Self::Numbers(v)
            | Self::Guides(v)
            | Self::HardTabs(v)
            | Self::Spellcheck(v)
            | Self::FoldHeading(v)
            | Self::FoldIndent(v)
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
            Self::Attachments(ref path) => w.attachment_folder.clone_from(path),
            Self::Module(module, v) => module.set(w, v),
            Self::DefaultView(v) => w.default_view = v,
            Self::Header(v) => w.header = v,
            Self::Live(v) => w.live = v,
            Self::Numbers(v) => w.numbers = v,
            Self::Guides(v) => w.indent_guides = (!v).then_some(false),
            Self::HardTabs(v) => w.hard_tabs = v,
            Self::Indent(v) => w.indent = v,
            Self::Spellcheck(v) => w.spellcheck = v,
            Self::SpellingLanguages(v) => w.spelling_languages = v,
            Self::FoldHeading(v) => w.fold_heading = (!v).then_some(false),
            Self::FoldIndent(v) => w.fold_indent = (!v).then_some(false),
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

fn fields(w: &Workspace) -> [(&'static str, &'static str, Change); 23] {
    use Change::*;
    [
        ("defaultViewMode", "defaultView", DefaultView(w.default_view)),
        ("showViewHeader", "header", Header(w.header)),
        ("livePreview", "livePreview", Live(w.live)),
        ("spellcheckLanguages", "spellcheckLanguages", SpellingLanguages(w.spelling_languages)),
        ("spellcheck", "spellcheck", Spellcheck(w.spellcheck)),
        ("foldHeading", "foldHeading", FoldHeading(w.folding().headings)),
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
        ("autoPairMarkdown", "autoPairMarkdown", PairMarkdown(w.pair_markdown())),
        ("autoConvertHtml", "autoConvertHtml", ConvertHtml(w.convert_html())),
        ("smartIndentList", "smartLists", SmartLists(w.smart_lists_enabled())),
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
            "newFileLocation",
            "newNoteFolder",
            Notes(w.new_note_folder.clone()),
        ),
        (
            "attachmentFolderPath",
            "attachmentFolder",
            Attachments(w.attachment_folder.clone()),
        ),
    ]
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
        Change::Module(..) => return None,
        Change::DefaultView(_) => Change::DefaultView(match v.as_str()? {
            "preview" => crate::DefaultView::Read,
            "source" => crate::DefaultView::Edit,
            _ => return None,
        }),
        Change::Header(_) => Change::Header(v.as_bool()?),
        Change::Live(_) => Change::Live(v.as_bool()?),
        Change::Numbers(_) => Change::Numbers(v.as_bool()?),
        Change::Guides(_) => Change::Guides(v.as_bool()?),
        Change::HardTabs(_) => Change::HardTabs(v.as_bool()?),
        Change::Indent(_) => Change::Indent(v.as_u64().filter(|n| (1..=8).contains(n))? as u8),
        Change::SpellingLanguages(_) => Change::SpellingLanguages(crate::SpellingLanguages::from_locales(v.as_array()?)?),
        Change::Spellcheck(_) => Change::Spellcheck(v.as_bool()?),
        Change::FoldHeading(_) => Change::FoldHeading(v.as_bool()?),
        Change::FoldIndent(_) => Change::FoldIndent(v.as_bool()?),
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
                let selected = after.as_ref().is_some_and(|v| *v != before);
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
            }) || (i.selected && match (&i.before, &i.after) {
                (_, None) => true,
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
