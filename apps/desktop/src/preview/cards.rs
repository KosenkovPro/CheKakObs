use super::*;
use crate::mcp_session::{digest_hex, record_page};
use serde_json::{Value, json};

pub(super) fn math_fields<'a>(
    source: &mut Value,
    formulas: impl Iterator<Item = &'a vault::Figure>,
) {
    let list: Vec<_> = formulas
        .enumerate()
        .map(|(index, f)| {
            let mut chars = f.source.chars();
            let preview: String = chars.by_ref().take(128).collect();
            json!({"formula":index,"display":f.kind == vault::FigureKind::Display,
            "preview":preview,"truncated":chars.next().is_some()})
        })
        .collect();
    if !list.is_empty() {
        source["formulas"] = json!(list);
        if let Some(actions) = source["actions"].as_array_mut() {
            actions.push(json!("copyFormula"));
        }
    }
}

/// Match the hard lines used by the card renderer. Soft wraps depend on
/// window width and never change the address an agent should use.
pub(super) fn table_location(
    item: &mut Value,
    table: Option<&vault::ReadingRow>,
    text: &str,
    range: &std::ops::Range<usize>,
) {
    let Some(table) = table else { return };
    let column = table.cells.partition_point(|cell| cell.end <= range.start);
    let Some(cell) = table.cells.get(column) else {
        return;
    };
    if range.start < cell.start || range.end > cell.end {
        return;
    }
    let Some(prefix) = text.get(cell.start..range.start) else {
        return;
    };
    item["column"] = json!(column);
    item["cellLine"] = json!(prefix.bytes().filter(|b| *b == b'\n').count());
    item["start"] = json!(range.start);
    item["end"] = json!(range.end);
}

pub(super) fn table_record(table: &vault::ReadingRow, text: &str) -> Value {
    use vault::ColumnAlignment::*;
    let original = &table.original;
    let cells=table.cells.iter().enumerate().map(|(column,span)| {
        let align=match original.align[column] {
            None=>"none",Left=>"left",Center=>"center",Right=>"right",
        };
        json!({"column":column,"text":text.get(span.clone()),"align":align,"start":span.start,"end":span.end})
    }).collect::<Vec<_>>();
    json!({"headerRow":original.header,"header":original.header==original.row,"cells":cells})
}

pub(super) fn layout_fields(row: &mut Value, layout: vault::ReadingLayout, level: usize) {
    row["headingLevel"] = json!(level);
    row["paragraphGapRows"] = json!(layout.paragraph_gap_rows);
    row["quotes"] = json!(layout.quotes);
    row["listDepth"] = json!(layout.list_depth);
    row["indentColumns"] = json!(layout.indent_columns);
    row["rule"] = json!(layout.rule);
    row["marker"] = match layout.marker {
        Some(vault::ListMarker::Bullet) => json!({"kind":"bullet"}),
        Some(vault::ListMarker::Number(number)) => json!({"kind":"number","number":number}),
        None => Value::Null,
    };
}

fn row_record(card: usize, line: usize, row: usize, r: &vault::LiveRow) -> Value {
    let links = r
        .links
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut item = json!({
                "link":i,"label":r.text.get(l.range.clone()),"from":l.from,"target":l.target
            });
            table_location(&mut item, r.table.as_deref(), &r.text, &l.range);
            item
        })
        .collect::<Vec<_>>();
    let markers = r
        .markers
        .iter()
        .enumerate()
        .map(|(index, m)| {
            let mut value = match &m.kind {
                vault::LiveMarkerKind::Tag(tag) => json!({"kind":"tag","tag":tag}),
                vault::LiveMarkerKind::Footnote { number, row, back } => {
                    json!({"kind":"footnote","number":number,"sourceRow":row,"return":back})
                }
            };
            table_location(&mut value, r.table.as_deref(), &r.text, &m.range);
            value["marker"] = json!(index);
            value["path"] = json!(m.origin.path);
            value["label"] = json!(r.text.get(m.range.clone()));
            value
        })
        .collect::<Vec<_>>();
    let task = r
        .task
        .as_ref()
        .map(|t| json!({"path":t.path,"sourceRow":t.row,"done":t.done}));
    let source = r
        .source
        .as_ref()
        .map(|(origin, row)| json!({"path":origin.path,"row":row,"lastRow":r.layout.last_source_row.unwrap_or(*row)}));
    json!({"source":source,"card":card,"line":line,"row":row,"text":r.text,"depth":r.depth,"continuation":r.continuation,"heading":r.heading,"links":links,"markers":markers,"task":task})
}

impl Desk {
    #[expect(
        clippy::too_many_arguments,
        reason = "GPUI window and entity contexts are passed separately from view state"
    )]
    pub(crate) fn note_cards(
        &self,
        t: &Tab,
        surface: live::Surface<'_>,
        mirror: Option<&live::MirrorCards>,
        window: Option<AnyWindowHandle>,
        history: Option<&reading::TaskTrail>,
        name: &str,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> Result<(Value, Option<NoteAction>), &'static str> {
        let read = name == "desktop_note_cards";
        let editor = mirror.map_or(surface.e, |cards| &cards.editor);
        let snapshot = match mirror {
            Some(cards) => cards.snapshot(t, cx)?,
            None => surface.visible_note_cards(cx)?,
        };
        let Some((page, visible, generation)) = snapshot else {
            if !read || a.get("token").is_some() {
                return Err("Cards changed. Refresh desktop_note_cards");
            }
            return Ok((
                json!({"note":t.n.path,"linked":mirror.is_some(),"strictLineBreaks":self.workspace.strict_line_breaks,"total":0,"items":[],"nextOffset":null}),
                None,
            ));
        };
        if page.sources.strict_line_breaks != self.workspace.strict_line_breaks
            || page.sources.folding != self.workspace.folding()
        {
            return Err("Wait for embedded paragraphs to refresh");
        }
        // A linked mirror and a background split do not own the writer's stack.
        let steps = [false, true].map(|redo| {
            history
                .and_then(|trail| trail.next(t.e.entity_id(), redo))
                .filter(|task| task.path != t.n.path)
        });
        let step_for = |task: &vault::Task, redo: bool| {
            steps[usize::from(redo)].filter(|step| step.same_snapshot(task))
        };
        // A new immutable page receives a new serial even if its anchors did not move.
        let token = digest_hex(&format!(
            "{:?}/{:?}/{generation}/{visible:?}/{steps:?}/{}",
            (editor.entity_id(), t.e.entity_id(), &t.n.rev),
            window.map(|w| w.window_id()),
            t.n.path
        ));
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if (!read || offset > 0 || a.get("itemOffset").is_some() || a.get("token").is_some())
            && a["token"] != token
        {
            return Err("Cards changed. Refresh desktop_note_cards");
        }
        if read {
            let limit = a["limit"].as_u64().unwrap_or(25) as usize;
            let total = visible
                .iter()
                .map(|&(i, p)| page.cards[i].page_rows(p).len())
                .sum();
            let rows = visible
                .iter()
                .flat_map(|&(i, p)| {
                    let card = &page.cards[i];
                    card.page_rows(p)
                        .iter()
                        .enumerate()
                        .map(move |(j, r)| (i, card, p, j + card.page_start(p), r))
                })
                .skip(offset)
                .take(limit)
                .map(|(i, card, p, j, r)| {
                    let mut row = row_record(i, card.line, j, r);
                    if let Some(task) = &r.task {
                        row["task"]["canUndo"] = json!(step_for(task, false).is_some());
                        row["task"]["canRedo"] = json!(step_for(task, true).is_some());
                    }
                    row["pictures"] = json!(r.assets.iter().filter_map(|(_, asset)| match asset {
                        vault::LiveAsset::Picture(p) if self.v.local_media(&p.path) == Some(vault::LocalMedia::Picture) => Some(&p.path),
                        _ => None,
                    }).collect::<Vec<_>>());
                    row["canvases"] = json!(r.assets.iter().filter_map(|(range, asset)| match asset {
                        vault::LiveAsset::Picture(p) if self.v.is_board(&p.path) => {
                            let link = r.links.iter().position(|l| &l.range == range)?;
                            Some(json!({"path":p.path,"link":link,"target":r.links[link].target}))
                        }
                        _ => None,
                    }).collect::<Vec<_>>());
                    if r.source.is_some() {
                        row["source"]["actions"] = json!(
                            self.card_commands(r)
                                .map(|(key, _, _)| key)
                                .collect::<Vec<_>>()
                        );
                        if !r.source_map.is_empty() {
                            row["source"]["literalRanges"] = json!(r.source_map.iter()
                                .map(|(range,_)| [range.start, range.end]).collect::<Vec<_>>());
                            if let Some(actions) = row["source"]["actions"].as_array_mut() {
                                actions.push(json!("jumpAt"));
                            }
                        }
                        math_fields(&mut row["source"], crate::reading::source::card_formulas(r));
                    }
                    layout_fields(&mut row,r.layout,r.heading_level);
                    if let Some(table)=&r.table {
                        row["table"]=table_record(table,&r.text);
                        if let Some(actions)=row["source"]["actions"].as_array_mut(){actions.extend(crate::reading::source::table::actions(table).map(|key| json!(key)));}
                    }
                    if let Some(collapsed)=card.collapsed(j) {
                        row["fold"]=json!({"kind":if r.layout.fold_end.is_some() {"block"} else {"callout"},"collapsed":collapsed});
                    }
                    if let Some(code)=&r.code {
                        row["code"]=json!({"language":code.language.as_ref(),"grammar":crate::syntax::grammar(code),"start":code.start,"first":code.first,"last":code.last,"fenced":code.fenced,"diagram":code.diagram});
                    }
                    if let Some(panel)=&r.callout {
                        row["callout"]=json!({"kind":panel.kind,"identifier":panel.identifier.as_ref(),"icon":reading::colors::callout_icon(self.appearance.light,&panel.identifier,panel.kind).name(),"level":panel.level,"header":panel.header && !r.continuation,"collapsed":if panel.header {card.collapsed(j)} else {None}});
                    }
                    row["page"] = json!(p);
                    row["pages"] = json!(card.page_count());
                    row["rowCount"] = json!(card.rows.len());
                    row
                });
            let (items, next) = record_page(a, offset, total, rows)?;
            return Ok((
                json!({"note":t.n.path,"linked":mirror.is_some(),"strictLineBreaks":page.sources.strict_line_breaks,"token":token,"cards":visible.len(),"total":total,"items":items,"nextOffset":next}),
                None,
            ));
        }
        let number = |key: &str| {
            a[key]
                .as_u64()
                .map(|n| n as usize)
                .ok_or("Missing card coordinate")
        };
        let index = number("card")?;
        let &(_, sheet) = visible
            .iter()
            .find(|(i, _)| *i == index)
            .ok_or("Card unavailable")?;
        let card = &page.cards[index];
        let op = a["operation"].as_str().ok_or("Missing card action")?;
        for key in [
            "page",
            "row",
            "path",
            "sourceAction",
            "textByte",
            "column",
            "formula",
            "collapsed",
            "nested",
            "done",
            "taskHistory",
            "link",
            "target",
            "destination",
            "marker",
            "tag",
            "toggle",
        ] {
            let valid = match key {
                "page" => op == "page",
                "collapsed" | "nested" => op == "fold",
                "sourceAction" => op == "source",
                "textByte" => op == "source" && a["sourceAction"] == "jumpAt",
                "formula" => op == "source" && a["sourceAction"] == "copyFormula",
                "column" => {
                    op == "source"
                        && matches!(
                            a["sourceAction"].as_str(),
                            Some(
                                "cell"
                                    | "copyCell"
                                    | "selectColumn"
                                    | "copyColumn"
                                    | "copyColumnHtml"
                            )
                        )
                }
                "row" => !matches!(op, "reveal" | "page"),
                "path" => matches!(op, "task" | "tag" | "footnote" | "source" | "picture"),
                "marker" => matches!(op, "tag" | "footnote"),
                "tag" | "toggle" => op == "tag",
                "done" => op == "task" && a.get("taskHistory").is_none(),
                "taskHistory" => op == "task",
                "destination" => op == "follow",
                _ => matches!(op, "preview" | "follow"),
            };
            if !valid && a.get(key).is_some() {
                return Err("Unexpected card argument");
            }
        }
        if self.mcp_dialog_open()
            || self.jump_busy(cx)
            || cx.has_active_drag()
            || self.zoom.is_some()
            || self.v.changed(&t.n.path, &t.n.rev)
        {
            return Err("Source changed or busy");
        }
        let dispatched = json!({"dispatched":true});
        if op == "reveal" {
            live::video::reveal_embed(card.range.start, editor, cx);
            cx.notify();
            return Ok((dispatched, None));
        }
        if op == "page" {
            if let Some(cards) = mirror {
                cards.change(
                    t,
                    &page,
                    &crate::live_cards::Action::Page {
                        card: index,
                        from: sheet,
                        to: number("page")?,
                    },
                    cx,
                )?;
                return Ok((dispatched, None));
            }
            self.turn_card_page(
                editor.entity_id(),
                window,
                &page,
                index,
                sheet,
                number("page")?,
                cx,
            )?;
            return Ok((dispatched, None));
        }
        let row_number = number("row")?;
        if card.row_page(row_number) != Some(sheet) {
            return Err("Choose a row on the current card page");
        }
        let row = card.rows.get(row_number).ok_or("Missing card row")?;
        if op == "picture" {
            let path = a["path"].as_str().ok_or("Expected picture path")?;
            if self.v.local_media(path) != Some(vault::LocalMedia::Picture)
                || !row.assets.iter().any(
                    |(_, asset)| matches!(asset, vault::LiveAsset::Picture(p) if p.path == path),
                )
                || row.source.as_ref().is_some_and(|(origin, _)| {
                    !self.current_link_origin(&t.n.path, &origin.path, &page.sources, cx)
                })
            {
                return Err("Picture changed. Refresh desktop_note_cards");
            }
            return Ok((
                dispatched,
                Some(NoteAction::CardPicture(page.clone(), path.to_owned())),
            ));
        }
        if op == "fold" {
            let collapsed = a["collapsed"].as_bool().ok_or("Expected collapsed")?;
            let nested = match a.get("nested") {
                None => false,
                Some(v) => v.as_bool().ok_or("Expected boolean nested")?,
            };
            if let Some(cards) = mirror {
                cards.change(
                    t,
                    &page,
                    &crate::live_cards::Action::Fold {
                        card: index,
                        row: row_number,
                        collapsed,
                        nested,
                    },
                    cx,
                )?;
                return Ok((dispatched, None));
            }
            self.fold_card_block(
                editor.entity_id(),
                window,
                &page,
                index,
                row_number,
                collapsed,
                nested,
                cx,
            )?;
            return Ok((dispatched, None));
        }
        if op == "source" {
            let key = match a.get("sourceAction") {
                None => "jump",
                Some(value) => value.as_str().ok_or("Expected sourceAction")?,
            };
            let action = if key == "jumpAt" {
                let (at, ch) = row
                    .literal_cursor(number("textByte")?)
                    .ok_or("Choose a UTF-8 character in source.literalRanges")?;
                crate::reading::source::Action::Literal(at, ch)
            } else if key == "copyFormula" {
                let i = number("formula")?;
                crate::reading::source::card_formulas(row)
                    .nth(i)
                    .ok_or("Unknown formula")?;
                crate::reading::source::Action::CopyFormula(i)
            } else if crate::reading::source::table::PARTS
                .iter()
                .any(|p| p.0 == key)
            {
                let column = a
                    .get("column")
                    .map(|v| {
                        v.as_u64()
                            .and_then(|n| usize::try_from(n).ok())
                            .ok_or("Invalid column")
                    })
                    .transpose()?;
                crate::reading::source::table::part_action(
                    row.table.as_ref().ok_or("Choose a table row")?,
                    key,
                    column,
                )
                .ok_or("Choose a complete table and supply column only for column actions")?
            } else if matches!(key, "cell" | "copyCell") {
                crate::reading::source::cell_action(
                    row.table.as_ref().ok_or("Choose a table row")?,
                    number("column")?,
                    key == "copyCell",
                )
                .ok_or("Unknown column")?
            } else {
                self.card_commands(row)
                    .find(|(k, _, _)| *k == key)
                    .ok_or("Unavailable source action")?
                    .2
            };
            let source = row
                .source
                .as_ref()
                .filter(|(origin, _)| a["path"] == origin.path)
                .ok_or("Check the card row and source path")?;
            if !self.current_link_origin(&t.n.path, &source.0.path, &page.sources, cx) {
                return Err("Embedded note changed");
            }
            return Ok((
                dispatched,
                Some(NoteAction::CardMarker(
                    page.clone(),
                    crate::live_cards::Target::source(row, action).ok_or("Missing source")?,
                    false,
                )),
            ));
        }
        if matches!(op, "tag" | "footnote") {
            let marker = row
                .markers
                .get(number("marker")?)
                .filter(|m| a["path"] == m.origin.path)
                .ok_or("Check marker and source path")?;
            match &marker.kind {
                vault::LiveMarkerKind::Tag(tag)
                    if op == "tag" && self.workspace.search_enabled && a["tag"] == tag.as_str() => {
                }
                vault::LiveMarkerKind::Footnote { .. } if op == "footnote" => {}
                _ => return Err("Marker changed or unavailable"),
            }
            if !self.current_link_origin(&t.n.path, &marker.origin.path, &page.sources, cx) {
                return Err("Embedded note changed");
            }
            return Ok((
                dispatched,
                Some(NoteAction::CardMarker(
                    page.clone(),
                    marker.into(),
                    a["toggle"] == true,
                )),
            ));
        }
        if op == "task" {
            let task = row
                .task
                .as_ref()
                .filter(|t| a["path"] == t.path)
                .ok_or("Check task row and path")?;
            if !self.current_link_origin(&t.n.path, &task.path, &page.sources, cx) {
                return Err("Task source changed");
            }
            if let Some(direction) = a.get("taskHistory") {
                let redo = match direction.as_str() {
                    Some("undo") => false,
                    Some("redo") => true,
                    _ => return Err("Choose undo or redo"),
                };
                let step = step_for(task, redo)
                    .ok_or("Not the current history step. Refresh desktop_note_cards")?;
                return Ok((
                    json!({"dispatched":true,"taskHistory":direction,"done":!step.done}),
                    Some(NoteAction::CardTaskHistory(
                        page.clone(),
                        step.clone(),
                        redo,
                    )),
                ));
            }
            if task.done == a["done"].as_bool().ok_or("Supply desired done")? {
                return Ok((json!({"unchanged":true}), None));
            }
            // A reference back to the editor must use its undo stack, never a separate file write.
            if mirror.is_none() && task.path == t.n.path {
                let mut mark = None;
                surface.each_inline_span(cx, |line, range, style| {
                    if line == task.row as usize
                        && matches!(style,vault::LiveStyle::Task(done) if *done==task.done)
                    {
                        mark = Some(range.start + 1)
                    }
                })?;
                return Ok((
                    dispatched,
                    Some(NoteAction::EditorTask(mark.ok_or("Task changed")?)),
                ));
            }
            return Ok((
                dispatched,
                Some(NoteAction::CardTask(page.clone(), task.clone())),
            ));
        }
        let link = row
            .links
            .get(number("link")?)
            .filter(|l| a["target"] == l.target)
            .ok_or("Check link index and target")?;
        if !self.current_link_origin(&t.n.path, &link.from, &page.sources, cx) {
            return Err("Embedded link source changed");
        }
        let from = link.from.clone();
        let target = link.target.clone();
        if op == "preview" && self.workspace.page_preview {
            return Ok((
                json!({"pending":true}),
                Some(NoteAction::CardPreview(
                    PreviewTarget::Link(from, target),
                    (Arc::downgrade(&page), index, sheet),
                )),
            ));
        }
        if op != "follow" {
            return Err("Action unavailable. Check page preview settings");
        }
        let cmd = self.checked_link_command(from, target, a["destination"].as_str())?;
        Ok((dispatched, Some(NoteAction::CardLink(page, cmd))))
    }
}
