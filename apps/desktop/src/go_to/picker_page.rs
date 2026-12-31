use super::*;
use serde_json::{Value, json};

impl Target {
    pub(crate) fn matches_editor(&self, editor: &Entity<EditorState>, cx: &App) -> bool {
        let state = editor.read(cx);
        editor.entity_id() == self.id
            && !state.is_composing()
            && ropes_are_instances(&self.source, state.text())
    }

    pub(crate) fn result_parts(
        &self,
        selected: usize,
        desk: &Desk,
    ) -> Option<(AnyElement, AnyElement)> {
        match self.index()? {
            JumpIndex::Headings(index) => index.parts(selected, desk),
            JumpIndex::Blocks(_) => self.block_parts(selected, desk),
        }
    }

    fn total(&self) -> usize {
        match self.index() {
            Some(JumpIndex::Headings(index)) => index.total(),
            Some(JumpIndex::Blocks(index)) => index.total(),
            None => 0,
        }
    }

    pub(crate) fn position(&self, d: &Desk, selected: usize) -> Div {
        let count = self.total();
        let index = self.offset() + selected;
        if selected < headings::PAGE && index < count {
            return hotkeys::palette_position(d, index, count);
        }
        let start = (self.offset() + 1).min(count);
        let end = (self.offset() + headings::PAGE).min(count);
        div()
            .flex_none()
            .text_xs()
            .text_color(d.muted_text())
            .child(format!("{start}–{end} / {count}"))
    }

    pub(crate) fn page_token(&self, token: &str, selected: usize, stale: bool) -> String {
        crate::mcp_session::digest_hex(
            &json!([
                token,
                format!("{:?}", self.id),
                self.reading,
                self.offset(),
                self.total(),
                selected,
                stale
            ])
            .to_string(),
        )
    }
}

pub(crate) struct JumpPage<'a> {
    pub target: &'a Target,
    pub token: &'a str,
    pub query: &'a str,
    pub rows: &'a [(String, Cmd)],
    pub viewport: hotkeys::PickerViewport<'a>,
    pub language: vault::UiLanguage,
    pub busy: bool,
    pub stale: bool,
    pub error: &'a str,
}

impl JumpPage<'_> {
    pub(crate) fn read(self, a: &Value) -> chekakobs_mcp::Reply {
        if a.get("section").is_some_and(|s| s != "rows") {
            return Err("Jump picker only has rows");
        }
        if (a.get("token").is_some() || a.get("itemOffset").is_some()) && a["token"] != self.token {
            return Err("Refresh desktop_picker before continuing");
        }
        let target = self.target;
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if offset > self.rows.len() {
            return Err("Invalid jump result offset");
        }
        let limit = a["limit"].as_u64().unwrap_or(25) as usize;
        let results = self.rows.iter().enumerate().skip(offset).take(limit).map(|(index,(label,cmd))|{
            let mut item = json!({"index":index,"label":label,"available":!self.busy && !self.stale,"pinned":null});
            if let Cmd::Page(to) = cmd {
                item["pageOffset"]=json!(to);
            } else if let Some(JumpIndex::Headings(headings))=target.index() {
                item["heading"]=json!(headings.info(index));
            } else if let Some(block)=target.block_info(index) {
                item["block"]=block;
            } else if let Ok(location)=target.resolve(self.query,self.language) {
                item["location"]=json!({"line":location.line,"columnUtf16":location.column});
            }
            item
        });
        let (rows, next) = crate::mcp_session::record_page(a, offset, self.rows.len(), results)?;
        let viewport = self.viewport.describe();
        let hint = self
            .rows
            .is_empty()
            .then(|| target.hint(self.query, self.language));
        let kind = if target.blocks {
            "block"
        } else if target.is_indexed() {
            "heading"
        } else {
            "line"
        };
        Ok(
            json!({"jumpPicker":true,"kind":kind,"reading":target.reading,"query":self.query,
            "viewport":viewport,"selected":viewport["selectedRow"],"pending":self.busy,"stale":self.stale,
            "error":self.error,"hint":hint,"token":self.token,"canCreate":false,"linkChoice":false,"section":"rows",
            "resultOffset":target.offset(),"resultCount":if target.is_indexed(){target.total()}else{self.rows.len()},
            "rows":rows,"total":self.rows.len(),"nextOffset":next}),
        )
    }
}
