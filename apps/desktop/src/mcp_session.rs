//! Full desktop control is available only in a dedicated, explicitly launched stdio session.
use super::*;
mod archive;
mod dialogs;
mod dictionary;
mod documents;
pub(crate) mod embeds;
mod packages;
pub(crate) use packages::command_page as extension_command_page;
mod preferences;
pub(crate) mod references;
mod shortcuts;
mod tab_menu;
mod transfer;
mod tree;
mod tree_copy;
mod vault_search;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::ExitCode,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use vault::VaultReader;

pub(super) struct Session {
    reader: VaultReader,
    guard: VaultReader,
}
#[derive(Default)]
struct Client {
    layout_review: crate::layout::PlaybackReview,
    playback: recorder::PlaybackSession,
    views: tab_search::Views,
    tree: tree::TreeSession,
    recovery: recovery_panel::RecoverySession,
    archive: archive::Browser,
    conflicts: recovery_panel::RecoverySession,
    graph: graph::mcp::Session,
    references: references::Session,
    property_forms: crate::properties::form_mcp::Pages,
    documents: documents::Reviews,
    editor_index: go_to::EditorIndexSession,
    linked_table: mcp_editor::LinkedTableSlot,
    range_files: Option<bases::FileRequest>,
    read_match: Option<search_navigation::MatchRead>,
    mirror_action: Option<live::MirrorWindowRequest>,
    transfer: transfer::Store,
}
struct Request {
    name: String,
    args: Value,
    reply: mpsc::SyncSender<Reply>,
    expired: Arc<AtomicBool>,
    deadline: Instant,
}
pub(super) fn start() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(2).collect();
    let [flag, path, extra @ ..] = args.as_slice() else {
        return ExitCode::FAILURE;
    };
    if flag != "--vault" {
        return ExitCode::FAILURE;
    }
    // Only the person configuring the process can authorize an archive.
    // Reuse CLI validation, without enabling the desktop launch relay or
    // accepting remote URLs, credentials or other commands over stdio.
    let request = match extra {
        [] => None,
        [action, root, note] if action == "sync:open" => {
            let (Some(root), Some(note)) = (root.to_str(), note.to_str()) else {
                return ExitCode::FAILURE;
            };
            if !root.starts_with("syncRoot=") || !note.starts_with("path=") {
                return ExitCode::FAILURE;
            }
            let Ok(req) = vault::launch::Request::cli(&[
                "sync:open".into(),
                root.to_owned(),
                note.to_owned(),
            ]) else {
                return ExitCode::FAILURE;
            };
            Some(req)
        }
        _ => return ExitCode::FAILURE,
    };
    let path = PathBuf::from(path);
    let (Ok(reader), Ok(guard)) = (VaultReader::open(&path), VaultReader::open(&path)) else {
        return ExitCode::FAILURE;
    };
    run_session(Some(path), request, Some(Session { reader, guard }), None);
    ExitCode::SUCCESS
}

impl Session {
    async fn finish_match(
        result: Reply,
        pending: Option<search_navigation::MatchRead>,
        req: &Request,
        guard: &VaultReader,
        desk: &WeakEntity<Desk>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Reply {
        let Some(read) = pending else { return result };
        result?;
        let page = read.finish(desk, cx).await?;
        if req.expired.load(Ordering::Acquire)
            || Instant::now() >= req.deadline
            || !desk
                .read_with(cx, |d, _| guard.matches_vault(&d.v))
                .unwrap_or(false)
        {
            return Err("Search request expired or vault changed");
        }
        Ok(page)
    }

    fn finish_typed(
        result: Reply,
        req: &Request,
        transfer: &mut transfer::Store,
        guard: &VaultReader,
        desk: &WeakEntity<Desk>,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Reply {
        if req.args["rangeAction"] != "stageTyped" {
            return result;
        }
        let Value::String(text) = result? else {
            return Err("Expected a typed Base range");
        };
        desk.read_with(cx, |d, _| {
            if req.expired.load(Ordering::Acquire)
                || Instant::now() >= req.deadline
                || !guard.matches_vault(&d.v)
            {
                return Err("Range expired or vault changed");
            }
            transfer.stage_typed(text, &req.args, &d.vault_session)
        })
        .unwrap_or(Err("Workspace closed"))
    }

    fn finish_range_files(
        result: Reply,
        pending: Option<bases::FileRequest>,
        req: &Request,
        guard: &VaultReader,
        desk: &WeakEntity<Desk>,
        window: AnyWindowHandle,
        cx: &mut gpui::AsyncWindowContext,
    ) -> Reply {
        let Some(request) = pending else {
            return result;
        };
        result?;
        window
            .update(cx, |_, main, cx| {
                desk.update(cx, |d, cx| {
                    if req.expired.load(Ordering::Acquire)
                        || Instant::now() >= req.deadline
                        || !guard.matches_vault(&d.v)
                    {
                        return Err("File action expired or vault changed");
                    }
                    request.finish(d, main, cx)
                })
                .unwrap_or(Err("Workspace closed"))
            })
            .unwrap_or(Err("Main window closed"))
    }

    pub(super) fn attach(self, w: &mut Window, cx: &mut Context<Desk>) {
        // The Windows stdio SDK requests SW_HIDE for child processes. This
        // server is explicitly windowed. Without a visible surface GPUI can
        // skip layout, leaving viewport-dependent tools without coordinates.
        #[cfg(windows)]
        {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                IsWindowVisible, SW_SHOWNOACTIVATE, ShowWindowAsync,
            };
            if let Ok(handle) = HasWindowHandle::window_handle(&*w)
                && let RawWindowHandle::Win32(raw) = handle.as_raw()
            {
                let hwnd = raw.hwnd.get() as _;
                // SAFETY: GPUI owns the borrowed HWND. Queue the show request
                // to avoid re-entering the window during initialization.
                unsafe {
                    if IsWindowVisible(hwnd) == 0 {
                        ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE);
                    }
                }
            }
        }
        let Self { reader, guard } = self;
        let (tx, rx) = async_channel::bounded::<Request>(1);
        let window = w.window_handle();
        cx.spawn_in(w, async move |this, cx| {
            let mut session = Client::default();
            while let Ok(mut req) = session.transfer.receive(&rx, cx.background_executor()).await {
                if req.name == "desktop_search_vault" {
                    let result = vault_search::run(&req, &guard, &this, cx).await;
                    let _ = req.reply.send(result);
                    continue;
                }
                if req.name == "desktop_canvas_draft" && (req.args.get("searchView").is_some() || req.args.get("canvasFilesToken").is_some()) {
                    if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline {
                        let _ = req.reply.send(Err("Search request expired"));
                        continue;
                    }
                    if let Err(message) = session.expand_search_files(&mut req.args, &guard, &this, cx) {
                        let _ = req.reply.send(Err(message));
                        continue;
                    }
                }
                if matches!(req.name.as_str(), "desktop_canvas_plan" | "desktop_canvas_draft")
                    && ["treeToken", "treeView", "treeAnchor"].iter().any(|key| req.args.get(*key).is_some())
                {
                    if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline {
                        let _ = req.reply.send(Err("Explorer request expired"));
                        continue;
                    }
                    if req.name == "desktop_canvas_plan" {
                        session.documents.clear_pending_plan();
                    }
                    if let Err(message) = session.expand_canvas_selection(
                        &mut req.args, &guard, &this, window, cx,
                    ) {
                        let _ = req.reply.send(Err(message));
                        continue;
                    }
                }
                if matches!(
                    req.name.as_str(),
                    "desktop_pdf"
                        | "desktop_pdf_navigate"
                        | "desktop_pdf_text"
                        | "desktop_canvas"
                        | "desktop_canvas_navigate"
                        | "desktop_canvas_find"
                        | "desktop_canvas_open"
                        | "desktop_canvas_code_control"
                        | "desktop_canvas_base_view"
                        | "desktop_canvas_options"
                        | "desktop_canvas_draft"
                        | "desktop_canvas_nudge"
                        | "desktop_canvas_wire"
                        | "desktop_base"
                        | "desktop_base_navigate"
                        | "desktop_canvas_plan"
                        | "desktop_cell_plan"
                        | "desktop_range_plan" | "desktop_range_recovery_plan"
                        | "desktop_base_plan"
                        | "desktop_document_apply"
                        | "desktop_document_review"
                        | "desktop_document_discard"
                ) || (matches!(req.name.as_str(),"desktop_picture"|"desktop_picture_control")
                    && (req.args.get("basePath").is_some() || req.args.get("baseView").is_some())) {
                    let selector = match req.name.as_str() {
                        "desktop_pdf" | "desktop_pdf_text" | "desktop_pdf_navigate" => "pdfView",
                        "desktop_picture" | "desktop_picture_control" | "desktop_base" | "desktop_base_navigate" | "desktop_base_plan"
                        | "desktop_cell_plan" | "desktop_range_plan" | "desktop_range_recovery_plan" => "baseView",
                        "desktop_document_review" | "desktop_document_apply" | "desktop_document_discard"
                            if req.args.get("baseView").is_some() => "baseView",
                        _ => "canvasView",
                    };
                    let view = req.args.as_object_mut().and_then(|a| a.remove(selector));
                    if ["canvasView", "baseView", "pdfView"].iter().any(|key| req.args.get(*key).is_some()) {
                        let _ = req.reply.send(Err("Use one matching document view ID"));
                        continue;
                    }
                    let routed = this
                        .read_with(cx, |desk, _| {
                            // A detached document has its own Desk. Transfers belong to the main vault.
                            session.transfer.expire(&desk.vault_session);
                            let key = if matches!(req.name.as_str(),"desktop_picture"|"desktop_picture_control") {
                                "basePath"
                            } else {"path"};
                            if let Some(id) = &view {
                                let path = req.args[key].as_str().ok_or("Missing document path or basePath")?;
                                return session.views.document_window(desk, path, id, selector);
                            }
                            let Some(path)=req.args[key].as_str() else { return Ok(None) };
                            match desk.files_out.links(path) {
                                []=>Ok(None),
                                [link]=>Ok(Some((link.window,link.view.clone()))),
                                _=>Err("Multiple detached views. Select a current canvasView, baseView or pdfView from desktop_views"),
                            }
                        })
                        .unwrap_or(Err("Workspace closed"));
                    let detached = match routed {
                        Ok(detached) => detached,
                        Err(message) => {
                            let _ = req.reply.send(Err(message));
                            continue;
                        }
                    };
                    if let Some((handle, child)) = detached {
                        let result = handle
                            .update(cx, |_, w, cx| {
                                child.update(cx, |desk, cx| {
                                    if !guard.matches_vault(&desk.v)
                                        || req.expired.load(Ordering::Acquire)
                                        || Instant::now() >= req.deadline
                                    {
                                        return Err("File window expired");
                                    }
                                    desk.mcp_action(&req.name, &req.args, &mut session, w, cx)
                                })
                            })
                            .unwrap_or(Err("File window closed"));
                        let result = Self::finish_range_files(result, session.range_files.take(),
                            &req, &guard, &this, window, cx);
                        let result = session
                            .documents
                            .finish(result, &req, cx.background_executor())
                            .await;
                        let result = Self::finish_typed(result, &req, &mut session.transfer, &guard, &this, cx);
                        let _ = req.reply.send(result);
                        continue;
                    }
                    if matches!(req.name.as_str(),"desktop_picture"|"desktop_picture_control") {
                        let _ = req.reply.send(Err("Separate Base window unavailable"));
                        continue;
                    }
                }
                if matches!(req.name.as_str(),"desktop_preview_css_colors"|"desktop_apply_css_colors") {
                    let staged=req.args.get("transferToken").is_some();
                    let input=this.read_with(cx,|d,_| {
                        if !guard.matches_vault(&d.v) {return Err("Session folder changed")}
                        session.transfer.expire(&d.vault_session);
                        let css=if staged {Some(session.transfer.css_source(&req.args)?.to_owned())}
                            else {req.args["source"].as_str().map(str::to_owned)};
                        Ok((crate::settings::css::Baseline::capture(d),css))
                    }).unwrap_or(Err("Workspace closed"));
                    let (baseline,source)=match input {
                        Ok(input)=>input,
                        Err(error)=>{let _=req.reply.send(Err(error));continue}
                    };
                    let args=req.args;
                    let name=req.name;
                    let (baseline,args,prepared)=cx.background_executor().spawn(async move {
                        let result=preferences::prepare_css(&baseline,&name,&args,source.as_deref());
                        (baseline,args,result)
                    }).await;
                    let reply=window.update(cx,|_,w,cx|{
                        this.update(cx,|desk,cx|{
                            if req.expired.load(Ordering::Acquire) || Instant::now()>=req.deadline {
                                return Err("CSS request expired")
                            }
                            if !guard.matches_vault(&desk.v) || !baseline.current(desk) {
                                return Err("Vault or styles changed. Preview again.")
                            }
                            if staged {
                                session.transfer.expire(&desk.vault_session);
                                session.transfer.css_source(&args)?;
                            }
                            prepared?.finish(desk,w,cx)
                        }).unwrap_or(Err("Workspace closed"))
                    }).unwrap_or(Err("Window closed"));
                    if staged {session.transfer.consume(&reply);}
                    let _=req.reply.send(reply);
                    continue;
                }
                if req.name == "desktop_archive" {
                    let source = this.read_with(cx, |d, _| {
                        guard.matches_vault(&d.v).then(|| (d.v.clone(), d.vault_session.clone()))
                    }).ok().flatten();
                    let Some((vault, owner)) = source else {
                        let _ = req.reply.send(Err("Session folder changed"));
                        continue;
                    };
                    let args = req.args.clone();
                    let expired = req.expired.clone();
                    let deadline = req.deadline;
                    let stamp = owner.clone();
                    let mut browser = session.archive.clone();
                    let (browser, reply) = cx.background_executor().spawn(async move {
                        let cancelled = || expired.load(Ordering::Acquire) || Instant::now() >= deadline;
                        let reply = if cancelled() { Err("Request expired") } else {
                            browser.read(&vault, &stamp, &args, cancelled)
                        };
                        (browser, reply)
                    }).await;
                    let valid = !req.expired.load(Ordering::Acquire) && Instant::now() < req.deadline
                        && this.read_with(cx, |d, _| Arc::ptr_eq(&owner, &d.vault_session) && guard.matches_vault(&d.v)).unwrap_or(false);
                    if valid && reply.is_ok() {
                        session.archive = browser;
                    }
                    let _ = req.reply.send(if valid { reply } else { Err("Archive request expired or vault changed") });
                    continue;
                }
                // A linked editor in a separate window must be promoted outside
                // the main window update. Promotion re-enters the main window.
                if req.args["activate"] == true && req.args.get("view").is_some() {
                    let target = this.read_with(cx, |d, _| {
                        if !guard.matches_vault(&d.v) { return Err("Session folder changed"); }
                        session.transfer.expire(&d.vault_session);
                        let hit = session.views.resolve(d, &req.args)?;
                        Ok(hit.selected_link(d))
                    }).unwrap_or(Err("Workspace closed"));
                    match target {
                        Err(e) => {
                            let _ = req.reply.send(Err(e));
                            continue;
                        }
                        Ok(Some((Some(handle), slot, id))) => {
                            let staged = req.args.get("transferToken").is_some();
                            let result = handle.update(cx, |_, other, cx| {
                                let expanded;
                                let args = if staged {
                                    expanded = session.transfer.expand(&req.name, &req.args)?;
                                    &expanded
                                } else { &req.args };
                                Desk::edit_window_link(&this, id, slot, &req.name, args,
                                    |d| guard.matches_vault(&d.v) && !req.expired.load(Ordering::Acquire)
                                        && Instant::now() < req.deadline, other, cx)
                            }).unwrap_or(Err("Window closed"));
                            if staged { session.transfer.consume(&result); }
                            let _ = req.reply.send(result);
                            continue;
                        }
                        _ => {}
                    }
                }
                let mut backlink_window = None;
                // Popout commands access the owner Desk through a WeakEntity. Resolve
                // the target before dispatch, then release the owner borrow.
                if matches!(
                    req.name.as_str(),
                    "desktop_quick" | "desktop_quick_control"
                        | "desktop_close_view" | "desktop_close_neighbors"
                        | "desktop_panels" | "desktop_panel_control" | "desktop_tree" | "desktop_tree_control" | "desktop_tree_copy_preview"
                        | "desktop_recovery" | "desktop_recovery_control"
                        | "desktop_status" | "desktop_set_mode"
                        | "desktop_slides"
                        | "desktop_slide_control"
                        | "desktop_find"
                        | "desktop_find_control"
                        | "desktop_tags"
                        | "desktop_tags_control"
                        | "desktop_search"
                        | "desktop_search_control"
                        | "desktop_hover"
                        | "desktop_hover_control"
                        | "desktop_navigation"
                        | "desktop_travel"
                        | "desktop_closed_tabs"
                        | "desktop_reopen" | "desktop_forget_closed"
                        | "desktop_bookmarks" | "desktop_bookmark_control"
                        | "desktop_backlinks"
                        | "desktop_backlink_control"
                        | "desktop_suggestions"
                        | "desktop_suggestion_control"
                        | "desktop_references"
                        | "desktop_property_form" | "desktop_property_form_control"
                        | "desktop_property_list" | "desktop_property_list_control"
                        | "desktop_link_completions" | "desktop_link_completion_control"
                        | "desktop_property_catalog" | "desktop_catalog_control"
                        | "desktop_reference_control"
                        | "desktop_outline"
                        | "desktop_outline_control"
                        | "desktop_move_section"
                        | "desktop_note_cards"
                        | "desktop_card_control"
                        | "desktop_note_markers"
                        | "desktop_marker_control"
                        | "desktop_note_links"
                        | "desktop_preview_link"
                        | "desktop_follow_link"
                        | "desktop_query_blocks"
                        | "desktop_query_control"
                        | "desktop_base_embeds"
                        | "desktop_base_embed_control"
                        | "desktop_media_embeds"
                        | "desktop_open_embed"
                        | "desktop_picture"
                        | "desktop_picture_control"
                        | "desktop_open_slash"
                        | "desktop_commands"
                        | "desktop_execute"
                        | "desktop_palette" | "desktop_follow_shortcut" | "desktop_extensions"
                        | "desktop_picker"
                        | "desktop_filter"
                        | "desktop_picker_select" | "desktop_picker_scroll"
                        | "desktop_picker_button" | "desktop_picker_hotkey" | "desktop_picker_pin" | "desktop_slash_literal"
                        | "desktop_choose"
                        | "desktop_dismiss"
                        | "desktop_preview_template" | "desktop_template_back" | "desktop_confirm_template"
                ) && req.args.get("view").is_some()
                {
                    let target = this
                        .read_with(cx, |desk, _| {
                            if !guard.matches_vault(&desk.v) {
                                return Err("Session folder changed");
                            }
                            let hit = session.views.resolve(desk, &req.args)?;
                            if req.name == "desktop_open_slash" && req.args.get("activate").is_some() {
                                return Ok(None);
                            }
                            if matches!(req.name.as_str(), "desktop_media_embeds" | "desktop_open_embed"
                                | "desktop_note_links" | "desktop_preview_link" | "desktop_follow_link"
                                | "desktop_note_markers" | "desktop_marker_control"
                                | "desktop_note_cards" | "desktop_card_control"
                                | "desktop_hover" | "desktop_hover_control")
                                && hit.visible_split_note(desk).is_some() {
                                return Ok(None);
                            }
                            if matches!(req.name.as_str(),"desktop_note_cards" | "desktop_card_control" | "desktop_note_markers" | "desktop_marker_control" | "desktop_note_links" | "desktop_preview_link" | "desktop_follow_link" | "desktop_media_embeds" | "desktop_open_embed")
                                && (hit.selected_link(desk).is_some() || hit.visible_split_link(desk).is_some()) {
                                return Ok(None);
                            }
                            if matches!(req.name.as_str(), "desktop_query_blocks" | "desktop_query_control" | "desktop_base_embeds" | "desktop_base_embed_control") {
                                if let Some((window, i, id)) = hit.selected_link(desk) {
                                    return Ok(window.map(|h| (h, Some(id), Some(i))));
                                }
                                if hit.visible_split_link(desk).is_some() || hit.visible_split_note(desk).is_some() { return Ok(None); }
                            }
                            if matches!(req.name.as_str(),"desktop_hover" | "desktop_hover_control")
                                && hit.visible_split_link(desk).is_some() {
                                return Ok(None);
                            }
                            if matches!(req.name.as_str(),"desktop_close_view" | "desktop_close_neighbors") {
                                return Ok(hit.editor_window().map(|h| (h, None, None)));
                            }
                            if matches!(req.name.as_str(),"desktop_panels"|"desktop_panel_control"|"desktop_tree"|"desktop_tree_control"|"desktop_tree_copy_preview") {
                                let h=hit.editor_window().ok_or("Choose a separate editor window tab")?;
                                return Ok(Some((h,None,None)));
                            }
                            if matches!(req.name.as_str(),"desktop_status"|"desktop_set_mode") && hit.visible_split_note(desk).is_some(){
                                return Ok(None);
                            }
                            if matches!(req.name.as_str(),"desktop_recovery"|"desktop_recovery_control"|"desktop_status"|"desktop_set_mode") {
                                if let Some((h,id)) = hit.popout_editor() {
                                    return Ok(Some((h,Some(id),None)));
                                }
                                if let Some((Some(h),slot,id)) = hit.selected_link(desk) {
                                    return Ok(Some((h,Some(id),Some(slot))));
                                }
                                return Err("Choose a separate editor window note");
                            }
                            if matches!(req.name.as_str(),"desktop_find"|"desktop_find_control")
                                && hit.visible_split_note(desk).is_some() {return Ok(None);}
                            if let Some((handle, i, id)) = hit.selected_link(desk) {
                                if matches!(req.name.as_str(),"desktop_picture"|"desktop_picture_control") {
                                    return Ok(handle.map(|h| (h,Some(id),Some(i))));
                                }
                                if !matches!(
                                    req.name.as_str(),
                                    "desktop_quick" | "desktop_quick_control"
                                        | "desktop_property_catalog" | "desktop_catalog_control"
                                        | "desktop_find"
                                        | "desktop_find_control"
                                        | "desktop_tags"
                                        | "desktop_tags_control"
                                        | "desktop_search"
                                        | "desktop_search_control"
                                        | "desktop_hover"
                                        | "desktop_hover_control"
                                        | "desktop_navigation"
                                        | "desktop_travel"
                                        | "desktop_closed_tabs"
                                        | "desktop_reopen" | "desktop_forget_closed"
                                        | "desktop_bookmarks" | "desktop_bookmark_control"
                                        | "desktop_commands"
                                        | "desktop_execute"
                                        | "desktop_palette" | "desktop_follow_shortcut" | "desktop_extensions"
                                        | "desktop_picker"
                                        | "desktop_filter"
                                        | "desktop_picker_select" | "desktop_picker_scroll"
                                        | "desktop_picker_button" | "desktop_picker_hotkey" | "desktop_picker_pin" | "desktop_slash_literal"
                                        | "desktop_choose"
                                        | "desktop_dismiss"
                                        | "desktop_preview_template" | "desktop_template_back" | "desktop_confirm_template"
                                ) {
                                    return Err("This operation needs the source note");
                                }
                                return Ok(handle.map(|h| (h, Some(id), Some(i))));
                            }
                            if let Some((h, id)) = hit.popout_editor() {
                                return Ok(Some((h, Some(id), None)));
                            }
                            if matches!(
                                req.name.as_str(),
                                "desktop_quick" | "desktop_quick_control"
                                    | "desktop_property_catalog" | "desktop_catalog_control"
                                    | "desktop_closed_tabs"
                                    | "desktop_reopen" | "desktop_forget_closed"
                                    | "desktop_search"
                                    | "desktop_search_control"
                                    | "desktop_bookmarks" | "desktop_bookmark_control"
                                    | "desktop_hover"
                                    | "desktop_hover_control"
                            ) && let Some((h, i)) = hit.selected_window_blank(desk)
                            {
                                return Ok(Some((h, None, Some(i))));
                            }
                            if matches!(req.name.as_str(),"desktop_quick"|"desktop_quick_control"|"desktop_property_catalog"|"desktop_catalog_control"|"desktop_bookmarks"|"desktop_bookmark_control") {
                                if hit.selected_main_blank(desk) {return Ok(None);}
                                if desk.empty_index().is_some(){return Err("Focus the requested view first");}
                            }
                            if !desk.special_view()
                                && desk.graph.is_none()
                                && desk
                                    .tabs
                                    .get(desk.active)
                                    .is_some_and(|t| hit.main_editor(t.e.entity_id()))
                            {
                                return Ok(None);
                            }
                            Err("Focus the requested note first")
                        })
                        .unwrap_or(Err("Workspace closed"));
                    match target {
                        Ok(None) => {}
                        Err(e) => {
                            let _ = req.reply.send(Err(e));
                            continue;
                        }
                        Ok(Some((handle, id, slot))) => {
                            let mut submission = None;
                            let mut delivery: Option<popout::TreeDelivery> = None;
                            let mut shortcut_open: Option<popout::ShortcutOpen> = None;
                            let result = handle
                                .update(cx, |_, other, cx| {
                                    if req.expired.load(Ordering::Acquire)
                                        || Instant::now() >= req.deadline
                                    {
                                        return Err("Request expired");
                                    }
                                    let entity = Root::read(other, cx)
                                        .view()
                                        .clone()
                                        .downcast::<popout::Popout>()
                                        .map_err(|_| "Unexpected window")?;
                                    if let Some(i) = slot && matches!(req.name.as_str(), "desktop_query_blocks" | "desktop_query_control" | "desktop_base_embeds" | "desktop_base_embed_control") {
                                        let mut anchor = None;
                                        let reply = this.update(cx, |desk, cx| {
                                            if !guard.matches_vault(&desk.v) || !popout::selected_link_editor(desk, other, cx, i) {
                                                return Err("Focus the linked editor");
                                            }
                                            let editor = desk.linked_tab(handle, i)
                                                .filter(|link| Some(link.source) == id)
                                                .and_then(|link| link.editor()).ok_or("Linked editor changed")?;
                                            desk.mcp_note_blocks(&mut session.read_match, bases::Host::Window(editor.entity_id()), None,
                                                Some(&mut anchor), &mut session.range_files, &req.name, &req.args, other, cx)
                                        }).map_err(|_| "Workspace closed")??;
                                        let Some(anchor) = anchor else { return Ok(reply) };
                                        // The popout must reborrow Desk to move the writer. Reply
                                        // only once the checked Markdown replacement has finished.
                                        if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline {
                                            return Err("Anchor request expired");
                                        }
                                        if !entity.update(cx, |p, cx| p.apply_link_anchor(anchor, other, cx)) {
                                            return Err("Anchor edit refused. Refresh desktop_views and desktop_base_embeds");
                                        }
                                        return Ok(json!({"dispatched":true,"applied":true,"transferred":true}));
                                    }
                                    if matches!(req.name.as_str(),"desktop_property_catalog"|"desktop_catalog_control"){
                                        return this.update(cx,|desk,cx|{
                                            if let Some(i) = slot {
                                                desk.validate_catalog_slot(i, id, other, cx)?;
                                            } else {
                                                desk.validate_reference_window(id.ok_or("Choose a note")?,entity.read(cx),other,cx)?;
                                            }
                                            let mut args=req.args.clone();
                                            args.as_object_mut().ok_or("Expected catalog arguments")?.remove("view");
                                            desk.mcp_property_catalog(&req.name,&args,other,cx)
                                        }).unwrap_or(Err("Workspace closed"));
                                    }
                                    if matches!(req.name.as_str(),"desktop_link_completions"|"desktop_link_completion_control") {
                                        return this.update(cx,|desk,cx|{
                                            let id = id.ok_or("Choose a Markdown editor")?;
                                            let p = entity.read(cx);
                                            desk.validate_reference_window(id,p,other,cx)?;
                                            if !p.completion_editor(id) { return Err("Focus the editor first"); }
                                            desk.link_completions_mcp(&req.name,&req.args,other,cx)
                                        }).unwrap_or(Err("Workspace closed"));
                                    }
                                    if matches!(req.name.as_str(),"desktop_property_list"|"desktop_property_list_control") {
                                        return entity.update(cx, |p,cx| p.property_list_mcp(
                                            id.ok_or("Choose a note")?, &req.name, &req.args, other, cx,
                                        ));
                                    }
                                    if matches!(req.name.as_str(),"desktop_property_form"|"desktop_property_form_control"){
                                        return entity.update(cx,|p,cx|p.property_form_mcp(id.ok_or("Choose a note")?,&mut session.property_forms,&req.name,&req.args,other,cx));
                                    }
                                    if req.name == "desktop_close_neighbors" {
                                        return entity.update(cx, |p,cx| {
                                            p.mcp_close_neighbors(&req.args, &mut session.views, other, cx)
                                        });
                                    }
                                    if req.name == "desktop_close_view" {
                                        return entity.update(cx, |p,cx| {
                                            p.mcp_close_view(&req.args, &mut session.views, other, cx)
                                        });
                                    }
                                    if matches!(req.name.as_str(),"desktop_panels"|"desktop_panel_control") {
                                        return entity.update(cx, |p,cx|p.window_panels(&req.name,&req.args,other,cx));
                                    }
                                    if matches!(req.name.as_str(), "desktop_quick" | "desktop_quick_control") {
                                        return entity.update(cx, |p, cx| {
                                            p.mcp_quick_window(&mut submission, slot, id, &req.name, &req.args, other, cx)
                                        });
                                    }
                                    if matches!(req.name.as_str(),"desktop_tree"|"desktop_tree_control"|"desktop_tree_copy_preview") {
                                        return entity.update(cx, |p,cx|p.window_tree(&mut delivery,&req.name,&req.args,&mut session.views,other,cx));
                                    }
                                    if matches!(req.name.as_str(),"desktop_status"|"desktop_set_mode") {
                                        return entity.update(cx, |p,cx| p.window_status_mcp(
                                            id.ok_or("Choose a note")?,slot,&req.name,&req.args,other,cx));
                                    }
                                    if matches!(req.name.as_str(),"desktop_recovery"|"desktop_recovery_control") {
                                        return this.update(cx, |desk,cx| {
                                            desk.validate_window_history(id.ok_or("Choose a note")?,slot,entity.read(cx),other,cx)?;
                                            session.recovery.handle(desk,&req.name,&req.args,other,cx)
                                        }).unwrap_or(Err("Workspace closed"));
                                    }
                                    let Some(id) = id else {
                                        let i = slot.ok_or("Window tab unavailable")?;
                                        return entity.update(cx, |pop, cx| {
                                            pop.mcp_blank_panel(&mut session.read_match, i, &req.name, &req.args, other, cx)
                                        });
                                    };
                                    if matches!(
                                        req.name.as_str(),
                                        "desktop_backlinks" | "desktop_backlink_control"
                                    ) {
                                        return this
                                            .update(cx, |desk, cx| {
                                                desk.validate_reference_window(
                                                    id,
                                                    entity.read(cx),
                                                    other,
                                                    cx,
                                                )?;
                                                let origin = Some((handle, window));
                                                // Edits can touch any source editor. Release the popout before
                                                // the workspace re-enters the window holding that source.
                                                if matches!(req.args["operation"].as_str(), Some("link" | "applyBatch")) {
                                                    backlink_window = origin;
                                                    return Ok(Value::Null);
                                                }
                                                desk.mcp_backlinks(
                                                    &mut session.references,
                                                    &mut session.read_match,
                                                    origin,
                                                    &req.name,
                                                    &req.args,
                                                    other,
                                                    cx,
                                                )
                                            })
                                            .unwrap_or(Err("Workspace closed"));
                                    }
                                    if matches!(
                                        req.name.as_str(),
                                        "desktop_suggestions"
                                            | "desktop_suggestion_control"
                                            | "desktop_references"
                                            | "desktop_reference_control"
                                    ) {
                                        return this
                                            .update(cx, |desk, cx| {
                                                desk.validate_reference_window(
                                                    id,
                                                    entity.read(cx),
                                                    other,
                                                    cx,
                                                )?;
                                                if matches!(
                                                    req.name.as_str(),
                                                    "desktop_suggestions"
                                                        | "desktop_suggestion_control"
                                                ) {
                                                    return desk.window_suggestions_mcp(
                                                        &mut session.references,
                                                        &req.name,
                                                        &req.args,
                                                        other,
                                                        cx,
                                                    );
                                                }
                                                desk.window_references(
                                                    &mut session.references,
                                                    &req.name,
                                                    &req.args,
                                                    other,
                                                    cx,
                                                )
                                            })
                                            .unwrap_or(Err("Workspace closed"));
                                    }
                                    if matches!(
                                        req.name.as_str(),
                                        "desktop_outline"
                                            | "desktop_outline_control"
                                            | "desktop_move_section"
                                    ) {
                                        return this
                                            .update(cx, |desk, cx| {
                                                let panel = desk.window_outline_panel(
                                                    id,
                                                    entity.read(cx),
                                                    other,
                                                    cx,
                                                )?;
                                                desk.dispatch_outline(
                                                    panel, &req.name, &req.args, other, cx,
                                                )
                                            })
                                            .unwrap_or(Err("Workspace closed"));
                                    }
                                    if req.name == "desktop_open_slash" {
                                        let slash = this.update(cx, |desk, cx| {
                                            if slot.is_some() || !popout::selected_editor(desk, other, cx, id) {
                                                return Err("Focus the requested Markdown editor and close dialogs first");
                                            }
                                            let tab = desk.window_tab(handle).ok_or("Editor closed")?;
                                            desk.mcp_slash_target(tab, &req.args, other, cx)
                                        }).map_err(|_| "Workspace closed")??;
                                        entity.update(cx, |pop, cx| pop.show_slash(id, slash, other, cx));
                                        return Ok(json!({"opened":true,"slash":true}));
                                    }
                                    entity.update(cx, |pop, cx| {
                                        pop.mcp_command(&mut session.read_match, &mut session.range_files, &mut shortcut_open, id, slot, &req.name, &req.args, other, cx)
                                    })
                                })
                                .unwrap_or(Err("Window closed"));
                            let result = result.and_then(|reply| {
                                if let Some(submit) = submission {
                                    // Release the popout before the owner synchronizes its editors.
                                    return window.update(cx, |_, main, cx| {
                                        this.update(cx, |d, cx| {
                                            if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline
                                                || !guard.matches_vault(&d.v) {
                                                return Err("Creation request expired or vault changed");
                                            }
                                            let path = submit(d, main, cx)?.ok_or("No note created")?;
                                            Ok(json!({"dispatched":true,"created":true,"path":path}))
                                        }).unwrap_or(Err("Workspace closed"))
                                    }).unwrap_or(Err("Main window closed"));
                                }
                                if let Some(request) = shortcut_open {
                                    return window.update(cx, |_, main, cx| {
                                        this.update(cx, |d, cx| {
                                            if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline
                                                || !guard.matches_vault(&d.v) {
                                                return Err("Shortcut expired or vault changed");
                                            }
                                            session.views.resolve(d, &req.args)?;
                                            request.finish(d, main, cx)
                                        }).unwrap_or(Err("Workspace closed"))
                                    }).unwrap_or(Err("Main window closed"));
                                }
                                let Some(request) = delivery else { return Ok(reply) };
                                window.update(cx, |_, main, cx| {
                                    this.update(cx, |d, cx| {
                                        if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline
                                            || !guard.matches_vault(&d.v)
                                        {
                                            return Err("Explorer request expired or vault changed");
                                        }
                                        if session.views.resolve(d, &req.args)?.editor_window() != Some(handle) {
                                            return Err("Source window changed. Refresh desktop_views");
                                        }
                                        request.finish(d, main, cx, Some(&mut session.tree.copy))
                                    }).unwrap_or(Err("Workspace closed"))
                                }).unwrap_or(Err("Main window closed"))
                            });
                            let result = Self::finish_range_files(result, session.range_files.take(),
                                &req, &guard, &this, window, cx);
                            let result = session.tree.finish_copy(result).await;
                            let result = Self::finish_match(result, session.read_match.take(), &req, &guard, &this, cx).await;
                            if backlink_window.is_none() || result.is_err() {
                                let result = Self::finish_tree_metadata(result, &req, &guard, &this, cx).await;
                                let result = Self::finish_typed(result, &req, &mut session.transfer, &guard, &this, cx);
                                let _ = req.reply.send(result);
                                continue;
                            }
                        }
                    }
                }
                if matches!(req.name.as_str(), "desktop_video" | "desktop_video_control") {
                    let result = window
                        .update(cx, |_, _, cx| {
                            this.update(cx, |desk, cx| {
                                if !guard.matches_vault(&desk.v)
                                    || req.expired.load(Ordering::Acquire)
                                    || Instant::now() >= req.deadline
                                {
                                    return Err("Video request expired");
                                }
                                let expired = req.expired.clone();
                                let deadline = req.deadline;
                                desk.mcp_video(
                                    &req.name,
                                    &req.args,
                                    req.reply.clone(),
                                    move || expired.load(Ordering::Acquire) || Instant::now() >= deadline,
                                    cx,
                                )
                            })
                            .unwrap_or(Err("Workspace closed"))
                        })
                        .unwrap_or(Err("Window closed"));
                    // Native video reads finish on the WebView2 callback, never block the UI.
                    if let Err(e) = result {
                        let _ = req.reply.try_send(Err(e));
                    }
                    continue;
                }
                // Enter the owning window before borrowing Desk. Editor actions need
                // both that window and Context<Desk> to return their actual result.
                let action_window = if req.args.get("view").is_some()
                    && matches!(req.name.as_str(), "desktop_editor_command" | "desktop_undo" | "desktop_redo" | "desktop_vim")
                {
                    let target = this.read_with(cx, |desk, _| {
                        if !guard.matches_vault(&desk.v) {
                            return Err("Session folder changed");
                        }
                        let hit = session.views.resolve(desk, &req.args)?;
                        Ok(hit.popout_editor().map(|(handle, _)| handle).unwrap_or(window))
                    }).unwrap_or(Err("Workspace closed"));
                    match target {
                        Ok(handle) => handle,
                        Err(error) => {
                            let _ = req.reply.send(Err(error));
                            continue;
                        }
                    }
                } else {
                    window
                };
                let result = action_window
                    .update(cx, |_, w, cx| {
                        this.update(cx, |desk, cx| {
                            if !guard.matches_vault(&desk.v) {
                                return Err("Session folder changed");
                            }
                            if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline
                            {
                                return Err("Request expired");
                            }
                            if backlink_window.is_some() {
                                return desk.mcp_backlinks(
                                    &mut session.references,
                                    &mut session.read_match,
                                    backlink_window,
                                    &req.name,
                                    &req.args,
                                    w,
                                    cx,
                                );
                            }
                            session.transfer.expire(&desk.vault_session);
                            desk.mcp_action(&req.name, &req.args, &mut session, w, cx)
                        })
                        .unwrap_or(Err("Workspace closed"))
                    })
                    .unwrap_or(Err("Window closed"));
                let result = session.tree.finish_copy(result).await;
                let result = Self::finish_match(result, session.read_match.take(), &req, &guard, &this, cx).await;
                let result = if let Some(action) = session.mirror_action.take() {
                    // Release both main-window borrows before the popout moves
                    // the writer, follows a link or starts playback.
                    result.and_then(|reply| {
                        action.handle.update(cx, |_, other, cx| {
                            if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline
                                || !this.read_with(cx, |desk, cx| {
                                    guard.matches_vault(&desk.v) && action.current(desk, other, cx)
                                }).unwrap_or(false)
                            {
                                return Err("Request expired or linked view changed");
                            }
                            let pop = Root::read(other, cx).view().clone().downcast::<popout::Popout>()
                                .map_err(|_| "Linked window changed")?;
                            pop.update(cx, |p, cx| action.apply(reply, p, other, cx))
                        }).unwrap_or(Err("Linked window closed"))
                    })
                } else if let Some((handle, pending)) = session.linked_table.take() {
                    let reply = result.and_then(|_| {
                        if req.name != "desktop_table_control" {
                            return Err("Unexpected table request");
                        }
                        handle.update(cx, |_, other, cx| {
                            if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline
                                || !this.read_with(cx, |desk, _| guard.matches_vault(&desk.v)).unwrap_or(false)
                            {
                                return Err("Table request expired or vault changed");
                            }
                            let applied = if handle == window {
                                this.update(cx, |desk, cx| {
                                    desk.apply_main_link_table(pending, PaneTarget::Active, other, cx)
                                }).map_err(|_| "Workspace closed")?
                            } else {
                                let pop = Root::read(other, cx).view().clone().downcast::<popout::Popout>()
                                    .map_err(|_| "Table window changed")?;
                                pop.update(cx, |p, cx| p.apply_link_table(pending, other, cx))
                            };
                            Ok(match applied {
                                Ok(changed) => json!({"state":if changed {"edited"} else {"unchanged"},
                                    "linked":true,"transferred":true,"dispatched":true}),
                                Err(message) => json!({"state":"refused","message":message}),
                            })
                        }).unwrap_or(Err("Table window closed"))
                    });
                    if req.args.get("transferToken").is_some() {
                        session.transfer.consume(&reply);
                    }
                    reply
                } else if let Some((handle, jump)) = session.documents.property_window.take() {
                    result.and_then(|_| {
                        if req.name != "desktop_follow_property" {
                            return Err("Unexpected property request");
                        }
                        handle.update(cx, |_, other, cx| {
                            if req.expired.load(Ordering::Acquire) || Instant::now() >= req.deadline
                                || !this.read_with(cx, |desk, _| guard.matches_vault(&desk.v)).unwrap_or(false)
                            {
                                return Err("Property request expired or vault changed");
                            }
                            let pop = Root::read(other, cx).view().clone().downcast::<popout::Popout>()
                                .map_err(|_| "Property window changed")?;
                            pop.update(cx, |p, cx| p.mcp_follow_property(&jump, other, cx))
                        }).unwrap_or(Err("Property window closed"))
                    })
                } else if matches!(req.name.as_str(), "desktop_editor_headings" | "desktop_editor_code" | "desktop_editor_comments" | "desktop_editor_blocks") && result.is_ok() {
                    let page = session.editor_index.finish(&req.name, &req.args, cx.background_executor()).await;
                    let valid = !req.expired.load(Ordering::Acquire) && Instant::now() < req.deadline
                        && this.read_with(cx, |desk, cx| {
                            guard.matches_vault(&desk.v) && session.editor_index.current(cx)
                        }).unwrap_or(false);
                    if valid {
                        page
                    } else {
                        session.editor_index = Default::default();
                        Err("Request expired or editor changed. Refresh desktop_editor.")
                    }
                } else {
                    session.documents.finish(result, &req, cx.background_executor()).await
                };
                let result = Self::finish_tree_metadata(result, &req, &guard, &this, cx).await;
                let result = Self::finish_typed(result, &req, &mut session.transfer, &guard, &this, cx);
                let _ = req.reply.send(result);
            }
        })
        .detach();
        std::thread::spawn(move || {
            let handler: Box<chekakobs_mcp::Desktop> = Box::new(move |name, args, cancel| {
                let (reply, result) = mpsc::sync_channel(1);
                let expired = Arc::new(AtomicBool::new(false));
                let deadline = Instant::now()
                    + Duration::from_secs(
                        if matches!(
                            name,
                            "desktop_base_plan" | "desktop_canvas_plan" | "desktop_archive"
                        ) {
                            90
                        } else {
                            15
                        },
                    );
                if cancel() {
                    return Err("Cancelled");
                }
                tx.try_send(Request {
                    name: name.into(),
                    args: args.clone(),
                    reply,
                    expired: expired.clone(),
                    deadline,
                })
                .map_err(|_| "Desktop busy or closed")?;
                loop {
                    match result.recv_timeout(Duration::from_millis(50)) {
                        Ok(response) => return response,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return Err("Window closed"),
                        Err(_) if cancel() || Instant::now() >= deadline => {
                            expired.store(true, Ordering::Release);
                            return Err("Outcome unknown. Inspect desktop_state before retrying.");
                        }
                        Err(_) => {}
                    }
                }
            });
            let _ = chekakobs_mcp::run(reader, None, Some(handler));
        });
    }
}
impl Desk {
    #[cfg(test)]
    pub(crate) fn check_reader_property_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut client = Client::default();
        for (name, value) in [("desktop_redo", "009"), ("desktop_undo", "007")] {
            let state = self
                .mcp_action("desktop_editor", &json!({}), &mut client, w, cx)
                .unwrap();
            assert_eq!(state["readerPropertyAction"], name);
            let request = json!({"token":state["token"]});
            let result = self.mcp_action(name, &request, &mut client, w, cx).unwrap();
            assert_eq!(result["applied"], true);
            assert!(self.tabs[self.active].n.text.contains(value));
            let inverse = if name == "desktop_redo" {
                "desktop_undo"
            } else {
                "desktop_redo"
            };
            assert!(
                self.mcp_action(inverse, &request, &mut client, w, cx)
                    .is_err()
            );
        }
        eprintln!("MCP: reader property redo, undo and stale token rejection OK");
    }

    #[cfg(test)]
    pub(crate) fn check_mcp_commands(
        &mut self,
        execute: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut client = Client::default();
        let mut ids = std::collections::BTreeSet::new();
        let mut offset = 0;
        loop {
            let page = self
                .mcp_action(
                    "desktop_commands",
                    &json!({"offset":offset,"limit":25}),
                    &mut client,
                    w,
                    cx,
                )
                .unwrap();
            for entry in page["commands"].as_array().unwrap() {
                let id = entry["id"].as_str().unwrap();
                assert!(ids.insert(id.to_owned()), "Duplicate command {id}");
                let cmd = resolve_command(self, &json!({"id":id}), self.command_view(), |cmd| {
                    self.enabled(cmd)
                })
                .unwrap();
                assert_eq!(hotkeys::Command::lookup(&cmd).unwrap().id, id);
            }
            let Some(next) = page["nextOffset"].as_u64() else {
                assert_eq!(ids.len(), page["total"].as_u64().unwrap() as usize);
                break;
            };
            assert!(next > offset);
            offset = next;
        }
        for item in hotkeys::COMMANDS.iter() {
            let cmd = item.action();
            let dedicated = matches!(cmd, Cmd::Folder | Cmd::LocalLinkHistory(_))
                || cmd.pdf_clipboard_format().is_some();
            // Check routing even for commands requiring a different view.
            // Never dispatch actions with the availability guard disabled.
            let args = json!({"id":item.id});
            let routed = resolve_command(self, &args, self.command_view(), |_| !dedicated);
            if dedicated {
                assert!(routed.is_err(), "{}", item.id);
            } else {
                let action = routed.unwrap_or_else(|err| panic!("{}: {err}", item.id));
                assert_eq!(hotkeys::Command::lookup(&action).unwrap().id, item.id);
                assert!(resolve_command(self, &args, self.command_view(), |_| false).is_err());
            }
            assert_eq!(
                ids.contains(item.id),
                !dedicated && self.enabled(&cmd),
                "{}",
                item.id
            );
        }
        assert!(ids.contains(execute), "Missing {execute}");
        let result = self
            .mcp_action(
                "desktop_execute",
                &json!({"id":execute}),
                &mut client,
                w,
                cx,
            )
            .unwrap();
        assert_eq!(result["dispatched"], true);
        eprintln!(
            "MCP: {} of {} built-ins available, executed {execute}",
            ids.len(),
            hotkeys::COMMANDS.len()
        );
    }

    fn mcp_action(
        &mut self,
        name: &str,
        args: &Value,
        session: &mut Client,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Reply {
        if name == "desktop_transfer" {
            return session.transfer.handle(args, &self.vault_session);
        }
        let views = &mut session.views;
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(25) as usize;
        let next = |total: usize| (offset + limit < total).then_some(offset + limit);
        let available = |cmd: &Cmd| {
            !matches!(
                cmd,
                Cmd::Folder | Cmd::Extension(..) | Cmd::LocalLinkHistory(_)
            ) && cmd.pdf_clipboard_format().is_none()
                && self.enabled(cmd)
        };
        match name {
            "desktop_extensions" | "desktop_extension_control" => {
                packages::handle(self, name, args, w, cx)
            }
            "desktop_link_completions" | "desktop_link_completion_control" => {
                self.link_completions_mcp(name, args, w, cx)
            }
            "desktop_property_list" | "desktop_property_list_control" => {
                self.main_property_list_mcp(name, args, w, cx)
            }
            "desktop_property_form" | "desktop_property_form_control" => {
                self.property_form_mcp(&mut session.property_forms, name, args, w, cx)
            }
            "desktop_linked_panels" | "desktop_linked_panel_control" => {
                self.mcp_linked_panels(views, name, args, w, cx)
            }
            "desktop_backlinks" | "desktop_backlink_control" => self.mcp_backlinks(
                &mut session.references,
                &mut session.read_match,
                None,
                name,
                args,
                w,
                cx,
            ),
            "desktop_references" | "desktop_reference_control" => {
                let panel = match args.get("panel") {
                    Some(value) if value == "footnotes" => RightTab::Footnotes,
                    Some(value) if value == "outgoing" => RightTab::Outgoing,
                    Some(value) if value == "properties" => RightTab::Properties,
                    Some(_) => return Err("Expected footnotes, properties or outgoing"),
                    None => match self.right_tab() {
                        current @ (RightTab::Footnotes
                        | RightTab::Outgoing
                        | RightTab::Properties) => current,
                        _ => self.companion_kind().unwrap_or_else(|| self.right_tab()),
                    },
                };
                if !self.inspector_shows(panel) {
                    return Err("Requested reference panel is not visible");
                }
                match panel {
                    RightTab::Properties => {
                        self.main_properties_mcp(&mut session.references, name, args, w, cx)
                    }
                    RightTab::Footnotes => {
                        self.main_footnotes_mcp(&mut session.references, name, args, w, cx)
                    }
                    RightTab::Outgoing => {
                        self.main_outgoing_mcp(&mut session.references, name, args, w, cx)
                    }
                    _ => Err("Open footnotes, properties or outgoing with desktop_execute"),
                }
            }
            "desktop_suggestions" | "desktop_suggestion_control" => {
                self.main_outgoing_mcp(&mut session.references, name, args, w, cx)
            }
            "desktop_layouts" | "desktop_layout_control" => {
                self.mcp_layouts(name, args, &mut session.layout_review, w, cx)
            }
            "desktop_bookmarks" | "desktop_bookmark_control" => {
                self.mcp_bookmarks(name, args, w, cx)
            }
            "desktop_closed_tabs" | "desktop_reopen" | "desktop_forget_closed" => {
                self.mcp_closed(name, args, w, cx)
            }
            "desktop_navigation" | "desktop_travel" => self.mcp_navigation(name, args, w, cx),
            "desktop_hover" | "desktop_hover_control" => self.mcp_hover(None, name, args, w, cx),
            "desktop_search" | "desktop_search_control" => {
                self.mcp_search(&mut session.read_match, name, args, w, cx)
            }
            "desktop_tags" | "desktop_tags_control" => self.mcp_tags(name, args, w, cx),
            "desktop_graph" | "desktop_graph_control" => {
                session.graph.handle(self, views, name, args, w, cx)
            }
            "desktop_save_states" => self.mcp_save_states(args, cx),
            "desktop_archive_control" => {
                session
                    .archive
                    .control(self, args, &mut session.recovery, cx)
            }
            "desktop_conflict_control" if args.get("view").is_some() => {
                if !matches!(
                    args["operation"].as_str(),
                    Some("inspect" | "switchConflict" | "recoverLinked")
                ) {
                    return Err(
                        "view is only supported for inspect, switchConflict and recoverLinked",
                    );
                }
                let owner = views
                    .resolve(self, args)?
                    .linked_panel_source()
                    .ok_or("Choose a Markdown tab or linked view")?;
                if self.linked_sources.contains_key(&owner)
                    != (args["operation"] == "recoverLinked")
                {
                    return Err("Source state changed. Refresh desktop_conflicts");
                }
                let tab = self
                    .link_source(owner)
                    .filter(|t| t.conflict.is_some() && !t.opening)
                    .ok_or("No open conflict for this view. Refresh desktop_conflicts")?;
                if args["path"] != tab.n.path {
                    return Err("Conflict path does not match the selected view");
                }
                // Resolve the session-local view here. The conflict handler still
                // checks the list token and exact path before opening the review.
                let mut request = args.clone();
                request
                    .as_object_mut()
                    .ok_or("Expected arguments")?
                    .remove("view");
                session.conflicts.handle(self, name, &request, w, cx)
            }
            "desktop_conflicts" | "desktop_conflict_control" => {
                session.conflicts.handle(self, name, args, w, cx)
            }
            "desktop_recovery" | "desktop_recovery_control" => {
                session.recovery.handle(self, name, args, w, cx)
            }
            "desktop_quick" | "desktop_quick_control" => self.mcp_quick(name, args, w, cx),
            "desktop_slides" | "desktop_slide_control" => self.mcp_slides(name, args, w, cx),
            "desktop_clip" | "desktop_clip_control" => self.mcp_clip(name, args, w, cx),
            "desktop_clip_rules" | "desktop_clip_forget" => self.mcp_clip_rules(name, args, cx),
            "desktop_undo_log" | "desktop_undo_control" => self.mcp_undo_log(name, args, w, cx),
            "desktop_composition" | "desktop_composition_control" => {
                self.mcp_composition(name, args, w, cx)
            }
            "desktop_note_title" | "desktop_edit_title" | "desktop_note_path_control" => {
                self.mcp_note_title(name, args, views, w, cx)
            }
            "desktop_new_vault" | "desktop_new_vault_control" => {
                self.mcp_new_vault(name, args, w, cx)
            }
            "desktop_rename" | "desktop_rename_control" => self.mcp_rename(name, args, w, cx),
            "desktop_tree" | "desktop_tree_control" | "desktop_tree_copy_preview" => {
                session.tree.handle(self, name, args, views, w, cx)
            }
            "desktop_property_catalog" | "desktop_catalog_control" => {
                // The session has already resolved the selected main editor.
                let mut args = args.clone();
                args.as_object_mut()
                    .ok_or("Expected catalog arguments")?
                    .remove("view");
                self.mcp_property_catalog(name, &args, w, cx)
            }
            "desktop_properties"
            | "desktop_follow_property"
            | "desktop_property_plan"
            | "desktop_canvas_plan"
            | "desktop_cell_plan"
            | "desktop_range_plan"
            | "desktop_range_recovery_plan"
            | "desktop_base_plan"
            | "desktop_document_apply"
            | "desktop_document_review"
            | "desktop_document_discard" => {
                let expanded;
                let args = if name == "desktop_range_plan" && args.get("transferToken").is_some() {
                    session.documents.clear_pending_plan();
                    expanded = session.transfer.expand(name, args)?;
                    &expanded
                } else {
                    args
                };
                session.documents.handle(self, views, name, args, w, cx)
            }
            "desktop_reading_properties"
            | "desktop_reading_property_control"
            | "desktop_reading_code"
            | "desktop_reading_code_control"
            | "desktop_reading_folds"
            | "desktop_reading_fold_control"
            | "desktop_reading_selection"
            | "desktop_reading_selection_control" => {
                let hit = args
                    .get("view")
                    .map(|_| views.resolve(self, args))
                    .transpose()?;
                self.reading_folds(name, args, hit.as_ref(), w, cx)
            }
            "desktop_find" | "desktop_find_control" => {
                let split = args
                    .get("view")
                    .map(|_| views.resolve(self, args))
                    .transpose()?
                    .and_then(|hit| hit.visible_split_note(self));
                self.mcp_find(split, name, args, w, cx)
            }
            "desktop_note_links"
            | "desktop_preview_link"
            | "desktop_follow_link"
            | "desktop_note_cards"
            | "desktop_card_control"
            | "desktop_note_markers"
            | "desktop_marker_control" => {
                let hit = args
                    .get("view")
                    .map(|_| views.resolve(self, args))
                    .transpose()?;
                let (reply, action) =
                    if let Some(pane) = hit.as_ref().and_then(|h| h.visible_split_note(self)) {
                        self.split_note_request(pane, name, args, w, cx)?
                    } else {
                        if let Some(reply) = self.mirror_cards_request(
                            hit.as_ref(),
                            &mut session.mirror_action,
                            name,
                            args,
                            w,
                            cx,
                        )? {
                            return Ok(reply);
                        }
                        self.mcp_note_links(None, None, name, args, w, cx)?
                    };
                if let Some(action) = action {
                    use crate::preview::NoteAction;
                    match action {
                        NoteAction::CardMarker(page, marker, toggle) => {
                            self.activate_card_marker(&page, &marker, toggle, w, cx)
                                .map_err(
                                    |_| "Card target unavailable. Refresh desktop_note_cards",
                                )?;
                        }
                        NoteAction::CardTaskHistory(page, task, redo) => {
                            if !self
                                .tabs
                                .get(self.active)
                                .is_some_and(|t| t.has_live_card(&page, cx))
                            {
                                return Err("Card changed. Refresh desktop_note_cards");
                            }
                            self.focus_document(w, cx);
                            if !self.change_task(task, Some(redo), w, cx) {
                                return Err("Task history changed. Refresh desktop_note_cards");
                            }
                        }
                        NoteAction::CardTask(page, task) => {
                            self.focus_document(w, cx);
                            if !self.change_task_from_card(task, &page, w, cx) {
                                return Err("Card task not applied. Refresh desktop_note_cards");
                            }
                        }
                        NoteAction::CardPicture(_, path) => self.show_picture(Some(path), w, cx),
                        NoteAction::CardLink(_, cmd) => {
                            self.focus_document(w, cx);
                            self.action(cmd, w, cx);
                        }
                        NoteAction::ReaderTaskHistory(task, redo) => {
                            self.dismiss_hover(cx);
                            if !self.change_task(task, Some(redo), w, cx) {
                                return Err("Task history changed. Refresh desktop_note_markers");
                            }
                        }
                        NoteAction::Command(Cmd::ToggleTask(task)) => {
                            self.dismiss_hover(cx);
                            if !self.change_task(task, None, w, cx) {
                                return Err(
                                    "Task not applied. Check the source and refresh markers",
                                );
                            }
                        }
                        NoteAction::Command(cmd) => self.action(cmd, w, cx),
                        NoteAction::ReaderSource(target, action) => {
                            self.resolve_reader_action(
                                reading::source::Location::Pane(PaneTarget::Active),
                                &target,
                                action,
                                w,
                                cx,
                            )
                            .map_err(
                                |_| "Reader action unavailable. Refresh desktop_note_markers",
                            )?;
                            cx.notify();
                        }
                        NoteAction::ReaderJump(row) => {
                            Self::reveal_reading_row(&mut self.page, row);
                            self.tabs[self.active]
                                .reading_scroll
                                .remember_folds(&self.page);
                            self.tabs[self.active]
                                .reading_scroll
                                .scroll_to_top_of_item(row);
                            self.view_focus.focus(w, cx);
                            cx.notify();
                        }
                        action => self.apply_editor_marker(
                            action,
                            self.tabs[self.active].e.entity_id(),
                            w,
                            cx,
                        )?,
                    }
                }
                Ok(reply)
            }
            "desktop_query_blocks"
            | "desktop_query_control"
            | "desktop_base_embeds"
            | "desktop_base_embed_control" => {
                let pane = args
                    .get("view")
                    .map(|_| views.resolve(self, args))
                    .transpose()?
                    .and_then(|hit| {
                        hit.visible_split_link(self)
                            .or_else(|| hit.visible_split_note(self))
                    })
                    .unwrap_or(PaneTarget::Active);
                self.mcp_note_blocks(
                    &mut session.read_match,
                    bases::Host::Pane(pane),
                    None,
                    None,
                    &mut session.range_files,
                    name,
                    args,
                    w,
                    cx,
                )
            }
            "desktop_media_embeds" | "desktop_open_embed" => {
                let hit = args
                    .get("view")
                    .map(|_| views.resolve(self, args))
                    .transpose()?;
                if let Some(reply) = self.mirror_cards_request(
                    hit.as_ref(),
                    &mut session.mirror_action,
                    name,
                    args,
                    w,
                    cx,
                )? {
                    return Ok(reply);
                }
                let pane = hit
                    .and_then(|h| h.visible_split_note(self))
                    .unwrap_or(PaneTarget::Active);
                self.mcp_embeds(pane, name, args, w, cx)
            }
            "desktop_video_window" | "desktop_video_link" => {
                self.mcp_video_action(name, args, w, cx)
            }
            "desktop_outline" | "desktop_outline_control" | "desktop_move_section" => {
                self.mcp_outline(name, args, w, cx)
            }
            "desktop_videos" => self.mcp_videos(args, offset, limit),
            "desktop_picture" | "desktop_picture_control" => self.mcp_picture(name, args, w, cx),
            "desktop_recorder" => {
                let hit = args
                    .get("view")
                    .map(|_| views.resolve(self, args))
                    .transpose()?;
                let host = hit.as_ref().and_then(|h| h.editor_window());
                let tab = self.recording_tab(host);
                if let Some(hit) = &hit
                    && !tab.is_some_and(|t| {
                        let id = t.e.entity_id();
                        hit.main_editor(id)
                            || hit.popout_editor().is_some_and(|(_, editor)| editor == id)
                    })
                {
                    return Err(
                        "Select the active recorder note in that window and refresh desktop_views",
                    );
                }
                let mut state = self.recorder_state();
                state["target"] = json!(tab.map(|t| &t.n.path));
                state["targetRevision"] = json!(tab.map(|t| &t.n.rev));
                state["targetEditable"] = json!(tab.is_some_and(|t| {
                    let editor = t.e.read(cx);
                    t.conflict.is_none()
                        && editor.is_editable()
                        && !editor.is_composing()
                        && self.move_progress.is_none()
                        && self.review.is_none()
                }));
                Ok(state)
            }
            "desktop_recorder_format" => self.mcp_recording_format(args, w, cx),
            "desktop_recorder_input" => self.mcp_microphone(args, cx),
            "desktop_playback" | "desktop_playback_control" => {
                session.playback.handle(self, name, args, w, cx)
            }
            "desktop_pdf" | "desktop_pdf_navigate" | "desktop_pdf_text" => {
                self.mcp_pdf(name, args, w, cx)
            }
            "desktop_palette" | "desktop_palette_control" | "desktop_follow_shortcut" => {
                self.mcp_palette_settings(name, args, w, cx)
            }
            "desktop_shortcuts" => shortcuts::page(self, args, offset, limit),
            "desktop_preview_shortcuts" | "desktop_import_shortcuts" => {
                shortcuts::import(self, name, args, offset, limit, cx)
            }
            "desktop_set_shortcut" => shortcuts::apply(self, args, cx),
            "desktop_groups" | "desktop_group_control" => self.mcp_groups(name, args, w, cx),
            "desktop_tab_strip" | "desktop_tab_strip_control" => {
                views.tab_strip(self, name, args, w, cx)
            }
            "desktop_panels" | "desktop_panel_control" => self.mcp_panels(name, args, w, cx),
            "desktop_ribbon" | "desktop_ribbon_control" => self.mcp_ribbon(name, args, w, cx),
            "desktop_status" | "desktop_set_mode" => {
                if args.get("view").is_some() {
                    let target = views
                        .resolve(self, args)?
                        .visible_split_note(self)
                        .ok_or("Refresh the selected split view")?;
                    self.mcp_split_status(target, name, args, w, cx)
                } else {
                    self.mcp_status(name, args, w, cx)
                }
            }
            "desktop_sync_history" | "desktop_sync_history_control" => {
                self.mcp_sync_history(name, args, cx)
            }
            "desktop_pair" | "desktop_pair_control" => self.mcp_pair(name, args, w, cx),
            "desktop_publish" | "desktop_publish_control" => self.mcp_publish(name, args, w, cx),
            "desktop_journal_settings" | "desktop_save_journal_settings" => {
                preferences::journal(self, name, args, cx)
            }
            "desktop_preview_appearance" | "desktop_import_appearance" => {
                preferences::appearance(self, name, args, w, cx)
            }
            "desktop_preview_property_types" | "desktop_import_property_types" => {
                preferences::property_types(self, name, args, cx)
            }
            "desktop_preview_editor_settings"
            | "desktop_import_editor_settings"
            | "desktop_preview_core_plugins"
            | "desktop_import_core_plugins" => preferences::import(self, name, args, w, cx),
            "desktop_css_colors" => preferences::css_colors(self, args),
            "desktop_callout_icons" => preferences::callout_icons(args),
            "desktop_fonts" => preferences::fonts(args),
            "desktop_updates" | "desktop_update_control" => {
                self.update_panel.update(cx, |panel, cx| {
                    panel.request(name, args, self.appearance.language, cx)
                })
            }
            "desktop_preferences_control"
                if args["operation"] == "openReview" && args.get("transferToken").is_some() =>
            {
                if args["kind"] != "css" {
                    return Err("Only CSS reviews support transfers");
                }
                let source = session.transfer.css_source(args)?;
                let mut expanded = args.clone();
                expanded
                    .as_object_mut()
                    .ok_or("Invalid arguments")?
                    .remove("transferToken");
                expanded["source"] = json!(source);
                self.preferences_mcp(name, &expanded, w, cx)
            }
            "desktop_preferences" | "desktop_preferences_control" => {
                self.preferences_mcp(name, args, w, cx)
            }
            "desktop_dictionary" | "desktop_dictionary_control" => {
                dictionary::request(self, name, args, cx)
            }
            "desktop_settings" => Ok(preferences::snapshot(self, cx)),
            "desktop_search_exclusions" | "desktop_set_search_exclusions" => {
                preferences::search_exclusions(self, name, args, cx)
            }
            "desktop_pair_exclusions" => preferences::pair_exclusions(self, args),
            "desktop_set_pair_exclusions" => preferences::set_pair_exclusions(self, args, cx),
            "desktop_set_setting" => preferences::apply(self, args, w, cx),
            "desktop_documents" => {
                let query = args["filter"].as_str().unwrap_or("").to_lowercase();
                let collapsed = std::collections::BTreeSet::new();
                let mut documents = Vec::new();
                let mut total = 0;
                for path in self.v.visible_paths(&collapsed) {
                    let kind = if self.v.is_board(path) {
                        "canvas"
                    } else if self.v.is_base(path) {
                        "base"
                    } else if args["includeMedia"] == true {
                        match self.v.local_media(path) {
                            Some(vault::LocalMedia::Picture) => "image",
                            Some(vault::LocalMedia::Pdf) => "pdf",
                            Some(vault::LocalMedia::Audio) => "audio",
                            Some(vault::LocalMedia::Video) => "video",
                            None => continue,
                        }
                    } else {
                        continue;
                    };
                    if !query.is_empty() && !path.to_lowercase().contains(&query) {
                        continue;
                    }
                    if total >= offset && documents.len() < limit {
                        documents.push(json!({"path":path,"kind":kind}));
                    }
                    total += 1;
                }
                Ok(json!({"documents":documents,"total":total,"nextOffset":next(total)}))
            }
            "desktop_base" if args["section"] == "history" => {
                session.documents.handle(self, views, name, args, w, cx)
            }
            "desktop_base" | "desktop_base_navigate" => {
                self.mcp_base(&mut session.range_files, name, args, w, cx)
            }
            "desktop_canvas_find" => self.mcp_canvas_find(args, w, cx),
            "desktop_canvas_note_task" => {
                let source = if let Some(id) = args.get("canvasView") {
                    let path = args["path"].as_str().ok_or("Missing Canvas path")?;
                    Some(
                        views
                            .document_window(self, path, id, "canvasView")?
                            .map_or(w.window_handle(), |(h, _)| h),
                    )
                } else {
                    None
                };
                self.mcp_canvas_note_task(args, source, w, cx)
            }
            "desktop_canvas_open" => self.mcp_canvas_open(args, w, cx),
            "desktop_canvas"
                if args.get("fragmentsFor").is_some() || args.get("section").is_some() =>
            {
                session.documents.handle(self, views, name, args, w, cx)
            }
            "desktop_canvas"
            | "desktop_canvas_code_control"
            | "desktop_canvas_base_view"
            | "desktop_canvas_navigate"
            | "desktop_canvas_options"
            | "desktop_canvas_nudge"
            | "desktop_canvas_wire"
            | "desktop_canvas_draft" => self.mcp_canvas(name, args, w, cx),
            "desktop_open_document" => {
                let path = args["path"].as_str().ok_or("Missing path")?;
                if !((self.workspace.canvas && self.v.is_board(path))
                    || (self.workspace.bases && self.v.is_base(path))
                    || self.v.local_media(path).is_some())
                {
                    return Err("Document unavailable or module disabled");
                }
                if self.mcp_dialog_open() || self.jump_busy(cx) || !self.guard_file_edit(cx) {
                    return Err("Finish the current operation before opening a file");
                }
                if args["detached"] == true {
                    if !matches!(
                        self.v.local_media(path),
                        Some(
                            vault::LocalMedia::Picture
                                | vault::LocalMedia::Audio
                                | vault::LocalMedia::Video
                        )
                    ) {
                        return Err("Detached mode accepts images, audio and video only");
                    }
                    self.open_tree_window(path.to_owned(), w, cx);
                } else {
                    self.action(Cmd::Open(path.to_owned()), w, cx);
                }
                Ok(json!({"dispatched":true}))
            }
            "desktop_page_session" => {
                let i = views
                    .resolve(self, args)?
                    .page_index(self)
                    .ok_or("Select a web or media tab")?;
                self.page_session(i, args, w, cx)
            }
            "desktop_web_open" => self.mcp_open_web(args, w, cx),
            "desktop_web" | "desktop_web_control" => {
                let i = views
                    .resolve(self, args)?
                    .page_index(self)
                    .ok_or("Select an open web page from desktop_views")?;
                self.mcp_page(i, name, args, w, cx)
            }
            "desktop_tab_menu" => self.tab_menu_snapshot(views, available, cx),
            "desktop_tab_menu_move" => {
                let menu = self.tab_menu_snapshot(views, available, cx)?;
                if args["token"] != menu["token"] {
                    return Err("Tab menu changed. Refresh desktop_tab_menu");
                }
                let destination = self
                    .document_menu_rows(cx)
                    .into_iter()
                    .find_map(|(_, _, cmd)| match cmd {
                        Cmd::ToWindow(h)
                            if args["window"] == format!("{:?}", h.window_id())
                                && self.has_window(h) =>
                        {
                            Some(h)
                        }
                        _ => None,
                    })
                    .ok_or("Choose a window listed in desktop_tab_menu")?;
                self.action(Cmd::ToWindow(destination), w, cx);
                cx.notify();
                Ok(json!({"dispatched":true,"window":args["window"]}))
            }
            "desktop_view_menu" => views.view_menu(self, args, offset, limit, cx),
            "desktop_views" => views.page(self, args, offset, limit, w, cx),
            "desktop_link_view" => views.link_view(self, args, w, cx),
            "desktop_window_move" => views.window_move(self, args, w, cx),
            "desktop_move_page" => views.move_page(self, args, w, cx),
            "desktop_move_view" => views.move_view(self, args, w, cx),
            "desktop_close_neighbors" => {
                let hit = views.resolve(self, args)?;
                self.close_neighbors_mcp(hit, args, w, cx)
            }
            "desktop_close_view" => views.close_view(self, args, w, cx),
            "desktop_reveal_view" => {
                let hit = views.resolve(self, args)?;
                let path = self.reveal_tab_file(&hit, w, cx)?;
                Ok(json!({"revealed":true,"path":path}))
            }
            "desktop_copy_view" => {
                let hit = views.resolve(self, args)?;
                let format = args["format"].as_str().ok_or("Specify format")?;
                self.copy_tab_reference(&hit, format, cx)?;
                Ok(json!({"copied":true,"format":format}))
            }
            "desktop_pin_view" => {
                if self.jump_busy(cx) || self.mcp_dialog_open() || cx.has_active_drag() {
                    return Err("Finish current operation before pinning views");
                }
                let hit = views.resolve(self, args)?;
                let pinned = args["pinned"].as_bool().ok_or("Specify pinned")?;
                if !self.set_tab_hit_pin(&hit, pinned, cx) {
                    return Err("View changed or cannot be pinned");
                }
                Ok(json!({"pinned":pinned}))
            }
            "desktop_focus_view" => {
                let hit = views.resolve(self, args)?;
                if self.jump_busy(cx) || self.mcp_dialog_open() {
                    return Err("Finish current operation before switching views");
                }
                if args["moreNoteActions"] == true {
                    if args["source"] == true {
                        return Err("Choose either source or moreNoteActions");
                    }
                    self.open_note_actions(&hit, w, cx)?;
                    w.activate_window();
                    return Ok(
                        json!({"dispatched":true,"tabMenuOpen":true,"view":views.menu_view(self)}),
                    );
                }
                if args["source"] == true {
                    let (window, index, id) = hit
                        .selected_link(self)
                        .ok_or("Focus a linked tab and refresh desktop_views first")?;
                    if let Some(window) = window
                        && !window
                            .update(cx, |_, other, cx| {
                                popout::selected_link_editor(self, other, cx, index)
                            })
                            .unwrap_or(false)
                    {
                        return Err("Finish input or close linked window dialogs first");
                    }
                    if !self.focus_link_source(id, w, cx) {
                        return Err("Source unavailable");
                    }
                    return Ok(json!({"dispatched":true}));
                }
                if hit.in_main() {
                    w.activate_window();
                }
                self.jump_open_tab(hit, w, cx);
                cx.notify();
                Ok(json!({"dispatched":true}))
            }
            "desktop_table"
            | "desktop_table_control"
            | "desktop_insert_table"
            | "desktop_open_slash"
            | "desktop_editor_command"
            | "desktop_editor"
            | "desktop_select"
            | "desktop_select_many"
            | "desktop_select_primary"
            | "desktop_go_to_line"
            | "desktop_editor_headings"
            | "desktop_editor_code"
            | "desktop_editor_comments"
            | "desktop_editor_blocks"
            | "desktop_spelling"
            | "desktop_spelling_control"
            | "desktop_folds"
            | "desktop_fold_control"
            | "desktop_edit"
            | "desktop_edit_selections"
            | "desktop_drop_text"
            | "desktop_type_marker"
            | "desktop_vim"
            | "desktop_undo"
            | "desktop_redo" => {
                let hit = args
                    .get("view")
                    .map(|_| views.resolve(self, args))
                    .transpose()?;
                if args.get("transferToken").is_some() {
                    let expanded = session.transfer.expand(name, args)?;
                    let reply = self.mcp_editor(
                        name,
                        &expanded,
                        hit.as_ref(),
                        &mut session.editor_index,
                        &mut session.linked_table,
                        w,
                        cx,
                    );
                    if session.linked_table.is_none() {
                        session.transfer.consume(&reply);
                    }
                    reply
                } else {
                    self.mcp_editor(
                        name,
                        args,
                        hit.as_ref(),
                        &mut session.editor_index,
                        &mut session.linked_table,
                        w,
                        cx,
                    )
                }
            }
            "desktop_uri_review" | "desktop_uri_control" => self.mcp_uri_review(name, args, w, cx),
            "desktop_uri" | "desktop_open_uri" => self.mcp_uri(name, args, w, cx),
            "desktop_commands" => Ok(command_page(self, args, self.command_view(), available)),
            "desktop_propose_edit" | "desktop_proposal" | "desktop_dismiss_proposal" => {
                self.mcp_proposal(name, args, w, cx)
            }
            "desktop_state" => {
                let index_events = self.index_snapshot();
                let tabs = self.tabs.iter().enumerate().skip(offset).take(limit).map(|(i,t)|
                    json!({"path":t.n.path,"selected":i==self.active,"reading":t.reading,"pinned":t.pinned,"separateWindow":t.popout.is_some(),"conflict":t.conflict.is_some(),"opening":t.opening})
                ).collect::<Vec<_>>();
                Ok(
                    json!({"tabs":tabs,"total":self.tabs.len(),"nextOffset":next(self.tabs.len()),"pickerOpen":self.picker.is_some(),"tabMenuOpen":self.tab_menu,
                        "openingVault":self.opening_vault.is_some(),"creatingVault":self.new_vault.is_some(),
                        "pendingExplorer":self.explorer.count(),
                        "dailyNavigationPending":self.daily_lookup.iter().filter(|(_, token)| token.strong_count() > 0).map(|(id, _)| if *id == w.window_handle().window_id() {
                                "main".to_owned()
                            } else { format!("{id:?}") }).collect::<std::collections::BTreeSet<_>>(),
                        "dialogBlocked":self.mcp_dialog_open(),"dialogs":self.dialog_routes(),
                        "draftNotice":self.draft_notice_state(cx),"indexEvents":index_events,
                        "workspaceDefaultsOnError":self.workspace_error.is_some(),"layoutWarning":self.layout_error.is_some(),
                        "status":self.status.chars().take(512).collect::<String>()}),
                )
            }
            "desktop_picker"
            | "desktop_picker_button"
            | "desktop_slash_literal"
            | "desktop_picker_select"
            | "desktop_picker_scroll"
            | "desktop_picker_hotkey"
            | "desktop_picker_pin"
            | "desktop_choose"
            | "desktop_filter"
            | "desktop_create"
            | "desktop_dismiss"
            | "desktop_preview_template"
            | "desktop_template_back"
            | "desktop_confirm_template" => {
                use picker::Mode;
                let p = self.picker.as_ref().ok_or("No picker open")?;
                let input = p.input.read(cx);
                let query = input.value().to_string();
                let (token, template) =
                    picker_snapshot(p.input.entity_id(), &query, &p.rows, p.template.as_deref());
                let create_kind = match p.mode {
                    Mode::NewNote => Some("note"),
                    Mode::NewFolder => Some("folder"),
                    Mode::NewCanvas => Some("canvas"),
                    Mode::Base { .. } => Some("base"),
                    Mode::Quick => Some("quick"),
                    _ => None,
                };

                let create = matches!(
                    p.mode,
                    Mode::NewNote | Mode::NewFolder | Mode::NewCanvas | Mode::Base { .. }
                ) || (matches!(p.mode, Mode::Quick)
                    && self.workspace.quick_switcher
                    && !self.workspace.quick_existing_only
                    && !vault::quick::SwitcherQuery::parse(&query).filtered());
                let (
                    mut destination,
                    mut canvas_destination,
                    mut base_destination,
                    mut folder_destination,
                ) = (None, None, None, None);
                let mut creation_error = None;
                if matches!(p.mode, Mode::Quick) {
                    (destination, creation_error) =
                        self.quick_creation_status(&query, self.note_origin().as_deref());
                } else if create {
                    match self.resolve_creation(p, cx) {
                        Ok(path) => match p.mode {
                            Mode::Base { .. } => base_destination = Some(path),
                            Mode::NewFolder => folder_destination = Some(path),
                            Mode::NewCanvas => canvas_destination = Some(path),
                            _ => destination = Some(path),
                        },
                        Err(error) => creation_error = Some(error),
                    }
                }
                let graph_source = p.graph_plan.as_ref().map(|plan| plan.source());
                let daily_stale = matches!(p.mode, Mode::Daily(..)) && !self.daily_current(p);
                let graph_choices = matches!(p.mode, Mode::GraphSources(_));
                let (menu_path, menu_stale) = match &p.mode {
                    Mode::FileMenu(menu) => (Some(menu.path.as_str()), !menu.current(self)),
                    _ => (None, false),
                };
                let graph_link = p
                    .graph_plan
                    .as_ref()
                    .map(|plan| graph::missing::details(plan.link()));
                let graph_current = p.graph_plan.as_ref().is_none_or(|plan| {
                    destination.as_deref() == Some(plan.destination())
                        && plan.check(&self.v).is_ok()
                });
                if !graph_current && creation_error.is_none() {
                    creation_error = Some(
                        self.appearance
                            .language
                            .text(
                                "Исходный документ изменился. Повторите переход из графа",
                                "Source changed. Open the graph link again",
                            )
                            .to_owned(),
                    );
                }
                let create = create
                    && graph_current
                    && creation_error.is_none()
                    && match p.mode {
                        Mode::Quick => {
                            destination.is_some()
                                && self.move_progress.is_none()
                                && !self.recovery_in_progress()
                                && self.review.is_none()
                        }
                        Mode::Base { .. } => self.workspace.bases && base_destination.is_some(),
                        Mode::NewCanvas => self.workspace.canvas && canvas_destination.is_some(),
                        _ => true,
                    };
                // Identical titles can belong to different tabs after a list refresh.
                let token = digest_hex(
                    &json!([
                        token,
                        p.tab_generation,
                        create_kind,
                        p.parent_folder,
                        destination,
                        canvas_destination,
                        base_destination,
                        folder_destination,
                        create,
                        graph_link,
                        menu_path,
                        menu_stale,
                        graph_choices
                    ])
                    .to_string(),
                );
                let busy = p.pending || input.is_composing() || p.tab_input_pending(cx);
                let buttons = self.tab_buttons(p);
                let view_revision =
                    matches!(p.mode, Mode::OpenTabs(_)).then(|| views.picker_revision(self));
                let token = if let Mode::OpenTabs(recent) = p.mode {
                    let controls = buttons
                        .iter()
                        .enumerate()
                        .map(|(i, b)| b.describe(i))
                        .collect::<Vec<_>>();
                    digest_hex(
                        &json!([token, recent, p.index, controls, view_revision]).to_string(),
                    )
                } else {
                    token
                };
                let blocked = |cmd: &Cmd| {
                    menu_stale
                        || matches!(cmd, Cmd::Folder | Cmd::Extension(..))
                        || cmd.pdf_clipboard_format().is_some()
                };
                let jump_stale = matches!(&p.mode,Mode::GoTo(target)
                    if !self.jump_source(target.reading,cx).is_some_and(|e|target.matches_editor(&e,cx)));
                let token = if let Mode::Destination { input, .. } = &p.mode {
                    digest_hex(
                        &json!([
                            token,
                            format!("{:?}", input.entity_id()),
                            input.read(cx).value().to_string(),
                            p.choosing_creation_folder(),
                            p.destination_page(),
                            p.index,
                            p.pending
                        ])
                        .to_string(),
                    )
                } else {
                    token
                };
                let token = if let Mode::GoTo(target) = &p.mode {
                    target.page_token(&token, p.index, jump_stale)
                } else {
                    token
                };
                let link_stale = matches!(&p.mode, Mode::Links {from,link,paths,..}
                    if self.v.navigation_paths(from,link) != *paths);
                let token = if let Mode::Links {
                    from,
                    link,
                    paths,
                    beside,
                    split_link,
                    detached,
                } = &p.mode
                {
                    digest_hex(
                        &json!([
                            token, from, link, paths, beside, split_link, detached, p.index,
                            link_stale
                        ])
                        .to_string(),
                    )
                } else {
                    token
                };
                let token = if matches!(p.mode, Mode::Palette | Mode::Slash(_)) {
                    command_picker_token(self, &token)
                } else {
                    token
                };
                let stale = matches!(&p.mode,Mode::Slash(target) if !self.slash_valid(target,cx));
                if name == "desktop_picker" {
                    if let Mode::Daily(month, origin) = &p.mode {
                        let path = p.rows.first().and_then(|(_, cmd)| match cmd {
                            Cmd::Open(path) => Some(path),
                            _ => None,
                        });
                        let action = path.filter(|_| !daily_stale).map(|path| {
                            if self.v.contains_note(path) {
                                "open"
                            } else {
                                "reviewCreation"
                            }
                        });
                        let rows = p.rows.iter().skip(offset).map(|(label,_)|json!({"index":0,"label":label,"path":path,"action":action,"available":!busy && !daily_stale})).collect::<Vec<_>>();
                        let adjacent = |step| {
                            vault::properties::month(month, step)
                                .map(|m| m.first.to_string()[..7].to_owned())
                        };
                        let days = p.indexed_days(self, month);
                        let calendar = vault::properties::month(month,0).map(|m| json!({
                            "first":m.first.to_string(),"offsetMonday":m.offset,"days":m.days,
                            "existingDays":days.existing,"unresolvedDays":days.unresolved,
                            "noteButtons":if path.is_some() && !busy && !daily_stale {
                                json!([{"index":0,"action":"previousNote"},{"index":1,"action":"nextNote"}])
                            } else {json!([])},
                            "previous":adjacent(-1),"next":adjacent(1),"today":vault::Journal::default().clock_text(false).ok()
                        }));
                        return Ok(
                            json!({"dailyCalendar":true,"returnToWindow":origin.is_some(),"calendar":calendar,"month":month.get(..7),"query":query,"token":token,
                            "pending":busy,"stale":daily_stale,"error":p.error,"canCreate":false,"rows":rows,
                            "selected":path.map(|_|0),"total":p.rows.len(),"nextOffset":null}),
                        );
                    }
                    if matches!(p.mode, Mode::Palette | Mode::Slash(_)) {
                        let slash = matches!(p.mode, Mode::Slash(_));
                        return hotkeys::PalettePage {
                            viewport: p.picker_viewport(),
                            query: &query,
                            rows: &p.rows,
                            selected: p.index,
                            busy,
                            stale,
                            error: &p.error,
                            token: &token,
                            slash,
                            view: if slash {
                                Default::default()
                            } else {
                                self.command_view()
                            },
                        }
                        .read(self, args);
                    }
                    if let Mode::OpenTabs(recent) = p.mode {
                        let controls = args["section"] == "buttons";
                        if (args.get("token").is_some()
                            || args.get("itemOffset").is_some()
                            || (controls && offset != 0))
                            && args["token"] != token
                        {
                            return Err("Refresh desktop_picker before continuing");
                        }
                        let total = if controls {
                            buttons.len()
                        } else {
                            p.rows.len()
                        };
                        if offset > total {
                            return Err("Invalid tab picker offset");
                        }
                        let records = (offset..total).take(limit).map(|index| {
                            if controls {
                                return buttons[index].describe(index);
                            }
                            let (label, cmd) = &p.rows[index];
                            let mut row = json!({"index":index,"label":label,"available":!busy});
                            if let Cmd::TabHit(hit) = cmd {
                                let view = views.picker_view_id(hit);
                                row["available"] = json!(!busy && view.is_some());
                                row["view"] = json!(view);
                                row["tab"] = hit.picker_details();
                                if !busy && view.is_some() {
                                    row["pinned"] = json!(hit.pinned);
                                }
                            }
                            row
                        });
                        let (rows, next) = record_page(args, offset, total, records)?;
                        return Ok(
                            json!({"tabPicker":true,"viewport":p.tab_viewport(),"recent":recent,"snapshot":view_revision,"buttonCount":buttons.len(),
                            "section":if controls{"buttons"}else{"rows"},"selected":(p.index<p.rows.len()).then_some(p.index),
                            "query":query,"token":token,"pending":busy,"error":p.error,"canCreate":false,
                            "linkChoice":false,"graphSourceChoice":false,"rows":rows,"total":total,"nextOffset":next}),
                        );
                    }
                    if matches!(p.mode, Mode::Templates { .. }) {
                        return picker::templates::TemplatePage {
                            query: &query,
                            token: &token,
                            busy,
                            error: &p.error,
                            rows: &p.rows,
                            viewport: p.picker_viewport(),
                            review: template,
                            review_scroll: p.template.as_ref().map(|r| r.scroll_info()),
                        }
                        .read(args);
                    }
                    if let Mode::GoTo(target) = &p.mode {
                        return crate::go_to::JumpPage {
                            target,
                            token: &token,
                            query: &query,
                            rows: &p.rows,
                            viewport: p.picker_viewport(),
                            language: self.appearance.language,
                            busy,
                            stale: jump_stale,
                            error: &p.error,
                        }
                        .read(args);
                    }
                    if matches!(p.mode, Mode::Links { .. }) {
                        return picker::link_choices::Page {
                            token: &token,
                            query: &query,
                            viewport: p.picker_viewport(),
                            busy,
                            stale: link_stale,
                            error: &p.error,
                        }
                        .read(
                            args,
                            &self.v,
                            p.rows.iter().map(|(label, _)| label.as_str()),
                        );
                    }
                    if p.can_pick_creation_folder() && args["section"] == "buttons" {
                        if offset != 0
                            || args.get("itemOffset").is_some()
                            || (args.get("token").is_some() && args["token"] != token)
                        {
                            return Err("Refresh desktop_picker before listing creation buttons");
                        }
                        return Ok(json!({"section":"buttons","token":token,"pending":busy,
                            "rows":[{"index":0,"action":"chooseFolder","key":"F4","available":!busy,
                                "label":self.appearance.language.text("Выбрать папку","Choose folder")}],
                            "total":1,"nextOffset":null}));
                    }
                    if matches!(p.mode, Mode::Destination { .. }) {
                        if args.get("section").is_some_and(|s| s != "rows")
                            || ((offset > 0
                                || args.get("token").is_some()
                                || args.get("itemOffset").is_some())
                                && args["token"] != token)
                        {
                            return Err("Read the current folder page with its picker token");
                        }
                        if offset > p.rows.len() {
                            return Err("Invalid folder offset");
                        }
                        let records = p.rows.iter().enumerate().skip(offset).take(limit).map(|(index,(label,cmd))| {
                            match cmd {
                                Cmd::MoveDestination(folder) => {
                                    let value = self.destination_value(p, folder, cx);
                                    let key = if p.choosing_creation_folder() { "creationValue" } else { "renameValue" };
                                    json!({"index":index,"label":label,"folder":folder,"root":folder.is_empty(),
                                        (key):value,"available":!busy && value.is_some()})
                                }
                                Cmd::Page(to) => json!({"index":index,"label":label,"pageOffset":to,"available":!busy}),
                                _ => json!({"index":index,"label":label,"available":false}),
                            }
                        });
                        let (rows, next) = record_page(args, offset, p.rows.len(), records)?;
                        return Ok(
                            json!({"folderPicker":true,"forCreation":p.choosing_creation_folder(),"page":p.destination_page(),
                            "viewport":p.picker_viewport().describe(),"selected":(p.index<p.rows.len()).then_some(p.index),
                            "query":query,"token":token,"pending":busy,"error":p.error,"canCreate":false,
                            "rows":rows,"total":p.rows.len(),"nextOffset":next}),
                        );
                    }
                    if ["section", "token", "itemOffset"]
                        .iter()
                        .any(|k| args.get(*k).is_some())
                    {
                        return Err("Open the main tab picker first");
                    }
                    let mut origins = match &p.mode {
                        Mode::GraphSources(items) => {
                            Some(graph::missing::filtered(items, &query).skip(offset))
                        }
                        _ => None,
                    };
                    let mut bytes = 0;
                    let mut rows = Vec::new();
                    for (index, (label, cmd)) in p.rows.iter().enumerate().skip(offset).take(limit)
                    {
                        // Long vault paths can differ only at the end.
                        let label = if graph_choices {
                            label.clone()
                        } else {
                            label.chars().take(512).collect()
                        };
                        let mut row =
                            json!({"index":index,"label":label,"available":!blocked(cmd) && !busy});
                        if !busy && !blocked(cmd) && p.review.is_none() && p.template.is_none() {
                            row["pinned"] = match (&p.mode, cmd) {
                                (Mode::Palette | Mode::Slash(_), _) => {
                                    json!(self.command_pin_state(cmd))
                                }
                                _ => Value::Null,
                            };
                        }
                        if let Cmd::FileMenuItem(action) = cmd {
                            row["fileAction"] = json!(action.operation());
                        }
                        if let Some(items) = &mut origins {
                            row["graphLink"] = graph::missing::details(
                                items.next().ok_or("Refresh graph sources")?,
                            );
                        }
                        bytes += row.to_string().len();
                        if bytes > 65536 && !rows.is_empty() {
                            break;
                        }
                        rows.push(row);
                    }
                    let end = offset + rows.len();
                    return Ok(
                        json!({"selected":(p.index<p.rows.len()).then_some(p.index),"linkChoice":false,"fileMenuPath":menu_path,"fileMenuStale":menu_stale,"graphSourceChoice":graph_choices,"graphSource":graph_source,"graphLink":graph_link,"template":template,"createKind":create_kind,"canChooseFolder":p.can_pick_creation_folder() && !busy,"noteDestination":destination,"canvasDestination":canvas_destination,"baseDestination":base_destination,"folderDestination":folder_destination,"creationError":creation_error,"parentFolder":p.parent_folder,"query":query,"token":token,"pending":busy,"error":p.error,"canCreate":create && !busy,"rows":rows,"total":p.rows.len(),"nextOffset":(end<p.rows.len()).then_some(end)}),
                    );
                }
                if args["token"] != token || busy {
                    return Err("Picker busy or changed. Inspect desktop_picker again.");
                }
                if daily_stale && !matches!(name, "desktop_filter" | "desktop_dismiss") {
                    return Err(
                        "Daily note or source window changed. Refresh the date or dismiss and reopen from the original tab.",
                    );
                }
                if menu_stale && name != "desktop_dismiss" {
                    return Err("File menu changed. Dismiss and reopen.");
                }
                if jump_stale && name != "desktop_dismiss" {
                    return Err("Jump source changed. Dismiss and reopen.");
                }
                if link_stale && name != "desktop_dismiss" {
                    return Err("Link targets changed. Dismiss and reopen.");
                }
                if stale && name != "desktop_dismiss" {
                    return Err("Slash origin changed. Dismiss and reopen.");
                }
                if matches!(
                    name,
                    "desktop_picker_select" | "desktop_picker_pin" | "desktop_choose"
                ) && let Some((_, Cmd::TabHit(hit))) =
                    args["index"].as_u64().and_then(|i| p.rows.get(i as usize))
                    && (self.jump_busy(cx) || views.picker_view_id(hit).is_none())
                {
                    return Err("Tab changed or busy. Refresh the tab list first");
                }
                match name {
                    "desktop_slash_literal" if matches!(p.mode, Mode::Slash(_)) => {
                        let suffix = crate::slash::literal_suffix(args, p.rows.is_empty())?;
                        self.slash_literal(suffix, w, cx);
                        if self.picker.is_some() {
                            return Err("Slash insertion unavailable");
                        }
                    }
                    "desktop_picker_button" if matches!(p.mode, Mode::Daily(..)) => {
                        let next = match args["index"].as_u64() {
                            Some(0) => false,
                            Some(1) => true,
                            _ => return Err("Unknown daily calendar button"),
                        };
                        if !self.jump_daily_note(next, w, cx) {
                            return Err("Invalid selection. Inspect desktop_picker.");
                        }
                        return Ok(
                            json!({"dispatched":true,"pending":true,"opened":false,"created":false}),
                        );
                    }
                    "desktop_picker_button" if matches!(p.mode, Mode::Palette) => {
                        let index = args["index"].as_u64().ok_or("Missing button index")? as usize;
                        let next = hotkeys::CommandQuery::parse(&query)
                            .button(self.appearance.language, index)?;
                        p.input.clone().update(cx, |field, cx| {
                            field.set_value(next.clone(), w, cx);
                            field.focus(w, cx);
                        });
                        self.filter_picker(next, 0, cx);
                    }
                    "desktop_picker_button" if p.can_pick_creation_folder() => {
                        if args["index"].as_u64() != Some(0) {
                            return Err("Unknown creation button");
                        }
                        self.pick_creation_folder(w, cx)?;
                        return Ok(json!({"dispatched":true,"folderPicker":true,"created":false}));
                    }
                    "desktop_picker_button" => {
                        let index = args["index"].as_u64().ok_or("Missing button index")? as usize;
                        self.apply_tab_button(
                            buttons.get(index).ok_or("Unknown tab picker button")?,
                            w,
                            cx,
                        )?;
                    }
                    "desktop_preview_template" | "desktop_choose"
                        if matches!(p.mode, Mode::Templates { .. }) && p.template.is_none() =>
                    {
                        let index =
                            args["index"].as_u64().ok_or("Missing template index")? as usize;
                        let Some((_, Cmd::InsertTemplate(path, ..))) = p.rows.get(index) else {
                            return Err("Unknown template");
                        };
                        let path = path.clone();
                        if let Err(message) = self.pick_main_template(
                            &path,
                            name == "desktop_preview_template",
                            w,
                            cx,
                        ) {
                            if let Some(p) = self.picker.as_mut() {
                                p.error = message;
                            }
                            cx.notify();
                            return Err(
                                "Template unavailable. Inspect desktop_picker for details.",
                            );
                        }
                        return picker::templates::result(
                            self.picker.is_none(),
                            self.picker.as_ref().is_some_and(|p| p.template.is_some()),
                        );
                    }
                    "desktop_template_back" if p.template.is_some() => {
                        self.back_to_templates(w, cx);
                    }
                    "desktop_confirm_template" if p.template.is_some() => {
                        self.confirm_template(w, cx);
                        return picker::templates::result(self.picker.is_none(), false);
                    }
                    "desktop_picker_hotkey" if p.review.is_none() && p.template.is_none() => {
                        let index = args["index"].as_u64().ok_or("Missing index")? as usize;
                        self.picker_hotkey(index, w, cx)?;
                    }
                    "desktop_picker_pin" if p.review.is_none() && p.template.is_none() => {
                        let index = args["index"].as_u64().ok_or("Missing index")? as usize;
                        let desired = args["pinned"].as_bool().ok_or("Missing pinned")?;
                        let (_, cmd) = p.rows.get(index).ok_or("Unknown row")?;
                        if blocked(cmd) && !matches!(cmd, Cmd::Extension(..)) {
                            return Err("Unavailable row");
                        }
                        if let (Mode::OpenTabs(_), Cmd::TabHit(hit)) = (&p.mode, cmd) {
                            if hit.pinned != Some(!desired) || !self.pin_picker_tab(index, cx) {
                                return Err("Tab changed or unavailable. Refresh desktop_picker.");
                            }
                        } else {
                            self.pin_picker_command(index, desired, cx)?;
                        }
                    }
                    "desktop_picker_scroll" if p.template.is_some() && !cx.has_active_drag() => {
                        let reply = p
                            .template
                            .as_ref()
                            .ok_or("Review closed")?
                            .scroll_request(args);
                        cx.notify();
                        return reply;
                    }
                    "desktop_picker_scroll"
                        if p.template.is_none()
                            && matches!(
                                p.mode,
                                Mode::OpenTabs(_)
                                    | Mode::Palette
                                    | Mode::Slash(_)
                                    | Mode::Links { .. }
                                    | Mode::GoTo(_)
                                    | Mode::Templates { .. }
                                    | Mode::Destination { .. }
                            ) =>
                    {
                        if cx.has_active_drag() {
                            return Err("Finish dragging before scrolling");
                        }
                        let y = p.picker_viewport().scroll_to(&args["scrollY"])?;
                        cx.notify();
                        return Ok(json!({"dispatched":true,"scrollY":y}));
                    }
                    "desktop_picker_select" if p.review.is_none() && p.template.is_none() => {
                        let index = if let Mode::OpenTabs(_) = p.mode
                            && let Some(direction) = args.get("direction")
                        {
                            if args["index"].as_u64() != Some(p.index as u64)
                                || cx.has_active_drag()
                            {
                                return Err(
                                    "Use the selected tab index from desktop_picker after dragging",
                                );
                            }
                            let index =
                                p.tab_destination(direction.as_str().ok_or("Missing direction")?)?;
                            let Some((_, Cmd::TabHit(hit))) = p.rows.get(index) else {
                                return Err("Unknown tab row");
                            };
                            if views.picker_view_id(hit).is_none() {
                                return Err("Destination changed. Refresh the tab list first");
                            }
                            index
                        } else {
                            p.picker_viewport().select(
                                args,
                                matches!(
                                    p.mode,
                                    Mode::Palette
                                        | Mode::Slash(_)
                                        | Mode::FileMenu(_)
                                        | Mode::Links { .. }
                                        | Mode::GoTo(_)
                                        | Mode::Templates { .. }
                                        | Mode::Destination { .. }
                                ),
                            )?
                        };
                        self.picker
                            .as_mut()
                            .ok_or("Picker closed")?
                            .highlight(index);
                    }
                    "desktop_choose" if p.review.is_none() && p.template.is_none() => {
                        let index = args["index"].as_u64().ok_or("Missing index")? as usize;
                        if !p.rows.get(index).is_some_and(|(_, cmd)| !blocked(cmd)) {
                            return Err("Unavailable row");
                        }
                        if let Some((_, Cmd::MoveDestination(folder))) = p.rows.get(index) {
                            let folder = folder.clone();
                            let creation = p.choosing_creation_folder();
                            let value = self.choose_destination(&folder, w, cx)?;
                            return Ok(json!({"dispatched":true,"folder":folder,"value":value,
                                "forCreation":creation,"created":false,"planned":false}));
                        }
                        if let Cmd::FileMenuItem(action) = p.rows[index].1 {
                            let mut result = self.run_file_menu(action, w, cx)?;
                            result["fileAction"] = json!(action.operation());
                            result["renameOpen"] = json!(self.rename.is_some());
                            result["bookmarkOpen"] = json!(self.mark_edit.is_some());
                            return Ok(result);
                        }
                        self.choose(index, w, cx);
                    }
                    "desktop_create" if create => {
                        let path = self.submit_creation(w, cx).ok_or(
                            "Creation failed. Inspect desktop_picker for the current error.",
                        )?;
                        return Ok(
                            json!({"dispatched":true,"created":true,"path":path,"createKind":create_kind}),
                        );
                    }
                    "desktop_dismiss" => self.cancel_picker_from_origin(w, cx),
                    "desktop_filter" if p.review.is_none() && p.template.is_none() => {
                        let query = args["query"].as_str().ok_or("Missing query")?;
                        if query.chars().any(char::is_control) {
                            return Err("Use a single line");
                        }
                        p.input
                            .clone()
                            .update(cx, |field, cx| field.set_value(query.to_owned(), w, cx));
                        self.filter_picker(query.to_owned(), 0, cx);
                    }
                    _ => return Err("Action unavailable in this picker"),
                }
                cx.notify();
                Ok(json!({"dispatched":true}))
            }
            "desktop_open" | "desktop_execute" => {
                if self.manager.is_some() {
                    return Err(
                        "Finish or close the workspace manager with desktop_layout_control",
                    );
                }
                if self.mark_edit.is_some() {
                    return Err("Finish or cancel the bookmark form with desktop_bookmark_control");
                }
                if self.picker.is_some()
                    || self.review.is_some()
                    || self.move_progress.is_some()
                    || self.recovery_in_progress()
                {
                    return Err("Resolve the current dialog or pending operation first");
                }
                let cmd = if name == "desktop_open" {
                    let path = args["path"].as_str().ok_or("Missing path")?;
                    if !self.v.contains_note(path) {
                        return Err("Note not indexed");
                    }
                    Cmd::Open(path.into())
                } else {
                    let cmd = resolve_command(self, args, self.command_view(), available)?;
                    if let Some(token) = args.get("tabMenuToken") {
                        let menu = self.tab_menu_snapshot(views, available, cx)?;
                        if menu["token"] != *token
                            || !menu["items"].as_array().is_some_and(|rows| {
                                rows.iter()
                                    .any(|row| row["id"] == args["id"] && row["canExecute"] == true)
                            })
                        {
                            return Err(
                                "Tab menu changed or action unavailable. Refresh desktop_tab_menu",
                            );
                        }
                    } else if let Some(token) = args.get("ribbonToken") {
                        self.check_ribbon_button(
                            args["id"].as_str().ok_or("Missing command ID")?,
                            token.as_str().ok_or("Expected ribbon token")?,
                            cx,
                        )?;
                    } else {
                        self.remember_command(&cmd);
                    }
                    cmd
                };
                if matches!(cmd, Cmd::LocalGraphWindow) {
                    let key = self.local_graph_window(w, cx)?;
                    cx.notify();
                    return Ok(json!({"dispatched":true,"window":key}));
                }
                self.action(cmd, w, cx);
                cx.notify();
                Ok(json!({"dispatched":true}))
            }
            _ => Err("Unknown desktop tool"),
        }
    }
}

mod commands;
pub(super) use commands::{command_page, resolve_command};

// A hidden owner can change a warning without changing any visible row labels.
pub(super) fn command_picker_token(d: &Desk, token: &str) -> String {
    let conflicts = hotkeys::conflicts(&d.workspace, &d.layouts);
    digest_hex(&json!([token, conflicts]).to_string())
}

pub(super) fn picker_snapshot(
    id: EntityId,
    query: &str,
    rows: &[(String, Cmd)],
    review: Option<&journal::TemplateReview>,
) -> (String, Value) {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(format!("{id:?}"));
    for value in std::iter::once(query).chain(rows.iter().map(|row| row.0.as_str())) {
        hash.update(value.len().to_le_bytes());
        hash.update(value.as_bytes());
    }
    for (_, cmd) in rows {
        if let Some(command) = hotkeys::Command::lookup(cmd) {
            hash.update(command.id.len().to_le_bytes());
            hash.update(command.id.as_bytes());
        } else if let Cmd::InsertTemplate(path, target, revision) = cmd {
            let definition = json!([path, target, revision]).to_string();
            hash.update(definition.len().to_le_bytes());
            hash.update(definition.as_bytes());
        } else if let Cmd::Extension(package, command) = cmd {
            let definition = json!([package, command]).to_string();
            hash.update(definition.len().to_le_bytes());
            hash.update(definition.as_bytes());
        } else if let Cmd::LoadLayout(name) = cmd {
            hash.update(name.len().to_le_bytes());
            hash.update(name.as_bytes());
        } else if let Cmd::TabHit(hit) = cmd {
            hash.update([match hit.pinned {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            }]);
        }
    }
    let template = review.map(|r|json!({"target":r.list.target,"path":r.plan.path,"reviewedAt":r.plan.reviewed_at(),"preview":r.plan.preview,"body":r.plan.body,
        "selectionCount":r.list.selections.len(),"replacedSelections":if r.plan.body.is_empty(){0}else{r.list.selections.iter().filter(|(range,_)|!range.is_empty()).count()}}));
    if let Some(r) = review {
        hash.update(r.plan.revision.as_bytes());
        hash.update(format!("{:?}", r.list.selections));
        hash.update(format!("{:?}", r.plan.edit.range));
        hash.update(r.plan.edit.text.as_bytes());
    }
    if let Some(preview) = &template {
        hash.update(preview.to_string().as_bytes());
    }
    (
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect(),
        template.unwrap_or(Value::Null),
    )
}

pub(super) struct WriteReceipt {
    token: String,
    result: Option<Result<Option<String>, String>>,
}
impl WriteReceipt {
    pub(super) fn start(token: &str) -> Self {
        Self {
            token: token.to_owned(),
            result: None,
        }
    }
    pub(super) fn pending(&self) -> bool {
        self.result.is_none()
    }
    pub(super) fn finish(&mut self, result: Result<Option<String>, String>) {
        if self.pending() {
            self.result = Some(result);
        }
    }
    pub(super) fn poll(slot: Option<&Self>, a: &Value) -> Reply {
        if a.as_object().is_none_or(|args| args.len() != 1) {
            return Err("Supply resultToken alone to poll the last write");
        }
        let write = slot
            .filter(|r| a["resultToken"] == r.token)
            .ok_or("Unknown or expired write result")?;
        Ok(match &write.result {
            None => json!({"phase":"writing"}),
            Some(Ok(None)) => json!({"phase":"applied"}),
            Some(Ok(Some(message))) => json!({"phase":"applied","warning":message}),
            Some(Err(error)) => json!({"phase":"failed","error":error}),
        })
    }
}

pub(crate) fn digest_hex(text: &str) -> String {
    use sha2::{Digest, Sha256};
    hex_bytes(&Sha256::digest(text.as_bytes()))
}

fn hex_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut output = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        write!(output, "{b:02x}").unwrap();
    }
    output
}

/// Bound the records in a reply even when one card or row exceeds the page budget.
/// A byte cursor is opaque to clients and always points to a UTF-8 boundary.
pub(super) fn record_page(
    args: &Value,
    offset: usize,
    total: usize,
    records: impl Iterator<Item = Value>,
) -> Result<(Vec<Value>, Option<usize>), &'static str> {
    const BUDGET: usize = 64 * 1024;
    let start = args["itemOffset"].as_u64().unwrap_or(0) as usize;
    let mut page = Vec::new();
    let mut used = 0;
    for record in records {
        let raw = record.to_string();
        if used + raw.len() > BUDGET && !page.is_empty() {
            break;
        }
        if raw.len() > BUDGET || start > 0 {
            if start >= raw.len() || !raw.is_char_boundary(start) {
                return Err("Invalid item cursor");
            }
            let mut end = raw.len().min(start + 16384);
            while !raw.is_char_boundary(end) {
                end -= 1
            }
            let digest = digest_hex(&raw);
            let more = end < raw.len();
            page.push(json!({"jsonFragment":&raw[start..end],"digest":digest,"nextItemOffset":more.then_some(end)}));
            if more {
                return Ok((page, Some(offset)));
            }
            break;
        }
        used += raw.len();
        page.push(record);
    }
    if start > 0 && page.is_empty() {
        return Err("Missing item");
    }
    let end = offset + page.len();
    Ok((page, (end < total).then_some(end)))
}

pub(crate) fn check_parameters(a: &Value, allowed: &[&str]) -> Result<(), &'static str> {
    if a.as_object().is_some_and(|obj| {
        obj.keys().all(|k| {
            matches!(k.as_str(), "operation" | "path" | "token" | "revision")
                || allowed.contains(&k.as_str())
        })
    }) {
        Ok(())
    } else {
        Err("Unexpected argument for this operation")
    }
}
