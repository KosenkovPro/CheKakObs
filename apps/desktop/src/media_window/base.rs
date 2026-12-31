use super::*;

// File windows have their own Desk. A reopened file with the same path must
// never receive the old overlay, while a rename can keep the same window.
pub(super) struct BaseOrigin {
    pub(super) window: AnyWindowHandle,
    entity: EntityId,
    pub(super) display: Option<DisplayId>,
}

impl BaseOrigin {
    pub(super) fn current<'a>(&self, owner: &'a Desk) -> Option<(&'a str, &'a Entity<Desk>)> {
        owner.files_out.iter().find_map(|(path, link)| {
            (link.window == self.window && link.view.entity_id() == self.entity)
                .then_some((path.as_str(), &link.view))
        })
    }

    pub(super) fn finish_detach(
        &self,
        owner: &Desk,
        path: &str,
        original: &Rc<Viewport>,
        cx: &mut App,
    ) -> bool {
        let Some((base, child)) = self.current(owner) else {
            return false;
        };
        self.window
            .update(cx, |_, w, cx| {
                child.update(cx, |file, cx| {
                    if !file.cover_host_ready(base, cx)
                        || file.zoom.as_deref() != Some(path)
                        || !Rc::ptr_eq(&file.pictures.viewport, original)
                    {
                        return false;
                    }
                    file.show_picture(None, w, cx);
                    true
                })
            })
            .unwrap_or(false)
    }
}

impl Desk {
    fn cover_host_ready(&self, base: &str, cx: &App) -> bool {
        self.file_host
            .as_ref()
            .is_some_and(|host| host.path == base)
            && self.workspace.bases
            && self
                .base
                .as_ref()
                .is_some_and(|v| v.accepts_cover_return(base))
            && !self.jump_busy(cx)
            && !self.mcp_dialog_open()
    }

    pub(crate) fn can_detach_cover(&self, path: &str, cx: &App) -> bool {
        let Some(host) = self.file_host.as_ref() else {
            return true;
        };
        if !self.cover_host_ready(&host.path, cx) {
            return false;
        }
        let Some(parent) = host.owner_desk(cx) else {
            return false;
        };
        let owner = parent.read(cx);
        !owner.media_out.contains_key(path)
            && !owner.window_move_pending()
            && !owner.mcp_dialog_open()
            && !owner.jump_busy(cx)
            && owner.v.local_media(path) == Some(LocalMedia::Picture)
    }

    pub(super) fn detach_from_base(
        &self,
        path: String,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(host) = self.file_host.as_ref() else {
            return false;
        };
        if !self.can_detach_cover(&path, cx) {
            return false;
        }
        let base = BaseOrigin {
            window: w.window_handle(),
            entity: cx.entity_id(),
            display: crate::placement::parent_display(w, cx),
        };
        let viewport = Rc::downgrade(&self.pictures.viewport);
        // Release the child and its window before entering the owner Desk.
        host.with_owner(
            move |owner, main, cx| {
                if owner.media_out.contains_key(&path)
                    || owner.window_move_pending()
                    || owner.mcp_dialog_open()
                    || owner.jump_busy(cx)
                    || owner.v.local_media(&path) != Some(LocalMedia::Picture)
                    || viewport.strong_count() == 0
                    || base.current(owner).is_none()
                {
                    return;
                }
                let transfer = Transfer {
                    viewport,
                    origin: Some(Origin::Base(base)),
                };
                owner.start_media_window(path, LocalMedia::Picture, None, Some(transfer), main, cx);
            },
            cx,
        );
        true
    }

    pub(super) fn return_to_base(
        &mut self,
        path: &str,
        source: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.v.local_media(path) != Some(LocalMedia::Picture)
            || self.mcp_dialog_open()
            || self.jump_busy(cx)
            || self.window_move_pending()
        {
            return false;
        }
        let Some(slot) = self
            .media_out
            .get(path)
            .filter(|s| s.window == Some(source))
        else {
            return false;
        };
        let Some(Origin::Base(origin)) = &slot.origin else {
            return false;
        };
        let Some((base, child)) = origin.current(self) else {
            return false;
        };
        let returned = origin
            .window
            .update(cx, |_, w, cx| {
                child.update(cx, |file, cx| {
                    if !file.cover_host_ready(base, cx)
                        || file.zoom.is_some()
                        || file.v.local_media(path) != Some(LocalMedia::Picture)
                    {
                        return false;
                    }
                    file.show_picture(Some(path.to_owned()), w, cx);
                    file.pictures.viewport.copy_from(&slot.viewport);
                    w.activate_window();
                    true
                })
            })
            .unwrap_or(false);
        if returned {
            self.finish_media_transfer(path, source, cx)
        }
        returned
    }
}
