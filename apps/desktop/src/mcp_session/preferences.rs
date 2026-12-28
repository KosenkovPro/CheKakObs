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
    Toggle(Setting),
    Options(Vec<(&'static str, Setting)>),
    Font(u8),
    Family(crate::fonts::Family),
    Width,
    CursorMargin,
    Folder(Destination),
}

impl Entry {
    fn describe(&self, appearance: &vault::Appearance) -> Value {
        let mut data = json!({"key":self.key,"value":self.value});
        match &self.kind {
            Kind::Toggle(_) => data["choices"] = json!(["true", "false"]),
            Kind::Options(values) => {
                if self.key=="accent" {data["custom"]=json!("#RRGGBB");}
                data["choices"] = json!(values.iter().map(|(key, _)| key).collect::<Vec<_>>())
            }
            Kind::Family(f) => {
                data["fontOrder"]=json!(f.order(appearance));
                data["reset"]=json!("default");
                data["installed"]=json!(self.value=="default" || crate::fonts::resolve(&self.value).is_some());
            }
            Kind::Font(_) => {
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
            Kind::Options(_) if self.key=="accent" && accent::hex(value).is_some()=>Some(Setting::CustomAccent(value.to_owned())),
            Kind::Options(values) => values
                .into_iter()
                .find(|(key, _)| *key == value)
                .map(|(_, setting)| setting),
            Kind::Family(f)=> {
                let name=if value=="default"{""}else{crate::fonts::resolve(value)?};
                Some(Setting::Family(f,name.to_owned()))
            }
            Kind::Font(current) => number()
                .filter(|n| (10..=32).contains(n))
                .map(|n| Setting::Font(n as i8 - current as i8)),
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
        ("fontWheel", a.font_wheel, FontWheel),
        ("ribbon", a.ribbon, Ribbon),
        ("statusBar", a.status, Status),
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
    list.push(Entry {
        key: "spellcheckLanguages",
        value: p.spelling_languages.key().into(),
        kind: Kind::Options(vault::SpellingLanguages::ALL.into_iter()
            .map(|language|(language.key(),SpellingLanguages(language))).collect()),
    });
    list.push(Entry {
        key: "theme",
        value: Scheme::current(a).key().into(),
        kind: Kind::Options([Scheme::System,Scheme::Light,Scheme::Dark]
            .into_iter().map(|scheme|(scheme.key(),SetScheme(scheme))).collect()),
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
            [vault::DefaultView::Edit, vault::DefaultView::Read, vault::DefaultView::Inherit]
                .into_iter().map(|mode| (mode.key(), DefaultView(mode))).collect(),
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
        let name=f.current(a);
        list.push(Entry{key:f.key(),value:if name.is_empty(){"default".into()}else{name.into()},kind:Kind::Family(f)});
    }
    let accent_name = |id: &'static str| if id.is_empty() { "default" } else { id };
    list.push(Entry {
        key: "accent",
        value: if accent::hex(&a.accent).is_some(){a.accent.clone()}else{accent_name(accent::palette(a).id).into()},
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

pub(super) fn callout_icons(args:&Value)->Reply {
    use vault::theme_colors::LucideIcon;
    let query=args["query"].as_str().unwrap_or("").trim().to_ascii_lowercase();
    let query=query.strip_prefix("lucide-").unwrap_or(&query);
    let offset=usize::try_from(args["offset"].as_u64().unwrap_or(0)).map_err(|_| "Invalid offset")?;
    let icons=LucideIcon::ALL.iter().filter(|i|query.split_ascii_whitespace().all(|term|
        i.name().contains(term) || i.tags().iter().any(|tag|tag.contains(term))
    )).collect::<Vec<_>>();
    let total=icons.len();
    if offset>total {return Err("Invalid offset")}
    let end=(offset+32).min(total);
    let items=icons[offset..end].iter().map(|i|json!({
        "name":i.name(),"css":format!("lucide-{}",i.name()),"tags":i.tags()
    })).collect::<Vec<_>>();
    Ok(json!({"items":items,"total":total,"offset":offset,"nextOffset":(end<total).then_some(end)}))
}

pub(super) fn fonts(args:&Value)->Reply{
    let names=crate::fonts::matching(args["query"].as_str().unwrap_or(""));
    let total=names.len();
    let offset=usize::try_from(args["offset"].as_u64().unwrap_or(0)).map_err(|_|"Invalid offset")?;
    if offset>total{return Err("Invalid offset")}
    let end=(offset+32).min(total);
    Ok(json!({"items":&names[offset..end],"total":total,"offset":offset,"next":(end<total).then_some(end)}))
}

pub(super) fn snapshot(d: &Desk) -> Value {
    json!({"settings":entries(d).iter().map(|entry|entry.describe(&d.appearance)).collect::<Vec<_>>()})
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
    // Choosing the same note face also turns off the monospace override.
    let replacing_order = if let Kind::Family(f) = &entry.kind {
        let order = f.order(&d.appearance);
        if (!order.is_empty() || args.get("expectedOrder").is_some()) && args["expectedOrder"] != json!(order) {
            return Err("Supply the current fontOrder from desktop_settings as expectedOrder before replacing a font list.");
        }
        !order.is_empty()
    } else {
        false
    };
    if value == entry.value && !replacing_order && !(matches!(entry.kind, Kind::Family(crate::fonts::Family::Text)) && d.appearance.mono) {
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
fn css_page(mut report:Value, args:&Value, token:&str)->Reply {
    if (args.get("pageToken").is_some() || ["offset","issueOffset","cssOffset"].iter()
        .any(|k|args[*k].as_u64().unwrap_or(0)!=0)) && args["pageToken"]!=token {
        return Err("CSS report expired. Start again without pageToken or offsets");
    }
    report["pageToken"]=json!(token);
    for (field,cursor,total,next) in [
        ("items","offset","total","nextOffset"),
        ("issues","issueOffset","issueCount","nextIssueOffset")
    ] {
        if report.get(field).is_none() {continue}
        let Value::Array(rows)=report[field].take() else {return Err("Missing CSS report rows")};
        let count=rows.len();
        let start=args[cursor].as_u64().unwrap_or(0) as usize;
        if start>count {return Err("Invalid CSS report offset")}
        let (page,more)=record_page(args,start,count,rows.into_iter().skip(start))?;
        report[field]=Value::Array(page);
        report[cursor]=json!(start);
        report[total]=json!(count);
        report[next]=json!(more);
    }
    if report.get("css").is_some() {
        let Value::String(css)=report["css"].take() else {return Err("Missing CSS export")};
        let start=args["cssOffset"].as_u64().unwrap_or(0) as usize;
        if !css.is_char_boundary(start) {return Err("Invalid CSS byte offset")}
        let end=css.floor_char_boundary((start+32768).min(css.len()));
        report["css"]=json!(&css[start..end]);
        report["cssOffset"]=json!(start);
        report["cssBytes"]=json!(css.len());
        report["nextCssOffset"]=json!((end<css.len()).then_some(end));
        report["cssSha256"]=json!(digest_hex(&css));
    }
    Ok(report)
}

pub(super) fn css_colors(d:&Desk,args:&Value)->Reply {
    use vault::theme_colors::{keys,supports_alpha};
    let colors=&d.appearance.theme_colors;
    let mut items=keys().chain(colors.callout_keys()).map(|name|{
        let hex=|light|colors.get(light,name).map(|c|format!("#{c:08x}"));
        let mut item=json!({"variable":name,"alpha":supports_alpha(name),"light":hex(true),"dark":hex(false)});
        if let Some((selector, property))=name.split_once(" / ") {
            item["selector"]=json!(selector);
            item["property"]=json!(property);
        }
        item
    }).collect::<Vec<_>>();
    let mut borders=colors.callout_style_keys(colors);
    borders.extend(vault::theme_colors::CALLOUT_STYLE_KEYS);
    for key in borders {
        let light_icon=colors.light_callouts.icon_rule(key);
        let dark_icon=colors.dark_callouts.icon_rule(key);
        let svg=matches!(&light_icon,Some(vault::theme_colors::CalloutIcon::Svg(_)))
            || matches!(&dark_icon,Some(vault::theme_colors::CalloutIcon::Svg(_)));
        let kind=if svg {"calloutIcon"}else if key.ends_with("-icon") {"lucideIcon"}else if key.ends_with("-opacity") {"opacity"}else{"borderWidths"};
        let mut item=json!({"variable":key,"kind":kind,
            "light":colors.light_callouts.css(key),"dark":colors.dark_callouts.css(key)});
        if key.ends_with("-icon") {
            item["lightIcon"]=json!(light_icon.as_ref().map(|i|i.name()));
            item["darkIcon"]=json!(dark_icon.as_ref().map(|i|i.name()));
        }
        if let Some((selector, property))=key.split_once(" / ") {
            item["selector"]=json!(selector);
            item["property"]=json!(property);
        }
        items.push(item);
    }
    for key in vault::theme_colors::TASK_KEYS {
        let kind = match key {
            vault::theme_colors::DECORATION => "decoration",
            vault::theme_colors::NUMBERED => "numbering",
            "--nav-item-padding" | "--nav-item-parent-padding" => "padding",
            "--nav-item-weight" | "--nav-item-weight-hover" | "--nav-item-weight-active" | "--nav-heading-weight" | "--nav-heading-weight-hover" => "fontWeight",
            vault::theme_colors::BULLET_BORDER => "border",
            vault::theme_colors::BULLET_TRANSFORM => "transform",
            _ => "length",
        };
        items.push(json!({"variable":key,"kind":kind,
            "light":colors.light_tasks.css(key),"dark":colors.dark_tasks.css(key)}));
    }
    let css=colors.to_css();
    let token=digest_hex(&format!("css-export/{:p}/{}/{}",Arc::as_ptr(&d.vault_session),d.appearance.light,css));
    css_page(json!({"scope":"allVaults","css":css,"active":if d.appearance.light{"light"}else{"dark"},"items":items}),args,&token)
}

pub(super) enum CssRequest {
    Report(Value),
    Apply(Box<crate::settings::css::Review>),
}

pub(super) fn prepare_css(baseline:&crate::settings::css::Baseline, name:&str,args:&Value,source:Option<&str>)->Result<CssRequest,&'static str>{
    use crate::settings::css::{Operation,Review};
    let operation=match (args["operation"].as_str(),source) {
        (Some("replace"),Some(_))=>Operation::Replace,
        (Some("merge"),Some(_))=>Operation::Merge,
        (Some("reset"),None)=>Operation::Reset,
        _=>return Err("Use replace or merge with source or reset without source")
    };
    let plan=Review::build(baseline,operation,source)?;
    let mut token=plan.token();
    if let Some(transfer)=args["transferToken"].as_str() {
        token=digest_hex(&format!("css-transfer/{transfer}/{token}"));
    }
    if name=="desktop_preview_css_colors" {
        let mut report=plan.describe();
        report["treeStyle"] = plan.tree_preview();
        if !report["token"].is_null() {report["token"]=json!(token)}
        report["sourceBytes"]=json!(source.map(str::len));
        report["sourceSha256"]=json!(source.map(digest_hex));
        let page_token=digest_hex(&format!("css-report/{token}"));
        return css_page(report,args,&page_token).map(CssRequest::Report);
    }
    if !plan.changed() || args["reviewed"]!=true || args["token"]!=token{
        return Err("Review the current changes for all vaults first");
    }
    Ok(CssRequest::Apply(Box::new(plan)))
}

impl CssRequest {
    pub(super) fn finish(self,d:&mut Desk,w:&mut Window,cx:&mut Context<Desk>)->Reply {
        match self {
            Self::Report(value)=>Ok(value),
            Self::Apply(plan)=>{
                d.change_setting(Setting::ImportColors(plan),w,cx)
                    .map_err(|_|"Finish pending operations and review styles again")?;
                Ok(json!({"applied":true,"scope":"allVaults"}))
            }
        }
    }
}

pub(super) fn appearance(d:&mut Desk,name:&str,args:&Value,w:&mut Window,cx:&mut Context<Desk>)->Reply{
    let source=args["source"].as_str().ok_or("Supply appearance.json text")?;
    let mut plan=crate::settings::appearance_import::Plan::build(d,source)?;
    if let Some(only)=args.get("only"){plan.select(only)?;}
    if name=="desktop_preview_appearance"{return Ok(plan.describe());}
    let count=plan.count();
    if count==0 || args["reviewed"]!=true || args["token"]!=plan.token(){
        return Err("Review a nonempty selection for all vaults first");
    }
    d.change_setting(Setting::ImportAppearance(Box::new(plan)),w,cx)
        .map_err(|_|"Finish pending operations and review appearance again")?;
    Ok(json!({"applied":count,"scope":"allVaults"}))
}

pub(super) fn property_types(d:&mut Desk,name:&str,args:&Value,cx:&mut Context<Desk>)->Reply {
    let source=args["source"].as_str().ok_or("Supply types.json text")?;
    let mut plan=crate::settings::type_import::Plan::build(d,source)?;
    if let Some(only)=args.get("only") {
        let mut keys=std::collections::BTreeSet::new();
        for entry in only.as_array().ok_or("Expected property names")? {
            if !keys.insert(entry.as_str().ok_or("Expected property name")?) {
                return Err("Duplicate selection");
            }
        }
        for r in &mut plan.preview.0 {
            r.selected=r.selectable() && keys.remove(r.name.as_str());
        }
        if !keys.is_empty(){return Err("Use exact selectable names only")}
    }
    let count=plan.preview.count();
    let token=plan.token();
    if name=="desktop_import_property_types" {
        if count==0 || args["reviewed"]!=true || args["token"]!=token {
            return Err("Review a nonempty selection first");
        }
        plan.apply(d,cx).map_err(|_|"Enable properties, finish pending operations and preview again")?;
        return Ok(json!({"applied":count}));
    }
    let offset=match args.get("offset") {
        None=>0,
        Some(v)=>v.as_u64().and_then(|n|usize::try_from(n).ok()).ok_or("Expected offset")?,
    };
    let total=plan.preview.0.len();
    if offset>total || offset!=0 && args["token"]!=token {return Err("Refresh property types preview")}
    let end=(offset+32).min(total);
    let items=plan.preview.0[offset..end].iter().map(|r|json!({
        "name":r.name,"before":r.before,"after":r.after,"selectable":r.selectable(),"selected":r.selected,
        "status":if r.after.is_none(){"unsupported"}else if !r.selectable(){"unchanged"}else if r.selected{"change"}else{"excluded"}
    })).collect::<Vec<_>>();
    Ok(json!({"items":items,"total":total,"offset":offset,"next":(end<total).then_some(end),"changes":count,"token":token,"enabled":d.workspace.properties}))
}

pub(super) fn import(
    d: &mut Desk,
    name: &str,
    args: &Value,
    w: &mut Window,
    cx: &mut Context<Desk>,
) -> Reply {
    let modules = matches!(name, "desktop_preview_core_plugins" | "desktop_import_core_plugins");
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
    if matches!(name,"desktop_import_editor_settings" | "desktop_import_core_plugins") {
        if args["reviewed"] != true || args["token"] != token || count == 0 {
            return Err("Preview and review a nonempty selection first");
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
            json!({"source":i.source,"setting":i.setting,"before":i.before.value(),
            "after":i.after.as_ref().map(|v|v.value()),"status":status,"selected":i.selected,
            "selectable":matches!(status,"change"|"excluded")})
        })
        .collect::<Vec<_>>();
    Ok(json!({"token":token,"ignored":plan.preview.ignored,"changes":count,"items":items}))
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
    Ok(
        json!({"token":token,"before":before,"after":after,"example":example,"valid":valid,
        "canSave":can_save,"ignored":draft.ignored,"supplied":draft.supplied}),
    )
}
