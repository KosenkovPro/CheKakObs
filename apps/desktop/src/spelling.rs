use super::*;
use gpui_component::input::SpellChecker;
use ropey::extra::esoterica::ropes_are_instances;
use spellbook::Dictionary;
use std::{ops::Range, rc::Rc, sync::OnceLock};

static DICTS: OnceLock<Result<[Dictionary; 2], String>> = OnceLock::new();

pub(crate) const NOTICES: &str = concat!(
    "Spellbook 0.4.2 (MPL-2.0), source: https://crates.io/crates/spellbook/0.4.2\n",
    include_str!("../dictionaries/MPL-2.0"),
    "\nRussian dictionary-ru 3.0.0\n",
    include_str!("../dictionaries/ru/license"),
    "\nEnglish dictionary-en 4.0.0\n",
    include_str!("../dictionaries/en/license")
);

fn dictionaries() -> Result<&'static [Dictionary; 2], String> {
    DICTS
        .get_or_init(|| {
            let load = |aff, dic| Dictionary::new(aff, dic).map_err(|e| format!("Словарь · {e}"));
            Ok([
                load(
                    include_str!("../dictionaries/en/index.aff"),
                    include_str!("../dictionaries/en/index.dic"),
                )?,
                load(
                    include_str!("../dictionaries/ru/index.aff"),
                    include_str!("../dictionaries/ru/index.dic"),
                )?,
            ])
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn language(word: &str) -> usize {
    usize::from(word.chars().any(|c| matches!(c, 'А'..='я' | 'Ё' | 'ё')))
}

fn scan(
    v: &Vault,
    languages: vault::SpellingLanguages,
    text: &str,
) -> Result<Vec<Range<usize>>, String> {
    let learned = v.spelling_dictionary()?;
    let dictionaries = dictionaries()?;
    let mut ranges = Vec::new();
    vault::spelling_words(text, |r| {
        let word = &text[r.clone()];
        if languages.accepts(language(word) == 1)
            && !matches!(word, "CheKakObs" | "CheKak" | "Obsidian")
            && !learned.contains(&word.to_lowercase())
            && !dictionaries[language(word)].check(word)
        {
            ranges.push(r);
        }
    });
    Ok(ranges)
}

pub(crate) fn learned(d: &Desk, cx: &mut App) {
    d.spelling_generation
        .set(d.spelling_generation.get().wrapping_add(1));
    if d.preferences_window.is_some() {
        cx.refresh_windows();
    }
    for t in d.tabs.iter().chain(d.linked_sources.values()) {
        t.e.update(cx, |e, cx| e.set_spell_checker(None, cx));
    }
    for p in d.split.iter().chain(d.grid.branches.iter().map(|(_, p)| p)) {
        p.mirror.update(cx, |e, cx| e.set_spell_checker(None, cx));
    }
}

pub(crate) fn correct(
    desk: &Desk,
    editor: &Entity<EditorState>,
    range: Range<usize>,
    original: &str,
    replacement: &str,
    w: &mut Window,
    cx: &mut App,
) -> Result<(), &'static str> {
    if desk
        .v
        .spelling_dictionary()
        .map_err(|_| "Cannot read the personal dictionary")?
        .contains(&original.to_lowercase())
    {
        learned(desk, cx);
        return Err("Word already learned. Refresh desktop_spelling");
    }
    if !editor.update(cx, |field, cx| {
        if !field.can_replace_exact_range(&range) || field.text().slice(range.clone()) != original {
            return false;
        }
        groups::reveal_selection(field, &range, cx);
        field.replace_exact_edit(range, replacement.into(), w, cx)
    }) {
        return Err("This range cannot be edited");
    }
    Ok(())
}

struct Checker(WeakEntity<Desk>, Arc<Vault>);
impl SpellChecker for Checker {
    fn misspelled_words(&self, _: &str, _: &App) -> Vec<Range<usize>> {
        // Only install results from the background worker for an exact rope.
        vec![]
    }
    fn guesses(&self, word: &str, _: &App) -> Vec<SharedString> {
        let mut out = vec![];
        if let Ok(dicts) = dictionaries() {
            dicts[language(word)].suggest(word, &mut out);
        }
        out.into_iter()
            .filter(|s| !s.is_empty() && !s.contains(['\n', '\r', '\0']))
            .take(8)
            .map(Into::into)
            .collect()
    }
    fn learn(&self, word: &str, cx: &mut App) {
        let desk = self.0.clone();
        let vault = self.1.clone();
        let word = word.to_owned();
        cx.defer(move |cx| {
            let _ = desk.update(cx, |d, cx| {
                if !Arc::ptr_eq(&d.v, &vault) {
                    return;
                }
                if let Err(message) = vault.learn_spelling(&word) {
                    d.status = message;
                }
                // Restore underlines even if the personal dictionary was busy.
                learned(d, cx);
                cx.notify();
            });
        });
    }
}

pub(super) fn attach(editor: &Entity<EditorState>, cx: &mut Context<Desk>) {
    let mut last = None;
    let mut task = None;
    cx.observe(editor, move |desk, e, cx| {
        let state = e.read(cx);
        if !desk.workspace.spellcheck || state.is_composing() {
            if last.take().is_some() {
                drop(task.take());
                e.update(cx, |field, cx| field.set_spell_checker(None, cx));
            }
            return;
        }
        let generation = (
            desk.spelling_generation.get(),
            desk.workspace.spelling_languages,
        );
        if let Some((old, version)) = &last
            && *version == generation
            && ropes_are_instances(old, state.text())
        {
            return;
        }
        let source = state.text().clone();
        last = Some((source.clone(), generation));
        let editor = e.downgrade();
        let vault = desk.v.clone();
        e.update(cx, |field, cx| field.set_spell_checker(None, cx));
        task = Some(cx.spawn(async move |desk, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(380))
                .await;
            let v = vault.clone();
            let text = source.clone();
            let found = cx
                .background_executor()
                .spawn(async move { scan(&v, generation.1, &text.to_string()) })
                .await;
            let _ = desk.update(cx, |d, cx| {
                if !d.workspace.spellcheck
                    || !Arc::ptr_eq(&d.v, &vault)
                    || generation != (d.spelling_generation.get(), d.workspace.spelling_languages)
                {
                    return;
                }
                let checker = Checker(cx.weak_entity(), vault);
                let _ = editor.update(cx, |field, cx| {
                    if !field.is_composing() && ropes_are_instances(field.text(), &source) {
                        match found {
                            Ok(ranges) => field.install_spelling(Rc::new(checker), ranges, cx),
                            Err(err) => d.status = err,
                        }
                    }
                });
                cx.notify();
            });
        }));
    })
    .detach();
    editor.update(cx, |_, cx| cx.notify());
}
