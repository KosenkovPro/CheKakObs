use super::*;
use std::collections::BTreeSet;

pub(super) struct Choice {
    pub key: &'static str,
    pub ru: &'static str,
    pub en: &'static str,
    pub nodes: BTreeSet<usize>,
}

#[derive(Clone, Copy)]
enum Direction {
    Any,
    Incoming,
    Outgoing,
}

struct Hop {
    node: usize,
    incoming: bool,
    outgoing: bool,
}

impl Hop {
    fn allowed(&self, direction: Direction) -> bool {
        match direction {
            Direction::Any => true,
            Direction::Incoming => self.incoming,
            Direction::Outgoing => self.outgoing,
        }
    }
}

struct Connections(Vec<Vec<Hop>>);

impl Connections {
    fn new(count: usize) -> Self {
        Self((0..count).map(|_| Vec::new()).collect())
    }

    fn include(&mut self, a: usize, b: usize, from: End, to: End) {
        if a == b {
            return;
        }
        self.0[a].push(Hop {
            node: b,
            incoming: from == End::Arrow,
            outgoing: to == End::Arrow,
        });
        self.0[b].push(Hop {
            node: a,
            incoming: to == End::Arrow,
            outgoing: from == End::Arrow,
        });
    }

    // Visit every selected root before expanding any newly found node.
    // The first frontier defines one-hop actions even in a cycle.
    fn reach(
        &self,
        seeds: &BTreeSet<usize>,
        direction: Direction,
    ) -> Option<(BTreeSet<usize>, BTreeSet<usize>)> {
        let mut seen = vec![false; self.0.len()];
        let mut queue = Vec::with_capacity(self.0.len());
        for &seed in seeds {
            seen[seed] = true;
            queue.push(seed);
        }
        let mut first = 0;
        let mut cursor = 0;
        while cursor < queue.len() {
            let at = queue[cursor];
            cursor += 1;
            for hop in &self.0[at] {
                if !seen[hop.node] && hop.allowed(direction) {
                    seen[hop.node] = true;
                    queue.push(hop.node);
                }
            }
            if cursor == seeds.len() {
                first = queue.len();
                if first == seeds.len() {
                    return None;
                }
            }
        }
        if first == 0 {
            return None;
        }
        let direct = queue[..first].iter().copied().collect();
        let all = seen
            .into_iter()
            .enumerate()
            .filter_map(|(i, visited)| visited.then_some(i))
            .collect();
        Some((direct, all))
    }
}

impl View {
    pub(super) fn group_choices(&self) -> Vec<Choice> {
        if !self.selection_navigation_ready() || self.selected_edge.is_some() {
            return vec![];
        }
        let selected = self.selection();
        let mut choices = Vec::new();
        if let Some(parent) = self.data.enclosing_group(&selected) {
            choices.push(Choice {
                key: "parentGroup",
                ru: "Выделить родительскую группу",
                en: "Select enclosing group",
                nodes: [parent].into(),
            });
        }
        if let Some(mut members) = self.data.group_contents(&selected)
            && !members.is_empty()
        {
            if selected
                .iter()
                .all(|&i| matches!(self.data.nodes[i].kind, Kind::Group { .. }))
            {
                choices.push(Choice {
                    key: "groupContents",
                    ru: "Выделить содержимое групп",
                    en: "Select group contents",
                    nodes: members.clone(),
                });
            }
            members.extend(selected);
            choices.push(Choice {
                key: "withContents",
                ru: "Добавить содержимое к выделению",
                en: "Include group contents",
                nodes: members,
            });
        }
        choices
    }

    fn selection_navigation_ready(&self) -> bool {
        let size = self.bounds.get().size;
        self.viewport_ready()
            && self.external.is_none()
            && !self.options_open
            && size.width > px(0.)
            && size.height > px(48.)
    }

    pub(super) fn connection_choices(&self) -> Vec<Choice> {
        if !self.selection_navigation_ready() {
            return vec![];
        }
        let mut choices = Vec::new();
        if let Some(i) = self.selected_edge {
            let Some(edge) = self.data.edges.get(i) else {
                return choices;
            };
            let (Some(&from), Some(&to)) = (
                self.data.index.get(&edge.from_node),
                self.data.index.get(&edge.to_node),
            ) else {
                return choices;
            };
            choices.push(Choice {
                key: "fromNode",
                ru: "К началу связи",
                en: "Go to start card",
                nodes: [from].into(),
            });
            if from != to {
                choices.push(Choice {
                    key: "toNode",
                    ru: "К концу связи",
                    en: "Go to end card",
                    nodes: [to].into(),
                });
                choices.push(Choice {
                    key: "endpoints",
                    ru: "Выделить обе карточки",
                    en: "Select both cards",
                    nodes: [from, to].into(),
                });
            }
            return choices;
        }
        let seeds = self.selection();
        if seeds.is_empty() || seeds.len() == self.data.nodes.len() {
            return choices;
        }
        // A group participates through its own edges. Its members can be
        // included explicitly before traversal via the withContents action.
        let mut graph = Connections::new(self.data.nodes.len());
        for edge in &self.data.edges {
            if let (Some(&a), Some(&b)) = (
                self.data.index.get(&edge.from_node),
                self.data.index.get(&edge.to_node),
            ) {
                graph.include(a, b, edge.from_end, edge.to_end);
            }
        }
        let Some((direct, expanded)) = graph.reach(&seeds, Direction::Any) else {
            return choices;
        };
        choices.push(Choice {
            key: "neighbors",
            ru: "Добавить соседние карточки",
            en: "Add neighboring cards",
            nodes: direct,
        });
        if let Some((direct, all)) = graph.reach(&seeds, Direction::Incoming) {
            choices.push(Choice {
                key: "incoming",
                ru: "Добавить источники входящих связей",
                en: "Add incoming neighbors",
                nodes: direct,
            });
            choices.push(Choice {
                key: "upstream",
                ru: "Выделить всю цепочку против стрелок",
                en: "Select all upstream cards",
                nodes: all,
            });
        }
        if let Some((direct, all)) = graph.reach(&seeds, Direction::Outgoing) {
            choices.push(Choice {
                key: "outgoing",
                ru: "Добавить цели исходящих связей",
                en: "Add outgoing neighbors",
                nodes: direct,
            });
            choices.push(Choice {
                key: "downstream",
                ru: "Выделить всю цепочку по стрелкам",
                en: "Select all downstream cards",
                nodes: all,
            });
        }
        choices.push(Choice {
            key: "component",
            ru: "Выделить все связанные карточки",
            en: "Select all connected cards",
            nodes: expanded,
        });
        choices
    }

    pub(super) fn select_related(&mut self, key: &str) -> Option<usize> {
        let choices = match key {
            "groupContents" | "withContents" | "parentGroup" => self.group_choices(),
            _ => self.connection_choices(),
        };
        let choice = choices.into_iter().find(|c| c.key == key)?;
        let count = choice.nodes.len();
        self.set_nodes(choice.nodes);
        self.frame_selection();
        Some(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directed_neighbors_use_arrowheads_across_the_original_selection_only() {
        use End::{Arrow, None};
        let seeds = [0, 1].into();
        let mut d = Connections::new(9);
        for (a, b, from, to) in [
            (0, 2, None, Arrow),
            (2, 0, Arrow, None),
            (3, 1, None, Arrow),
            (1, 4, Arrow, Arrow),
            (0, 5, None, None),
            (0, 1, Arrow, Arrow),
            (0, 0, Arrow, Arrow),
            (2, 6, None, Arrow),
            (6, 2, None, Arrow),
            (7, 3, None, Arrow),
            (4, 8, None, None),
            (7, 3, None, Arrow),
        ] {
            d.include(a, b, from, to);
        }
        let (sources, upstream) = d.reach(&seeds, Direction::Incoming).unwrap();
        assert_eq!(sources, BTreeSet::from([0, 1, 3, 4]));
        assert_eq!(upstream, BTreeSet::from([0, 1, 3, 4, 7]));
        let (targets, downstream) = d.reach(&seeds, Direction::Outgoing).unwrap();
        assert_eq!(targets, BTreeSet::from([0, 1, 2, 4]));
        assert_eq!(downstream, BTreeSet::from([0, 1, 2, 4, 6]));
        let (direct, component) = d.reach(&seeds, Direction::Any).unwrap();
        assert_eq!(direct, BTreeSet::from([0, 1, 2, 3, 4, 5]));
        assert_eq!(component, (0..9).collect::<BTreeSet<_>>());
        assert!(d.reach(&[5].into(), Direction::Incoming).is_none());
        assert!(d.reach(&[7].into(), Direction::Incoming).is_none());
    }
}
