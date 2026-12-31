use super::*;
use serde_json::{Value, json};

pub(crate) fn paths<'a>(
    paths: &'a [String],
    query: &str,
) -> impl Iterator<Item = (usize, &'a String)> {
    let lower = query.to_lowercase();
    paths
        .iter()
        .enumerate()
        .filter(move |(_, path)| lower.is_empty() || path.to_lowercase().contains(&lower))
}

pub(crate) fn title(path: &str, query: &str, light: bool) -> StyledText {
    let marks = literal_ranges(path, &query.to_lowercase());
    QuickLabel::paint_fields(path, "", &marks, &[], light).0
}

pub(crate) struct Page<'a> {
    pub token: &'a str,
    pub query: &'a str,
    pub viewport: hotkeys::PickerViewport<'a>,
    pub busy: bool,
    pub stale: bool,
    pub error: &'a str,
}

impl Page<'_> {
    pub fn read<'a>(
        &self,
        args: &Value,
        vault: &vault::Vault,
        paths: impl ExactSizeIterator<Item = &'a str>,
    ) -> chekakobs_mcp::Reply {
        if args.get("section").is_some_and(|s| s != "rows") {
            return Err("Link choices only have rows");
        }
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        let limit = args["limit"].as_u64().unwrap_or(25) as usize;
        let total = paths.len();
        if offset > total {
            return Err("Invalid link choice offset");
        }
        if (args.get("token").is_some() || args.get("itemOffset").is_some())
            && args["token"] != self.token
        {
            return Err("Link choices changed. Refresh desktop_picker");
        }
        let query = self.query.to_lowercase();
        let records = paths.enumerate().skip(offset).take(limit).map(|(index,path)| {
            let ranges = literal_ranges(path,&query).into_iter().map(|r| [r.start,r.end]).collect::<Vec<_>>();
            json!({"index":index,"label":path,"targetKind":vault.document_kind_at(path),"available":!self.stale && !self.busy,"ranges":ranges})
        });
        let (rows, next) = crate::mcp_session::record_page(args, offset, total, records)?;
        let viewport = self.viewport.describe();
        Ok(
            json!({"token":self.token,"linkChoice":true,"selected":viewport["selectedRow"],
            "viewport":viewport,"section":"rows","pending":self.busy,"canCreate":false,
            "stale":self.stale,"query":self.query,"error":self.error,"rows":rows,
            "total":total,"nextOffset":next}),
        )
    }
}
