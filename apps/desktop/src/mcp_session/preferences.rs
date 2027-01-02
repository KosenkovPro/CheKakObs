//! Expose only explicit settings. Never serialize the workspace, which contains paths and history.
use super::*;
use crate::settings::{Scheme, Setting};
use vault::{Destination, Replacement};

struct Entry {
    key: &'static str,
    value: String,
    kind: Kind,
}

enum Kind {
    ColorTheme,
    Toggle(Setting),
    Options(Vec<(&'static str, Setting)>),
    Font,
    InterfaceZoom,
    LineHeight,
    Family(crate::fonts::Family),
    Width(bool),
    CursorMargin,
    Folder(Destination),
}

impl Entry {
    fn describe(&self, appearance: &vault::Appearance) -> Value {
        let mut data = json!({"key":self.key,"value":self.value});
        if self.key == "header" {
            let (size, weight, justify) = appearance
                .theme_colors
                .tasks(appearance.light)
                .file_header();
            let style = appearance.theme_colors.tasks(appearance.light);
            data["style"] = json!({"sizePx":size,"weight":weight,"justify":justify,"border":style.css("--file-header-border"),"borderWidthPx":style.file_header_border().map(|b| b.0)});
        }
        if self.key == "inlineTitle" {
            data["style"] = json!(
                appearance
                    .theme_colors
                    .tasks(appearance.light)
                    .inline_title(appearance.note_font())
            );
        }
        match &self.kind {
            Kind::ColorTheme => {
                let mut choices = vec!["default".to_owned()];
                let themes = appearance
                    .themes
                    .entries()
                    .map(|(name, version)| {
                        choices.push(format!("name:{name}"));
                        json!({"name":name, "version":version, "sourceBytes":appearance.themes.source_bytes(name)})
                    })
                    .collect::<Vec<_>>();
                data["choices"] = json!(choices);
                data["themes"] = json!(themes);
                data["scope"] = json!("application");
            }
            Kind::Toggle(_) => data["choices"] = json!(["true", "false"]),
            Kind::Options(values) => {
                if self.key == "automaticHistoryCleanup" {
                    data["permanentDeletion"] = json!(true);
                    data["requiresConfirmationToEnable"] = json!(true);
                }
                if self.key == "accent" {
                    data["custom"] = json!("#RRGGBB");
                }
                data["choices"] = json!(values.iter().map(|(key, _)| key).collect::<Vec<_>>())
            }
            Kind::Family(f) => {
                data["fontOrder"] = json!(f.order(appearance));
                data["effectiveFamily"] = json!(f.effective());
                data["themeVariable"] = json!(f.theme_key());
                data["themeFamilies"] = json!(
                    f.theme_faces(&appearance.theme_colors, appearance.light)
                        .collect::<Vec<_>>()
                );
                data["fallbacks"] = json!(f.fallbacks().fallback_list());
                data["reset"] = json!("default");
                data["installed"] =
                    json!(self.value == "default" || crate::fonts::resolve(&self.value).is_some());
            }
            Kind::InterfaceZoom => {
                let bounds = vault::Appearance::INTERFACE_ZOOM;
                data["minimum"] = json!(bounds.start());
                data["maximum"] = json!(bounds.end());
                data["reset"] = json!("100");
                data["unit"] = json!("percent");
            }
            Kind::LineHeight => {
                let bounds = vault::Appearance::LINE_HEIGHT;
                data["minimum"] = json!(bounds.start());
                data["maximum"] = json!(bounds.end());
                data["reset"] = json!("auto");
                data["unit"] = json!("percent");
                let theme = appearance.theme_colors.tasks(appearance.light);
                data["themeValue"] = json!(theme.css(vault::theme_colors::LINE_HEIGHT));
                data["effectivePercent"] = json!(
                    appearance
                        .note_line_height()
                        .map(|n| (n * 10000.).round() / 100.)
                );
                data["source"] = json!(if appearance.line_height_percent.is_some() {
                    "manual"
                } else if appearance.note_line_height().is_some() {
                    "theme"
                } else {
                    "default"
                });
            }
            Kind::Font => {
                let theme = appearance.theme_colors.tasks(appearance.light).text_size();
                data["themePx"] = json!(theme);
                data["source"] = json!(if appearance.manual_font().is_some() {
                    "manual"
                } else if theme.is_some() {
                    "theme"
                } else {
                    "default"
                });
                data["reset"] = json!("auto");
                data["minimum"] = json!(10);
                data["maximum"] = json!(32);
            }
            Kind::Folder(kind) => {
                data["examples"] = match kind {
                    Destination::Note => json!(["/", "./", "Notes"]),
                    Destination::Attachment => json!(["/", "./", "./Attachments", "Media"]),
                    Destination::Canvas | Destination::Web => json!(["/", "Projects/Archive"]),
                };
                data["maxBytes"] = json!(4096);
            }
            Kind::CursorMargin => {
                data["minimum"] = json!(0);
                data["maximum"] = json!(255);
                data["reset"] = json!("auto");
            }
            Kind::Width(automatic) => {
                data["marginsPx"] = json!(
                    appearance
                        .theme_colors
                        .tasks(appearance.light)
                        .file_margins(appearance.note_font())
                );
                data["foldingOffsetPx"] = json!(
                    appearance
                        .theme_colors
                        .tasks(appearance.light)
                        .folding_offset(f32::from(appearance.note_font()))
                );
                data["automatic"] = json!(automatic);
                data["reset"] = json!("auto");
                data["themeWidthCss"] = json!(
                    appearance
                        .theme_colors
                        .tasks(appearance.light)
                        .css("--file-line-width")
                );
                data["themeWidth"] = json!(
                    appearance
                        .theme_colors
                        .tasks(appearance.light)
                        .file_width(appearance.note_font())
                );
                data["minimum"] = json!(440);
                data["maximum"] = json!(1440);
            }
        }
        data
    }

    fn change(self, value: &str) -> Option<Setting> {
        let number = || value.parse::<u16>().ok().filter(|n| n.to_string() == value);
        match self.kind {
            Kind::ColorTheme if value == "default" => Some(Setting::SetColorTheme(String::new())),
            Kind::ColorTheme => value
                .strip_prefix("name:")
                .filter(|s| !s.is_empty())
                .map(|s| Setting::SetColorTheme(s.into())),
            Kind::Toggle(action) => matches!(value, "true" | "false").then_some(action),
            Kind::Options(_) if self.key == "accent" && accent::hex(value).is_some() => {
                Some(Setting::CustomAccent(value.to_owned()))
            }
            Kind::Options(values) => values
                .into_iter()
                .find(|(key, _)| *key == value)
                .map(|(_, setting)| setting),
            Kind::Family(f) => {
                let name = if value == "default" {
                    ""
                } else {
                    crate::fonts::resolve(value)?
                };
                Some(Setting::Family(f, name.to_owned()))
            }
            Kind::InterfaceZoom => number()
                .filter(|n| vault::Appearance::INTERFACE_ZOOM.contains(n))
                .map(Setting::InterfaceZoom),
            Kind::LineHeight if value == "auto" => Some(Setting::LineHeight(None)),
            Kind::LineHeight => number()
                .filter(|n| vault::Appearance::LINE_HEIGHT.contains(n))
                .map(|n| Setting::LineHeight(Some(n))),
            Kind::Font if value == "auto" => Some(Setting::SetFont(None)),
            Kind::Font => number()
                .filter(|n| (10..=32).contains(n))
                .map(|n| Setting::SetFont(Some(n as u8))),
            Kind::Folder(kind) => {
                let path = if matches!(kind, Destination::Canvas | Destination::Web) && value == "/"
                {
                    String::new()
                } else {
                    value.to_owned()
                };
                Some(Setting::SetDestination(kind, path))
            }
            Kind::CursorMargin if value == "auto" => Some(Setting::CursorMargin(None)),
            Kind::CursorMargin => number()
                .and_then(|n| u8::try_from(n).ok())
                .map(|n| Setting::CursorMargin(Some(n))),
            Kind::Width(_) if value == "auto" => Some(Setting::SetWidth(None)),
            Kind::Width(_) => number()
                .filter(|n| (440..=1440).contains(n))
                .map(|n| Setting::SetWidth(Some(n))),
        }
    }
}

fn entries(d: &Desk) -> Vec<Entry> {
    use Setting::*;
    use vault::pair::MediaKind;
    let a = &d.appearance;
    let p = &d.workspace;
    let mut list = Vec::new();
    for (key, current, action) in [
        ("light", a.light, Theme),
        ("monospace", a.mono, Mono),
        ("fontWheel", a.font_wheel, FontWheel),
        ("pdfAdaptTheme", a.pdf_adapt_theme, PdfAdaptTheme),
        ("ribbon", d.ribbon_shown(), Ribbon),
        ("statusBar", a.status, Status),
        (
            "mainWindowTitle",
            !a.hide_main_window_title,
            MainWindowTitle,
        ),
        ("livePreview", p.live, Live),
        ("lineNumbers", p.numbers, Numbers),
        ("indentGuides", p.show_indent_guides(), IndentGuides),
        ("showWhitespace", p.show_whitespace, Whitespace),
        ("scrollPastEnd", p.allow_scroll_past_end(), ScrollPastEnd),
        ("wrap", p.wrap, Wrap),
        ("strictLineBreaks", p.strict_line_breaks, StrictLineBreaks),
        ("syncScroll", p.sync_scroll, ScrollTogether),
        ("hardTabs", p.hard_tabs, Hard),
        ("autoClose", p.auto_close, AutoClose),
        ("spellcheck", p.spellcheck, Spellcheck),
        ("foldHeading", p.folding().headings, FoldHeading),
        ("foldIndent", p.folding().indents, FoldIndent),
        ("vimMode", p.vim_mode, Vim),
        ("smartLists", p.smart_lists_enabled(), SmartLists),
        ("autoConvertHtml", p.convert_html(), ConvertHtml),
        ("autoPairMarkdown", p.pair_markdown(), PairMarkdown),
        ("autoSurround", p.auto_surround, AutoSurround),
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
        ("showOtherFiles", p.show_other_files, ShowOtherFiles),
        ("workspaces", p.workspaces, Workspaces),
        ("graph", p.graph, GraphView),
        ("bases", p.bases, Bases),
        ("canvas", p.canvas, Canvas),
        ("wordCount", p.words, Words),
        ("tags", p.tags, Tags),
        ("palette", p.palette, Palette),
        ("recorder", p.recorder, Recorder),
        ("pairing", p.pairing, Pair),
        (
            "pairImages",
            !p.pair_selection.disabled.contains(&MediaKind::Image),
            PairMedia(MediaKind::Image),
        ),
        (
            "pairPdf",
            !p.pair_selection.disabled.contains(&MediaKind::Pdf),
            PairMedia(MediaKind::Pdf),
        ),
        (
            "pairAudio",
            !p.pair_selection.disabled.contains(&MediaKind::Audio),
            PairMedia(MediaKind::Audio),
        ),
        (
            "pairVideo",
            !p.pair_selection.disabled.contains(&MediaKind::Video),
            PairMedia(MediaKind::Video),
        ),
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
    if d.v.name().is_some()
        && let Ok(enabled) = d.v.auto_links()
    {
        list.push(Entry {
            key: "alwaysUpdateLinks",
            value: enabled.to_string(),
            kind: Kind::Toggle(Links(enabled)),
        });
    }
    list.push(Entry {
        key: "spellcheckLanguages",
        value: p.spelling_languages.key().into(),
        kind: Kind::Options(
            vault::SpellingLanguages::ALL
                .into_iter()
                .map(|language| (language.key(), SpellingLanguages(language)))
                .collect(),
        ),
    });
    list.push(Entry {
        key: "colorTheme",
        value: if !a.themes.active().is_empty() {
            format!("name:{}", a.themes.active())
        } else if a.theme_base().is_empty() {
            "default".into()
        } else {
            "custom".into()
        },
        kind: Kind::ColorTheme,
    });
    list.push(Entry {
        key: "theme",
        value: Scheme::current(a).key().into(),
        kind: Kind::Options(
            [Scheme::System, Scheme::Light, Scheme::Dark]
                .into_iter()
                .map(|scheme| (scheme.key(), SetScheme(scheme)))
                .collect(),
        ),
    });
    list.push(Entry {
        key: "language",
        value: a.language.key().into(),
        kind: Kind::Options(
            [vault::UiLanguage::Ru, vault::UiLanguage::En]
                .into_iter()
                .map(|language| (language.key(), Language(language)))
                .collect(),
        ),
    });
    list.push(Entry {
        key: "defaultView",
        value: p.default_view.key().into(),
        kind: Kind::Options(
            [
                vault::DefaultView::Edit,
                vault::DefaultView::Read,
                vault::DefaultView::Inherit,
            ]
            .into_iter()
            .map(|mode| (mode.key(), DefaultView(mode)))
            .collect(),
        ),
    });
    list.push(Entry {
        key: "propertiesInDocument",
        value: p.property_display.key().into(),
        kind: Kind::Options(
            [
                vault::PropertyDisplay::Visible,
                vault::PropertyDisplay::Hidden,
                vault::PropertyDisplay::Source,
            ]
            .into_iter()
            .map(|mode| (mode.key(), DocumentProperties(mode)))
            .collect(),
        ),
    });
    for f in crate::fonts::Family::ALL {
        let name = f.current(a);
        list.push(Entry {
            key: f.key(),
            value: if name.is_empty() {
                "default".into()
            } else {
                name.into()
            },
            kind: Kind::Family(f),
        });
    }
    let accent_name = |id: &'static str| if id.is_empty() { "default" } else { id };
    list.push(Entry {
        key: "accent",
        value: if accent::hex(&a.accent).is_some() {
            a.accent.clone()
        } else {
            accent_name(accent::palette(a).id).into()
        },
        kind: Kind::Options(
            accent::PALETTES
                .iter()
                .map(|c| (accent_name(c.id), Accent(c.id)))
                .collect(),
        ),
    });
    list.push(Entry {
        key: "fontSize",
        value: a.note_font().to_string(),
        kind: Kind::Font,
    });
    list.push(Entry {
        key: "interfaceZoomPercent",
        value: a.interface_zoom().to_string(),
        kind: Kind::InterfaceZoom,
    });
    list.push(Entry {
        key: "lineHeightPercent",
        value: a
            .line_height_percent
            .map_or_else(|| "auto".into(), |n| n.to_string()),
        kind: Kind::LineHeight,
    });
    list.push(Entry {
        key: "lineWidth",
        value: p.effective_line_width(a).to_string(),
        kind: Kind::Width(p.line_width.is_none()),
    });
    list.push(Entry {
        key: "cursorMargin",
        value: p
            .cursor_margin
            .map_or_else(|| "auto".into(), |n| n.to_string()),
        kind: Kind::CursorMargin,
    });
    list.push(Entry {
        key: "indent",
        value: p.indent.to_string(),
        kind: Kind::Options(vec![
            ("1", SetIndent(1)),
            ("2", SetIndent(2)),
            ("3", SetIndent(3)),
            ("4", SetIndent(4)),
            ("5", SetIndent(5)),
            ("6", SetIndent(6)),
            ("7", SetIndent(7)),
            ("8", SetIndent(8)),
        ]),
    });
    for kind in Destination::ALL {
        let path = kind.path(p);
        list.push(Entry {
            key: kind.key(),
            value: if path.is_empty() {
                "/".into()
            } else {
                path.to_owned()
            },
            kind: Kind::Folder(kind),
        });
    }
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
        key: "snapshotIntervalMinutes",
        value: p.snapshot_interval.minutes().to_string(),
        kind: Kind::Options(
            vault::SnapshotInterval::OPTIONS
                .into_iter()
                .map(|(key, value)| (key, SnapshotInterval(value)))
                .collect(),
        ),
    });
    let mut choices = vec![("Off", AutoRetention(None))];
    if p.recovery_enabled && p.retention != vault::Retention::Unlimited {
        let label = match p.retention {
            vault::Retention::Week => "Week",
            vault::Retention::Month => "Month",
            vault::Retention::Quarter => "Quarter",
            vault::Retention::Year => "Year",
            vault::Retention::Unlimited => unreachable!(),
        };
        choices.push((label, AutoRetention(Some(p.retention))));
    }
    list.push(Entry {
        key: "automaticHistoryCleanup",
        value: p
            .automatic_expiry()
            .map_or_else(|| "Off".to_owned(), |period| format!("{period:?}")),
        kind: Kind::Options(choices),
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

pub(super) fn callout_icons(args: &Value) -> Reply {
    use vault::theme_colors::LucideIcon;
    let query = args["query"]
        .as_str()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let query = query.strip_prefix("lucide-").unwrap_or(&query);
    let offset =
        usize::try_from(args["offset"].as_u64().unwrap_or(0)).map_err(|_| "Invalid offset")?;
    let icons = LucideIcon::ALL
        .iter()
        .filter(|i| {
            query.split_ascii_whitespace().all(|term| {
                i.name().contains(term) || i.tags().iter().any(|tag| tag.contains(term))
            })
        })
        .collect::<Vec<_>>();
    let total = icons.len();
    if offset > total {
        return Err("Invalid offset");
    }
    let end = (offset + 32).min(total);
    let items = icons[offset..end]
        .iter()
        .map(|i| {
            json!({
                "name":i.name(),"css":format!("lucide-{}",i.name()),"tags":i.tags()
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({"items":items,"total":total,"offset":offset,"nextOffset":(end<total).then_some(end)}))
}

pub(super) fn fonts(args: &Value) -> Reply {
    let names = crate::fonts::matching(args["query"].as_str().unwrap_or(""));
    let total = names.len();
    let offset =
        usize::try_from(args["offset"].as_u64().unwrap_or(0)).map_err(|_| "Invalid offset")?;
    if offset > total {
        return Err("Invalid offset");
    }
    let end = (offset + 32).min(total);
    Ok(
        json!({"items":&names[offset..end],"total":total,"offset":offset,"next":(end<total).then_some(end)}),
    )
}

pub(super) fn snapshot(d: &Desk, cx: &App) -> Value {
    let counts = crate::command_modules::counts(d);
    let rows = entries(d)
        .into_iter()
        .map(|entry| {
            let mut row = entry.describe(&d.appearance);
            if entry.key == "automaticHistoryCleanup" {
                row["running"] = json!(d.history_expiry.running());
                row["lastRun"] = d.history_expiry.report.as_ref().map_or(Value::Null, |result| match result {
                    Ok(r) => json!({"removed":r.removed,"bytes":r.bytes,"skipped":r.skipped}),
                    Err(_) => json!({"interrupted":true}),
                });
            }
            if let Kind::Toggle(setting) = &entry.kind
                && let Some(owner) = setting.owner()
            {
                let stats=counts.get(owner.setting()).copied().unwrap_or_default();
                row["coreModule"] = json!({
                    "title":owner.title(d.appearance.language),
                    "setting":owner.setting(),"importId":owner.import_id(),
                    "enabled":owner.active(&d.workspace),
                    "commandCount":stats.total,"assignedCount":stats.assigned,"customCount":stats.custom,
                    "conflictCount":stats.conflicts,"disabledCount":stats.disabled,
                    "shortcutFilter":format!("module:{}",owner.setting()),
                });
                use crate::settings::file_modules::Kind as FileModule;
                if matches!(setting, Setting::Canvas) {
                    row["coreModule"]["onDisable"] = FileModule::Canvas.report(d, cx);
                } else if matches!(setting, Setting::Bases) {
                    row["coreModule"]["onDisable"] = FileModule::Bases.report(d, cx);
                } else if matches!(setting, Setting::Web) {
                    let (pages, windows) = d.network_page_count();
                    row["coreModule"]["onDisable"] =
                        json!({"pages":pages,"detached":windows,"preservesLocalVideo":true});
                }
            }
            row
        })
        .collect::<Vec<_>>();
    json!({"settings":rows})
}

pub(super) fn search_exclusions(
    d: &mut Desk,
    name: &str,
    args: &Value,
    cx: &mut Context<Desk>,
) -> Reply {
    if d.v.name().is_none() {
        return Err("Open a vault first");
    }
    let write = name == "desktop_set_search_exclusions";
    let saved = &d.workspace.search.excluded;
    let proposed = match args.get("rules") {
        Some(Value::String(s)) => s,
        None if !write => saved,
        _ => return Err("Supply rules as one string"),
    };
    if proposed
        .chars()
        .any(|c| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
    {
        return Err("Use a single line without control characters");
    }
    let rules = vault::Exclusions::parse(proposed)
        .map_err(|_| "Invalid paths, unsupported regex or more than 8192 UTF-8 bytes")?;
    let token = digest_hex(
        &json!([
            "search-exclusions/v1",
            format!("{:p}", Arc::as_ptr(&d.vault_session)),
            saved,
            proposed
        ])
        .to_string(),
    );
    let changed = saved != proposed;
    if write {
        if args["token"] != token || args["reviewed"] != true {
            return Err("Preview the same rules again and confirm reviewed=true");
        }
        if d.preferences_pending
            || d.preferences_window.is_some()
            || d.mcp_dialog_open()
            || d.recovery_in_progress()
            || d.q.read(cx).is_composing()
        {
            return Err("Finish input and close settings or active dialogs first");
        }
        let raw = proposed.clone();
        d.apply_exclusions(raw, cx)
            .map_err(|_| "Cannot save exclusions. Refresh settings")?;
        return Ok(json!({"changed":changed,"saved":d.workspace.search.excluded}));
    }
    let mut preview = json!({"saved":saved,"rules":proposed,"changed":changed,"token":token});
    if let Some(path) = args.get("path") {
        let path = path
            .as_str()
            .filter(|s| vault::Exclusions::valid_sample(s))
            .ok_or("Expected a vault-relative sample path")?;
        let matches = rules.matching_rules(path);
        preview["excluded"] = json!(!matches.is_empty());
        preview["matchingRules"] = json!(matches);
    }
    Ok(preview)
}

pub(super) fn pair_exclusions(d: &Desk, args: &Value) -> Reply {
    if d.v.name().is_none() {
        return Err("Open a vault first");
    }
    let scope = &d.workspace.pair_selection;
    let mut result =
        json!({"folders":scope.excluded,"files":scope.excluded_files,"disabled":scope.disabled});
    let mut rules = scope.clone();
    if let Some(value) = args.get("previewFolders") {
        rules.excluded = value
            .as_str()
            .ok_or("Expected previewFolders text")?
            .trim()
            .to_owned();
    }
    if let Some(value) = args.get("previewFiles") {
        rules.excluded_files = value
            .as_str()
            .ok_or("Expected previewFiles text")?
            .trim()
            .to_owned();
    }
    if args.get("previewFolders").is_some() || args.get("previewFiles").is_some() {
        rules.folders().map_err(|_| "Invalid previewFolders")?;
        rules.files().map_err(|_| "Invalid previewFiles")?;
        result["preview"] = json!({"folders":rules.excluded,"files":rules.excluded_files});
    }
    for field in ["before", "after"] {
        if let Some(value) = args.get(field) {
            let path = value.as_str().ok_or("Expected a relative file path")?;
            let status = rules
                .path_status(path)
                .map_err(|_| "Check relative file path and exclusion lists")?;
            result[field] = json!({"path":path,"localStatus":status});
        }
    }
    Ok(result)
}

pub(super) fn set_pair_exclusions(d: &mut Desk, args: &Value, cx: &mut Context<Desk>) -> Reply {
    if d.v.name().is_none()
        || d.preferences_pending
        || d.preferences_window.is_some()
        || d.mcp_dialog_open()
        || d.background_pair().is_some()
        || d.recovery_in_progress()
    {
        return Err(
            "Open a vault and close settings, sync (including background) and other dialogs first",
        );
    }
    let scope = &d.workspace.pair_selection;
    if args["expectedFolders"] != scope.excluded || args["expectedFiles"] != scope.excluded_files {
        return Err("Sync exclusions changed. Refresh desktop_pair_exclusions");
    }
    let folders = args["folders"].as_str().ok_or("Missing folders")?;
    let files = args["files"].as_str().ok_or("Missing files")?;
    let changed = folders.trim() != scope.excluded || files.trim() != scope.excluded_files;
    d.save_pair_exclusions(folders, files, cx)
        .map_err(|_| "Cannot save exclusions. Check relative paths, wait for sync in other windows and refresh desktop_pair_exclusions")?;
    let scope = &d.workspace.pair_selection;
    Ok(
        json!({"changed":changed,"pairExclusions":{"folders":scope.excluded,"files":scope.excluded_files}}),
    )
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
    if entry.key == "automaticHistoryCleanup"
        && value != "Off"
        && args["confirmAutomaticDeletion"] != true
    {
        return Err(
            "Confirm permanent deletion of expired snapshots with confirmAutomaticDeletion=true",
        );
    }
    // Choosing the same note face also turns off the monospace override.
    let replacing_order = if let Kind::Family(f) = &entry.kind {
        let order = f.order(&d.appearance);
        if (!order.is_empty() || args.get("expectedOrder").is_some())
            && args["expectedOrder"] != json!(order)
        {
            return Err(
                "Supply the current fontOrder from desktop_settings as expectedOrder before replacing a font list.",
            );
        }
        !order.is_empty()
    } else {
        false
    };
    let unchanged = if matches!(entry.kind, Kind::Width(true))
        || (matches!(entry.kind, Kind::Font) && d.appearance.manual_font().is_none())
    {
        value == "auto"
    } else {
        value == entry.value
    };
    if unchanged
        && !replacing_order
        && !(matches!(entry.kind, Kind::Family(crate::fonts::Family::Text)) && d.appearance.mono)
    {
        return Ok(json!({"changed":false,"setting":entry.describe(&d.appearance)}));
    }
    let change = entry.change(value).ok_or("Unsupported preference value")?;
    if d.picker.is_some()
        || d.review.is_some()
        || d.move_progress.is_some()
        || d.recovery_in_progress()
        || d.tabs
            .iter()
            .chain(d.linked_sources.values())
            .any(|t| t.e.read(cx).is_composing())
    {
        return Err("Finish current input, dialog or pending operation first");
    }
    d.change_setting(change, w, cx)
        .map_err(|_| "Preference rejected. Check pending edits and settings conflicts.")?;
    Ok(json!({"changed":true,"setting":get(d)?.describe(&d.appearance)}))
}

// Items, diagnostics and the normalized stylesheet have independent cursors.
// Preserve the original single response for smaller themes.
fn css_page(mut report: Value, args: &Value, token: &str) -> Reply {
    if (args.get("pageToken").is_some()
        || ["offset", "issueOffset", "cssOffset"]
            .iter()
            .any(|k| args[*k].as_u64().unwrap_or(0) != 0))
        && args["pageToken"] != token
    {
        return Err("CSS report expired. Start again without pageToken or offsets");
    }
    report["pageToken"] = json!(token);
    for (field, cursor, total, next) in [
        ("items", "offset", "total", "nextOffset"),
        ("issues", "issueOffset", "issueCount", "nextIssueOffset"),
    ] {
        if report.get(field).is_none() {
            continue;
        }
        let Value::Array(rows) = report[field].take() else {
            return Err("Missing CSS report rows");
        };
        let count = rows.len();
        let start = args[cursor].as_u64().unwrap_or(0) as usize;
        if start > count {
            return Err("Invalid CSS report offset");
        }
        let (page, more) = record_page(args, start, count, rows.into_iter().skip(start))?;
        report[field] = Value::Array(page);
        report[cursor] = json!(start);
        report[total] = json!(count);
        report[next] = json!(more);
    }
    if report.get("css").is_some() {
        let Value::String(css) = report["css"].take() else {
            return Err("Missing CSS export");
        };
        let start = args["cssOffset"].as_u64().unwrap_or(0) as usize;
        if !css.is_char_boundary(start) {
            return Err("Invalid CSS byte offset");
        }
        let end = css.floor_char_boundary((start + 32768).min(css.len()));
        report["css"] = json!(&css[start..end]);
        report["cssOffset"] = json!(start);
        report["cssBytes"] = json!(css.len());
        report["nextCssOffset"] = json!((end < css.len()).then_some(end));
        report["cssSha256"] = json!(digest_hex(&css));
    }
    Ok(report)
}

pub(super) fn css_colors(d: &Desk, args: &Value) -> Reply {
    use vault::theme_colors::{keys, supports_alpha};
    let catalog = &d.appearance.themes;
    let selected = args
        .get("themeName")
        .map(|v| v.as_str().ok_or("Expected themeName text"))
        .transpose()?;
    let colors = match selected {
        Some(name) => catalog.colors(name).ok_or("Unknown installed theme")?,
        None => &d.appearance.theme_colors,
    };
    let theme = json!({
        "name": selected.unwrap_or(catalog.active()),
        "version": catalog.version(selected.unwrap_or(catalog.active())),
        "activeName": catalog.active(),
        "layer": if selected.is_some() { "installed" } else { "effective" }
    });
    let mut items=keys().chain(colors.callout_keys()).map(|name|{
        let hex=|light|colors.get(light,name).map(|c|format!("#{c:08x}"));
        let mut item=json!({"variable":name,"alpha":supports_alpha(name),"light":hex(true),"dark":hex(false)});
        if let Some((selector, property))=name.split_once(" / ") {
            item["selector"]=json!(selector);
            item["property"]=json!(property);
        }
        item
    }).collect::<Vec<_>>();
    let mut borders = colors.callout_style_keys(colors);
    borders.extend(vault::theme_colors::CALLOUT_STYLE_KEYS);
    for key in borders {
        let light_icon = colors.light_callouts.icon_rule(key);
        let dark_icon = colors.dark_callouts.icon_rule(key);
        let svg = matches!(&light_icon, Some(vault::theme_colors::CalloutIcon::Svg(_)))
            || matches!(&dark_icon, Some(vault::theme_colors::CalloutIcon::Svg(_)));
        let kind = if svg {
            "calloutIcon"
        } else if key.ends_with("-icon") {
            "lucideIcon"
        } else if key.ends_with("-opacity") {
            "opacity"
        } else {
            "borderWidths"
        };
        let mut item = json!({"variable":key,"kind":kind,
            "light":colors.light_callouts.css(key),"dark":colors.dark_callouts.css(key)});
        if key.ends_with("-icon") {
            item["lightIcon"] = json!(light_icon.as_ref().map(|i| i.name()));
            item["darkIcon"] = json!(dark_icon.as_ref().map(|i| i.name()));
        }
        if let Some((selector, property)) = key.split_once(" / ") {
            item["selector"] = json!(selector);
            item["property"] = json!(property);
        }
        items.push(item);
    }
    for key in vault::theme_colors::FONT_KEYS {
        items.push(json!({"variable":key,"kind":"fontFamily",
            "light":colors.font_css(true,key),"dark":colors.font_css(false,key)}));
    }
    for key in vault::theme_colors::TASK_KEYS {
        let kind = match key {
            vault::theme_colors::LINE_HEIGHT | vault::theme_colors::TITLE_HEIGHT => "lineHeight",
            key if vault::theme_colors::HEADING_HEIGHTS.contains(&key) => "lineHeight",
            vault::theme_colors::TITLE_STYLE | "--blockquote-font-style" => "fontStyle",
            vault::theme_colors::TITLE_WEIGHT | "--file-header-font-weight" => "fontWeight",
            "--file-header-justify" => "alignment",
            "--bold-modifier" => "fontWeightDelta",
            key if vault::theme_colors::FONT_WEIGHTS.contains(&key) => "fontWeight",
            key if vault::theme_colors::HEADING_WEIGHTS.contains(&key) => "fontWeight",
            key if vault::theme_colors::HEADING_STYLES.contains(&key) => "fontStyle",
            vault::theme_colors::DECORATION => "decoration",
            vault::theme_colors::NUMBERED => "numbering",
            "--file-margins" | "--nav-item-padding" | "--nav-item-parent-padding" => "padding",
            "--status-bar-border-width" => "borderWidths",
            "--status-bar-radius" => "radii",
            "--status-bar-position" => "position",
            "--nav-item-weight"
            | "--nav-item-weight-hover"
            | "--nav-item-weight-active"
            | "--nav-heading-weight"
            | "--nav-heading-weight-hover" => "fontWeight",
            vault::theme_colors::BULLET_BORDER | "--file-header-border" => "border",
            vault::theme_colors::BULLET_TRANSFORM => "transform",
            _ => "length",
        };
        items.push(json!({"variable":key,"kind":kind,
            "light":colors.light_tasks.css(key),"dark":colors.dark_tasks.css(key)}));
    }
    let css = colors.to_css();
    let snippets = crate::settings::css::snippet_report(if selected.is_some() {
        None
    } else {
        d.appearance.css_snippets.as_ref()
    });
    let token = digest_hex(&format!(
        "css-export/{:p}/{}/{}/{}/{}",
        Arc::as_ptr(&d.vault_session),
        d.appearance.light,
        theme,
        css,
        snippets
    ));
    let support = json!({"maxSources":vault::theme_colors::MAX_SOURCES,"maxBytes":vault::theme_colors::MAX_BYTES,
        "orderedSources":true,"media":["screen","all","prefers-color-scheme"],"desktop":true,
        "isWin":cfg!(windows),"isMac":cfg!(target_os="macos"),"isLinux":cfg!(target_os="linux"),
        "platformClass":vault::theme_colors::PLATFORM_CLASS,"outputColorSpace":"srgb","loadsExternalResources":false});
    css_page(
        json!({"scope":"allVaults","import":support,"theme":theme,"snippets":snippets,"css":css,"active":if d.appearance.light{"light"}else{"dark"},"items":items}),
        args,
        &token,
    )
}

pub(super) enum CssRequest {
    Report(Value),
    Apply(Box<crate::settings::css::Review>),
}

pub(super) fn prepare_css(
    baseline: &crate::settings::css::Baseline,
    name: &str,
    args: &Value,
    source: Option<&str>,
) -> Result<CssRequest, &'static str> {
    use crate::settings::css::{Operation, Review};
    let batch = if let Some(value) = args.get("sources") {
        if args.get("source").is_some() || args.get("transferToken").is_some() {
            return Err("Supply only one of source, sources or transferToken");
        }
        let items = value
            .as_array()
            .filter(|a| (1..=vault::theme_colors::MAX_SOURCES).contains(&a.len()))
            .ok_or("Expected 1 to 32 ordered CSS sources")?;
        items
            .iter()
            .map(|s| {
                s.as_str()
                    .filter(|v| !v.is_empty())
                    .ok_or("Expected CSS text")
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        Vec::new()
    };
    let sources = if batch.is_empty() {
        source.as_slice()
    } else {
        batch.as_slice()
    };
    let theme_op = matches!(
        args["operation"].as_str(),
        Some("themeInstall" | "themeRemove" | "themeSelect")
    );
    if !theme_op && (args.get("themeName").is_some() || args.get("themeVersion").is_some()) {
        return Err("Theme parameters require themeInstall, themeSelect or themeRemove");
    }
    let plan = if args["operation"] == "snippets" {
        if let Some(names) = args.get("snippetNames") {
            if ["snippetAction", "snippetIndex", "snippetRevision"]
                .iter()
                .any(|k| args.get(k).is_some())
            {
                return Err("Do not combine snippetNames with a row operation");
            }
            let names = names
                .as_array()
                .filter(|v| !v.is_empty() && v.len() == sources.len())
                .ok_or("Supply one .css name per source in snippetNames")?;
            let files = names
                .iter()
                .zip(sources)
                .map(|(name, text)| {
                    Ok((
                        name.as_str().ok_or("Expected CSS file name")?.to_owned(),
                        (*text).to_owned(),
                    ))
                })
                .collect::<Result<Vec<_>, &'static str>>()?;
            Review::add_snippets(baseline, files)?
        } else {
            if !sources.is_empty() || args.get("source").is_some() {
                return Err("Use snippetNames with CSS text");
            }
            let change = if args["snippetAction"] == "recalculate" {
                if args.get("snippetIndex").is_some() || args.get("transferToken").is_some() {
                    return Err("Recalculate uses the whole saved set without a source or index");
                }
                None
            } else {
                let action = serde_json::from_value(args["snippetAction"].clone())
                    .map_err(|_| "Expected snippetAction")?;
                let index = args["snippetIndex"]
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .ok_or("Expected snippetIndex")?;
                Some((index, action))
            };
            let revision = args["snippetRevision"]
                .as_str()
                .ok_or("Supply snippets.revision from desktop_css_colors")?;
            Review::change_snippet(baseline, change, Some(revision))?
        }
    } else {
        if [
            "snippetNames",
            "snippetAction",
            "snippetIndex",
            "snippetRevision",
        ]
        .iter()
        .any(|k| args.get(k).is_some())
        {
            return Err("Snippet parameters require operation snippets");
        }
        if theme_op {
            let theme = args["themeName"].as_str().ok_or("Supply themeName")?;
            if args["operation"] == "themeInstall" {
                let version = args
                    .get("themeVersion")
                    .map(|v| v.as_str().ok_or("Expected themeVersion text"))
                    .transpose()?;
                if !batch.is_empty() || source.is_none() || theme.is_empty() {
                    return Err("Supply themeName and one CSS source or transferToken");
                }
                Review::catalog_edit(baseline, theme, source, version, false)?
            } else {
                if !sources.is_empty()
                    || ["source", "transferToken", "themeVersion"]
                        .iter()
                        .any(|key| args.get(key).is_some())
                {
                    return Err("Use only themeName for selection or removal");
                }
                Review::catalog_edit(
                    baseline,
                    theme,
                    None,
                    None,
                    args["operation"] == "themeRemove",
                )?
            }
        } else {
            let operation = match (args["operation"].as_str(), sources.is_empty()) {
                (Some("replace"), false) => Operation::Replace,
                (Some("merge"), false) => Operation::Merge,
                (Some("reset"), true) if args.get("source").is_none() => Operation::Reset,
                _ => return Err("Use replace or merge with CSS, or reset without CSS"),
            };
            Review::build_sources(baseline, operation, sources)?
        }
    };
    let mut token = plan.token();
    if let Some(transfer) = args["transferToken"].as_str() {
        token = digest_hex(&format!("css-transfer/{transfer}/{token}"));
    }
    if name == "desktop_preview_css_colors" {
        let mut report = plan.describe();
        if let Some(catalog) = plan.catalog_preview() {
            report["catalog"] = catalog;
            report["operation"] = args["operation"].clone();
        }
        report["treeStyle"] = plan.tree_preview();
        report["statusBarStyle"] = plan.status_preview();
        if !report["token"].is_null() {
            report["token"] = json!(token)
        }
        report["sourceBytes"] = json!(source.map(str::len));
        report["sourceSha256"] = json!(source.map(digest_hex));
        if !batch.is_empty() {
            report["sourceBytes"] = json!(batch.iter().map(|s| s.len()).sum::<usize>());
            report["orderedSourceSha256"] =
                json!(batch.iter().map(|s| digest_hex(s)).collect::<Vec<_>>());
        }
        let page_token = digest_hex(&format!("css-report/{token}"));
        return css_page(report, args, &page_token).map(CssRequest::Report);
    }
    if plan.discards_snippets() && args["discardSnippets"] != true {
        return Err(
            "Applying this static profile removes stored snippets. Confirm discardSnippets=true",
        );
    }
    if !plan.changed() || args["reviewed"] != true || args["token"] != token {
        return Err("Review the current changes for all vaults first");
    }
    Ok(CssRequest::Apply(Box::new(plan)))
}

impl CssRequest {
    pub(super) fn finish(self, d: &mut Desk, w: &mut Window, cx: &mut Context<Desk>) -> Reply {
        match self {
            Self::Report(value) => Ok(value),
            Self::Apply(plan) => {
                d.change_setting(Setting::ImportColors(plan), w, cx)
                    .map_err(|_| "Finish pending operations and review styles again")?;
                Ok(json!({"applied":true,"scope":"allVaults"}))
            }
        }
    }
}

pub(super) fn appearance(
    d: &mut Desk,
    name: &str,
    args: &Value,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> Reply {
    let source = args["source"]
        .as_str()
        .ok_or("Supply appearance.json text")?;
    let mut plan = crate::settings::appearance_import::Plan::build(d, source)?;
    if let Some(only) = args.get("only") {
        plan.select(only)?;
    }
    if name == "desktop_preview_appearance" {
        return Ok(plan.describe());
    }
    let count = plan.count();
    if count == 0 || args["reviewed"] != true || args["token"] != plan.token() {
        return Err("Review a nonempty selection for all vaults first");
    }
    d.change_setting(Setting::ImportAppearance(Box::new(plan)), w, cx)
        .map_err(|_| "Finish pending operations and review appearance again")?;
    Ok(json!({"applied":count,"scope":"allVaults"}))
}

pub(super) fn property_types(
    d: &mut Desk,
    name: &str,
    args: &Value,
    cx: &mut Context<Desk>,
) -> Reply {
    let source = args["source"].as_str().ok_or("Supply types.json text")?;
    let mut plan = crate::settings::type_import::Plan::build(d, source)?;
    if let Some(only) = args.get("only") {
        let mut keys = std::collections::BTreeSet::new();
        for entry in only.as_array().ok_or("Expected property names")? {
            if !keys.insert(entry.as_str().ok_or("Expected property name")?) {
                return Err("Duplicate selection");
            }
        }
        for r in &mut plan.preview.0 {
            r.selected = r.selectable() && keys.remove(r.name.as_str());
        }
        if !keys.is_empty() {
            return Err("Use exact selectable names only");
        }
    }
    let count = plan.preview.count();
    let token = plan.token();
    if name == "desktop_import_property_types" {
        if count == 0 || args["reviewed"] != true || args["token"] != token {
            return Err("Review a nonempty selection first");
        }
        plan.apply(d, cx)
            .map_err(|_| "Enable properties, finish pending operations and preview again")?;
        return Ok(json!({"applied":count}));
    }
    let offset = match args.get("offset") {
        None => 0,
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or("Expected offset")?,
    };
    let total = plan.preview.0.len();
    if offset > total || offset != 0 && args["token"] != token {
        return Err("Refresh property types preview");
    }
    let end = (offset + 32).min(total);
    let items=plan.preview.0[offset..end].iter().map(|r|json!({
        "name":r.name,"before":r.before,"after":r.after,"selectable":r.selectable(),"selected":r.selected,
        "status":if r.after.is_none(){"unsupported"}else if !r.selectable(){"unchanged"}else if r.selected{"change"}else{"excluded"}
    })).collect::<Vec<_>>();
    Ok(
        json!({"items":items,"total":total,"offset":offset,"next":(end<total).then_some(end),"changes":count,"token":token,"enabled":d.workspace.properties}),
    )
}

pub(super) fn import(
    d: &mut Desk,
    name: &str,
    args: &Value,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> Reply {
    let modules = matches!(
        name,
        "desktop_preview_core_plugins" | "desktop_import_core_plugins"
    );
    let source = args["source"].as_str().ok_or("Supply settings JSON text")?;
    let mut plan = crate::settings::editor_import::Plan::build(d, source, modules)?;
    if let Some(only) = args.get("only") {
        let keys = only.as_array().ok_or("Expected a list of source keys")?;
        let mut selected = std::collections::BTreeSet::new();
        for key in keys {
            let key = key.as_str().ok_or("Expected source key")?;
            if !selected.insert(key)
                || !plan
                    .preview
                    .items
                    .iter()
                    .any(|i| i.source == key && i.after.as_ref().is_some_and(|v| v != &i.before))
            {
                return Err("Select unique changed source keys only");
            }
        }
        for item in &mut plan.preview.items {
            item.selected = selected.contains(item.source);
        }
    }
    let token = plan.token();
    let count = plan.preview.count();
    if matches!(
        name,
        "desktop_import_editor_settings" | "desktop_import_core_plugins"
    ) {
        if args["reviewed"] != true || args["token"] != token || count == 0 {
            return Err("Preview and review a nonempty selection first");
        }
        if plan.selected_exclusions().is_some()
            && (d.preferences_pending || d.preferences_window.is_some())
        {
            return Err("Apply exclusions in the open settings review or close settings first");
        }
        d.change_setting(Setting::ImportEditor(Box::new(plan)), w, cx)
            .map_err(|_| "Import rejected. Finish pending operations and preview again.")?;
        return Ok(json!({"applied":count}));
    }
    let items = plan
        .preview
        .items
        .iter()
        .map(|i| {
            let status = match &i.after {
                None => "unsupported",
                Some(v) if *v == i.before => "unchanged",
                Some(_) if i.selected => "change",
                _ => "excluded",
            };
            let inferred = plan.preview.enabled_list && matches!(&i.after, Some(vault::editor_import::Change::Module(_, false)));
            json!({"source":i.source,"setting":i.setting,"before":i.before.value(),"inferred":inferred,
            "after":i.after.as_ref().map(|v|v.value()),"status":status,"selected":i.selected,
            "selectable":matches!(status,"change"|"excluded")})
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"token":token,"ignored":plan.preview.ignored,"changes":count,"items":items,"enabledList":plan.preview.enabled_list,
        "webPagesToClose":plan.web_impact(),"filesToClose":plan.file_impact(),"fileVisibility":plan.file_visibility()}),
    )
}

pub(super) fn journal(d: &mut Desk, name: &str, args: &Value, cx: &mut Context<Desk>) -> Reply {
    use vault::journal_import::Section;
    let section = match args["section"].as_str() {
        Some("daily") => Section::Daily,
        Some("templates") => Section::Templates,
        Some("unique") => Section::Unique,
        Some("random") => Section::Random,
        Some("composer") => Section::Composer,
        _ => return Err("Unknown settings section"),
    };
    let source = match args.get("source") {
        None => "{}",
        Some(v) => v.as_str().ok_or("Supply JSON text")?,
    };
    let current = &d.workspace.journal;
    let draft = section.draft(current, source)?;
    let before = section.snapshot(current);
    let after = section.snapshot(&draft.journal);
    let token = digest_hex(&format!(
        "{:p}:{section:?}:{current:?}:{source}",
        std::sync::Arc::as_ptr(&d.vault_session)
    ));
    let valid = section.validate(&d.v, current, &draft.journal).is_ok();
    let can_save = valid && before != after && draft.supplied > 0;
    if name == "desktop_save_journal_settings" {
        if !can_save || args["reviewed"] != true || args["token"] != token {
            return Err("Review a valid changed desktop_journal_settings preview first");
        }
        if d.picker.is_some()
            || d.review.is_some()
            || d.move_progress.is_some()
            || d.recovery_in_progress()
        {
            return Err("Finish the current operation first");
        }
        let mut next = d.workspace.clone();
        next.journal = draft.journal;
        d.v.save_workspace(&d.workspace, &next)
            .map_err(|_| "Cannot save settings. Refresh the workspace.")?;
        d.workspace = next;
        cx.notify();
        return Ok(json!({"saved":true,"settings":after}));
    }
    let example = match section {
        Section::Daily => draft
            .journal
            .daily_example()
            .ok()
            .map(|path| json!({"path":path})),
        Section::Templates => draft
            .journal
            .template_examples()
            .ok()
            .map(|[date, time]| json!({"date":date,"time":time})),
        Section::Unique => draft
            .journal
            .unique_example()
            .ok()
            .map(|path| json!({"path":path})),
        Section::Random => draft
            .journal
            .exclusion_count()
            .ok()
            .map(|n| json!({"count":n})),
        Section::Composer => None,
    };
    let locale = match section {
        Section::Daily => Some(draft.journal.daily_locale),
        Section::Templates => Some(draft.journal.template_locale),
        Section::Unique => Some(draft.journal.unique_locale),
        _ => None,
    };
    let week = locale.map(|locale| match locale {
        vault::DateLocale::Ru => json!({"firstDay":"monday","januaryAnchor":4}),
        vault::DateLocale::En => json!({"firstDay":"sunday","januaryAnchor":1}),
    });
    let mut presets = json!({});
    for field in ["format", "dateFormat", "timeFormat"] {
        let options = section.format_presets(field);
        if !options.is_empty() {
            presets[field] = json!(options);
        }
    }
    Ok(
        json!({"token":token,"before":before,"after":after,"example":example,"valid":valid,
        "formatPresets":presets,"localWeek":week,
        "canSave":can_save,"ignored":draft.ignored,"supplied":draft.supplied}),
    )
}
