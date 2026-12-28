//! Parse complete immutable Markdown code blocks off the UI thread.
//! Cache only the style ranges. A weak identity never keeps note contents alive.
use super::*;
pub(super) mod editor;
use gpui_component::{
    highlighter::{HighlightTheme, Language, SyntaxHighlighter},
    input::Rope,
};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{LazyLock, Mutex, Weak},
    time::Duration,
};

type Runs = Vec<(Range<usize>, HighlightStyle)>;
struct Entry {
    identity: Weak<()>,
    themes: [Palette; 2],
}

// A token needs only two byte positions and a palette index, even for
// punctuation-heavy JSON. Offsets fit in u32 under the block size limit.
struct Palette {
    styles: Vec<HighlightStyle>,
    spans: Vec<(u32, u32, u32)>,
}
impl Palette {
    fn new(runs: Runs, text: &str) -> Self {
        let mut styles = Vec::new();
        let mut spans = Vec::new();
        for (r, style) in runs {
            if r.is_empty() || style == HighlightStyle::default() || text.get(r.clone()).is_none() {
                continue;
            }
            let index = styles
                .iter()
                .position(|existing| *existing == style)
                .unwrap_or_else(|| {
                    styles.push(style);
                    styles.len() - 1
                });
            spans.push((r.start as u32, r.end as u32, index as u32));
        }
        Self { styles, spans }
    }
}
static CACHE: LazyLock<Mutex<HashMap<usize, Entry>>> = LazyLock::new(Default::default);

fn key(code: &vault::LiveCode) -> usize {
    Arc::as_ptr(&code.identity) as usize
}

fn language(code: &vault::LiveCode) -> Language {
    if code.diagram || code.contents.is_empty() || code.language.len() > 64 {
        return Language::Plain;
    }
    let lower = code.language.to_ascii_lowercase();
    Language::from_str(match lower.as_str() {
        "shell" | "zsh" | "shellscript" => "bash",
        "c++" | "hpp" | "cc" | "cxx" => "cpp",
        "c#" | "cs" => "csharp",
        "golang" => "go",
        "jsx" | "mjs" | "cjs" => "javascript",
        "python3" | "py3" => "python",
        "postgres" | "postgresql" | "mysql" | "sqlite" => "sql",
        "base" => "yaml",
        "patch" => "diff",
        "gql" => "graphql",
        other => other,
    })
}

pub(super) fn grammar(code: &vault::LiveCode) -> Option<&'static str> {
    let lang = language(code);
    (lang != Language::Plain).then(|| lang.name())
}

pub(super) fn blocks(rows: &[vault::ReadingLine]) -> impl Iterator<Item = &vault::LiveCode> {
    rows.iter()
        .filter_map(|row| row.code.as_ref().map(|line| &line.info))
        .filter(|code| code.first)
}

pub(super) fn request_readers(d: &Desk, cx: &mut Context<Desk>) {
    let mut pending = Vec::new();
    let mut collect = |embeds: &reading::Embeds, rows: &[vault::ReadingLine]| {
        if !embeds.syntax_requested.replace(true) {
            pending.extend(
                blocks(rows)
                    .filter(|code| language(code) != Language::Plain)
                    .cloned(),
            );
        }
    };
    if d.preview() {
        collect(&d.embeds, &d.page);
    }
    for pane in d.split.iter().chain(d.grid.branches.iter().map(|(_, p)| p)) {
        if pane.state.reading {
            collect(&pane.embeds, &pane.page);
        }
    }
    if pending.is_empty() {
        return;
    }
    let job = cx
        .background_executor()
        .spawn(async move { prepare(&pending) });
    cx.spawn(async move |this, cx| {
        job.await;
        let _ = this.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

pub(super) fn prepare<'a>(blocks: impl IntoIterator<Item = &'a vault::LiveCode>) {
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|_, entry| entry.identity.strong_count() > 0);
    let mut parsers = HashMap::new();
    let mut budget = 1024 * 1024usize;
    for code in blocks {
        let lang = language(code);
        if lang == Language::Plain || code.contents.len() > budget.min(256 * 1024) {
            continue;
        }
        budget -= code.contents.len();
        let parser = parsers
            .entry(lang)
            .or_insert_with(|| SyntaxHighlighter::new(lang.name()));
        let text = Rope::from(code.contents.as_ref());
        if !parser.update(None, &text, Some(Duration::from_millis(40))) || parser.tree().is_none() {
            continue;
        }
        let range = 0..code.contents.len();
        let themes = [
            HighlightTheme::default_dark(),
            HighlightTheme::default_light(),
        ]
        .map(|theme| Palette::new(parser.styles(&range, theme.as_ref()), &code.contents));
        CACHE.lock().unwrap_or_else(|e| e.into_inner()).insert(
            key(code),
            Entry {
                identity: Arc::downgrade(&code.identity),
                themes,
            },
        );
    }
}

pub(super) fn styles(code: Option<&vault::LiveCode>, text: &str, skip: usize, light: bool) -> Runs {
    let Some(code) = code.filter(|_| !text.is_empty()) else {
        return vec![];
    };
    let start = code.offset + skip;
    let end = start + text.len();
    if code.contents.get(start..end) != Some(text) {
        return vec![];
    }
    let cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = cache.get(&key(code)) else {
        return vec![];
    };
    let palette = &entry.themes[usize::from(light)];
    let runs = &palette.spans;
    runs[runs.partition_point(|&(_, end_byte, _)| end_byte as usize <= start)..]
        .iter()
        .take_while(|&&(begin, _, _)| (begin as usize) < end)
        .map(|&(begin, finish, index)| {
            (
                (begin as usize).saturating_sub(start)..(finish as usize).min(end) - start,
                palette.styles[index as usize],
            )
        })
        .collect()
}
