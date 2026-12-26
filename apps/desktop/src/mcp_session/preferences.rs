//! Expose only explicit settings. Never serialize the workspace, which contains paths and history.
use super::*;
use crate::settings::Setting;
use vault::Replacement;

struct Entry {
    key: &'static str,
    value: String,
    kind: Kind,
}

enum Kind {
    Toggle(Setting),
    Options(Vec<(&'static str, Setting)>),
    Font(u8),
    Width,
}

impl Entry {
    fn describe(&self) -> Value {
        let mut data = json!({"key":self.key,"value":self.value});
        match &self.kind {
            Kind::Toggle(_) => data["choices"] = json!(["true", "false"]),
            Kind::Options(values) => {
                data["choices"] = json!(values.iter().map(|(key, _)| key).collect::<Vec<_>>())
            }
            Kind::Font(_) => {
                data["minimum"] = json!(10);
                data["maximum"] = json!(32);
            }
            Kind::Width => {
                data["minimum"] = json!(440);
                data["maximum"] = json!(1440);
            }
        }
        data
    }

    fn change(self, value: &str) -> Option<Setting> {
        let number = || value.parse::<u16>().ok().filter(|n| n.to_string() == value);
        match self.kind {
            Kind::Toggle(action) => matches!(value, "true" | "false").then_some(action),
            Kind::Options(values) => values
                .into_iter()
                .find(|(key, _)| *key == value)
                .map(|(_, setting)| setting),
            Kind::Font(current) => number()
                .filter(|n| (10..=32).contains(n))
                .map(|n| Setting::Font(n as i8 - current as i8)),
            Kind::Width => number()
                .filter(|n| (440..=1440).contains(n))
                .map(Setting::SetWidth),
        }
    }
}

fn entries(d: &Desk) -> Vec<Entry> {
    use Setting::*;
    let a = &d.appearance;
    let p = &d.workspace;
    let mut list = Vec::new();
    for (key, current, action) in [
        ("light", a.light, Theme),
        ("monospace", a.mono, Mono),
        ("ribbon", a.ribbon, Ribbon),
        ("statusBar", a.status, Status),
        ("livePreview", p.live, Live),
        ("lineNumbers", p.numbers, Numbers),
        ("wrap", p.wrap, Wrap),
        ("syncScroll", p.sync_scroll, ScrollTogether),
        ("hardTabs", p.hard_tabs, Hard),
        ("readable", p.readable, Readable),
        ("inlineTitle", p.show_title(), InlineTitle),
        ("header", p.header, Header),
        ("recovery", p.recovery_enabled, Recovery),
        ("files", p.files_enabled, FilesView),
        ("search", p.search_enabled, VaultSearch),
        ("outgoing", p.outgoing, OutgoingLinks),
        ("backlinks", p.backlinks, BackLinks),
        ("documentBacklinks", p.document_backlinks, DocumentBacklinks),
        ("quickSwitcher", p.quick_switcher, QuickSwitcher),
        (
            "quickExistingOnly",
            p.quick_existing_only,
            QuickExistingOnly,
        ),
        ("quickAttachments", p.quick_attachments, QuickAttachments),
        ("workspaces", p.workspaces, Workspaces),
        ("graph", p.graph, GraphView),
        ("bases", p.bases, Bases),
        ("canvas", p.canvas, Canvas),
        ("wordCount", p.words, Words),
        ("tags", p.tags, Tags),
        ("palette", p.palette, Palette),
        ("recorder", p.recorder, Recorder),
        ("pairing", p.pairing, Pair),
        ("publish", p.publish, Publish),
        ("web", p.web, Web),
        ("slides", p.slides, Slides),
        ("composer", p.composer, Composer),
        ("slash", p.slash, Slash),
        ("pagePreview", p.page_preview, PagePreview),
        ("previewCtrl", p.preview_ctrl, PreviewCtrl),
        ("footnotes", p.footnotes, Footnotes),
        ("outline", p.outline, Outline),
        ("bookmarks", p.bookmarks_enabled, Bookmarks),
        ("properties", p.properties, Properties),
        ("randomNote", p.journal.random, RandomNote),
        ("uniqueNote", p.journal.unique, UniqueNote),
        ("daily", p.journal.daily, Daily),
        ("templates", p.journal.templates, Templates),
        ("markdownLinks", p.links.markdown, Wikilinks),
    ] {
        list.push(Entry {
            key,
            value: current.to_string(),
            kind: Kind::Toggle(action),
        });
    }
    let accent_name = |id: &'static str| if id.is_empty() { "default" } else { id };
    list.push(Entry {
        key: "accent",
        value: accent_name(accent::palette(a).id).into(),
        kind: Kind::Options(
            accent::PALETTES
                .iter()
                .map(|c| (accent_name(c.id), Accent(c.id)))
                .collect(),
        ),
    });
    list.push(Entry {
        key: "fontSize",
        value: a.font.to_string(),
        kind: Kind::Font(a.font),
    });
    list.push(Entry {
        key: "lineWidth",
        value: p.readable_width().to_string(),
        kind: Kind::Width,
    });
    list.push(Entry {
        key: "indent",
        value: p.indent.to_string(),
        kind: Kind::Options(vec![
            ("2", SetIndent(2)),
            ("4", SetIndent(4)),
            ("8", SetIndent(8)),
        ]),
    });
    list.push(Entry {
        key: "linkPath",
        value: format!("{:?}", p.links.path),
        kind: Kind::Options(vec![
            ("Shortest", SetLinkPath(vault::LinkPath::Shortest)),
            ("Relative", SetLinkPath(vault::LinkPath::Relative)),
            ("Vault", SetLinkPath(vault::LinkPath::Vault)),
        ]),
    });
    list.push(Entry {
        key: "extractReplacement",
        value: format!("{:?}", p.extract_replacement),
        kind: Kind::Options(vec![
            ("Link", SetReplacement(Replacement::Link)),
            ("Embed", SetReplacement(Replacement::Embed)),
            ("Empty", SetReplacement(Replacement::Empty)),
        ]),
    });
    list.push(Entry {
        key: "retention",
        value: format!("{:?}", p.retention),
        kind: Kind::Options(vec![
            ("Unlimited", SetRetention(vault::Retention::Unlimited)),
            ("Week", SetRetention(vault::Retention::Week)),
            ("Month", SetRetention(vault::Retention::Month)),
            ("Quarter", SetRetention(vault::Retention::Quarter)),
            ("Year", SetRetention(vault::Retention::Year)),
        ]),
    });
    list
}

pub(super) fn snapshot(d: &Desk) -> Value {
    json!({"settings":entries(d).iter().map(Entry::describe).collect::<Vec<_>>()})
}

pub(super) fn apply(d: &mut Desk, args: &Value, w: &mut Window, cx: &mut Context<Desk>) -> Reply {
    let get = |d: &Desk| {
        entries(d)
            .into_iter()
            .find(|e| args["key"] == e.key)
            .ok_or("Unknown preference")
    };
    let entry = get(d)?;
    if args["expected"] != entry.value {
        return Err("Preference changed. Read desktop_settings again.");
    }
    let value = args["value"].as_str().ok_or("Missing value")?;
    if value == entry.value {
        return Ok(json!({"changed":false,"setting":entry.describe()}));
    }
    let change = entry.change(value).ok_or("Unsupported preference value")?;
    if d.picker.is_some()
        || d.review.is_some()
        || d.move_progress.is_some()
        || d.recovery_in_progress()
        || d.tabs.iter().any(|t| t.e.read(cx).is_composing())
    {
        return Err("Finish current input, dialog or pending operation first");
    }
    d.change_setting(change, w, cx)
        .map_err(|_| "Preference rejected. Check pending edits and settings conflicts.")?;
    Ok(json!({"changed":true,"setting":get(d)?.describe()}))
}
