//! Session-local IDs preserve the same group, slot and editor checks as the tab switcher.
use super::*;
use chekakobs_mcp::Reply;
use serde_json::{Value, json};

#[derive(Default)]
pub(crate) struct Views {
    revision: u64,
    hits: Vec<Hit>,
}

const STALE: &str = "View list changed. Read desktop_views again from offset zero.";

impl Views {
    fn refresh(&mut self, desk: &Desk) {
        let next = desk.open_tab_hits();
        if self.revision == 0
            || self.hits.len() != next.len()
            || self
                .hits
                .iter()
                .zip(&next)
                .any(|(a, b)| !a.same(b) || a.title != b.title || a.details != b.details)
        {
            self.revision += 1;
            self.hits = next;
        }
    }

    pub(crate) fn page(&mut self, desk: &Desk, args: &Value, offset: usize, limit: usize) -> Reply {
        self.refresh(desk);
        if (offset > 0 || args.get("snapshot").is_some()) && args["snapshot"] != self.revision {
            return Err(STALE);
        }
        let total = self.hits.len();
        let order = desk.grid.group_order();
        let views = self.hits.iter().enumerate().skip(offset).take(limit).map(|(i,h)| {
            let (kind,path) = match &h.pick {
                Pick::Note(path) => ("note",Some(path.as_str())),
                Pick::File(path) => ("file",Some(path.as_str())),
                Pick::Blank(_) if h.editor.is_some() => ("linked",h.editor.and_then(|id|desk.link_source(id)).map(|t|t.n.path.as_str())),
                Pick::Blank(_) => ("blank",None),
                _ if h.place==Place::Graph => ("graph",None),
                _ => ("web",None),
            };
            let window = match h.place {
                Place::Window(w)|Place::Detached(w) => format!("{:?}",w.window_id()),
                _ => "main".to_owned(),
            };
            let group = match h.place {
                Place::Main(target) => {
                    let side = usize::from(desk.split.as_ref().is_some_and(|p|p.state.second_active));
                    let id = match target {
                        PaneTarget::Active => Some(side),
                        PaneTarget::Secondary => Some(side^1),
                        PaneTarget::Branch(editor) => desk.grid.branches.iter().position(|(_,p)|p.mirror.entity_id()==editor).map(|i|i+2),
                    };
                    id.and_then(|id|order.iter().position(|n|*n==id)).map(|n|n+1)
                }
                _ => None,
            };
            let selected_note = match (h.place,&h.pick) {
                (_,Pick::Blank(_)) if h.editor.is_some() => Some(h.selected_link(desk).is_some()),
                (Place::Main(PaneTarget::Active),Pick::Note(_)) => Some(!desk.special_view()
                    && desk.graph.is_none() && desk.tabs.get(desk.active).is_some_and(|t|Some(t.e.entity_id())==h.editor)),
                (Place::Main(_),Pick::Note(_)) => Some(false),
                (Place::Window(w),Pick::Note(_)) => Some(!desk.window_blanks.get(&w.window_id()).is_some_and(|b|b.iter().any(|v|*v))
                    && desk.window_tab(w).is_some_and(|t|Some(t.e.entity_id())==h.editor)),
                _ => None,
            };
            json!({"selectedNote":selected_note,"view":format!("{}-{}",self.revision,i),"kind":kind,"path":path,"window":window,
                "group":group,"title":h.title.chars().take(512).collect::<String>(),
                "details":h.details.chars().take(512).collect::<String>()})
        }).collect::<Vec<_>>();
        Ok(
            json!({"views":views,"snapshot":self.revision,"total":total,"nextOffset":(offset+limit<total).then_some(offset+limit)}),
        )
    }

    pub(crate) fn resolve(&mut self, desk: &Desk, args: &Value) -> Result<Hit, &'static str> {
        if self.revision == 0 {
            return Err(STALE);
        }
        self.refresh(desk);
        let (version, index) = args["view"]
            .as_str()
            .and_then(|v| v.split_once('-'))
            .ok_or(STALE)?;
        if version.parse::<u64>().ok() != Some(self.revision) {
            return Err(STALE);
        }
        index
            .parse::<usize>()
            .ok()
            .and_then(|i| self.hits.get(i))
            .cloned()
            .ok_or(STALE)
    }
}

impl Hit {
    pub(crate) fn selected_link(
        &self,
        desk: &Desk,
    ) -> Option<(Option<AnyWindowHandle>, usize, EntityId)> {
        let Pick::Blank(i) = self.pick else {
            return None;
        };
        let id = self.editor?;
        let (handle, row) = match self.place {
            Place::Main(PaneTarget::Active)
                if desk.empty_index() == Some(i) && desk.graph.is_none() =>
            {
                (None, &desk.main_links[0])
            }
            Place::Window(h) if desk.window_blanks.get(&h.window_id())?.get(i) == Some(&true) => {
                (Some(h), desk.window_rows.get(&h.window_id())?)
            }
            _ => return None,
        };
        (row.links.get(&i)?.source == id && self.slot.as_ref() == Some(&SlotIdentity::at(row, i)))
            .then_some((handle, i, id))
    }

    pub(crate) fn in_main(&self) -> bool {
        matches!(self.place, Place::Main(_) | Place::Web | Place::Graph)
    }

    pub(crate) fn main_editor(&self, id: EntityId) -> bool {
        self.place == Place::Main(PaneTarget::Active)
            && matches!(self.pick, Pick::Note(_))
            && self.editor == Some(id)
    }

    pub(crate) fn popout_editor(&self) -> Option<(AnyWindowHandle, EntityId)> {
        if let (Place::Window(h), Pick::Note(_)) = (self.place, &self.pick) {
            Some((h, self.editor?))
        } else {
            None
        }
    }
}
