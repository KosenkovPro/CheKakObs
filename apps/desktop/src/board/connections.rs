use super::*;
use std::collections::BTreeSet;

pub(super) struct Choice {
    pub key: &'static str,
    pub ru: &'static str,
    pub en: &'static str,
    pub nodes: BTreeSet<usize>,
}

#[derive(Default)]
struct DirectedNeighbors {
    incoming: BTreeSet<usize>,
    outgoing: BTreeSet<usize>,
}

impl DirectedNeighbors {
    fn include(&mut self, seeds: &BTreeSet<usize>, a: usize, b: usize, from: End, to: End) {
        let (other, near, far) = match (seeds.contains(&a), seeds.contains(&b)) {
            (true, false) => (b, from, to),
            (false, true) => (a, to, from),
            _ => return,
        };
        if near == End::Arrow {
            self.incoming.insert(other);
        }
        if far == End::Arrow {
            self.outgoing.insert(other);
        }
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
        // Groups participate only through explicit edges. Keep the undirected
        // component independent of the two one-hop arrow selections.
        let mut graph = vec![Vec::new(); self.data.nodes.len()];
        let mut directed = DirectedNeighbors::default();
        for edge in &self.data.edges {
            if let (Some(&a), Some(&b)) = (
                self.data.index.get(&edge.from_node),
                self.data.index.get(&edge.to_node),
            ) {
                graph[a].push(b);
                graph[b].push(a);
                directed.include(&seeds, a, b, edge.from_end, edge.to_end);
            }
        }
        let mut expanded = seeds.clone();
        let mut stack = Vec::new();
        for &i in &seeds {
            for &j in &graph[i] {
                if expanded.insert(j) {
                    stack.push(j);
                }
            }
        }
        if stack.is_empty() {
            return choices;
        }
        let direct = expanded.clone();
        while let Some(i) = stack.pop() {
            for &j in &graph[i] {
                if expanded.insert(j) {
                    stack.push(j);
                }
            }
        }
        choices.push(Choice {
            key: "neighbors",
            ru: "Добавить соседние карточки",
            en: "Add neighboring cards",
            nodes: direct,
        });
        for (key, ru, en, mut nodes) in [
            (
                "incoming",
                "Добавить источники входящих связей",
                "Add incoming neighbors",
                directed.incoming,
            ),
            (
                "outgoing",
                "Добавить цели исходящих связей",
                "Add outgoing neighbors",
                directed.outgoing,
            ),
        ] {
            if !nodes.is_empty() {
                nodes.extend(seeds.iter().copied());
                choices.push(Choice { key, ru, en, nodes });
            }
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
        let mut d = DirectedNeighbors::default();
        for (a, b, from, to) in [
            (0, 2, None, Arrow),
            (2, 0, Arrow, None),
            (3, 1, None, Arrow),
            (1, 4, Arrow, Arrow),
            (0, 5, None, None),
            (0, 1, Arrow, Arrow),
            (0, 0, Arrow, Arrow),
            (2, 6, None, Arrow),
        ] {
            d.include(&seeds, a, b, from, to);
        }
        assert_eq!(d.incoming, BTreeSet::from([3, 4]));
        assert_eq!(d.outgoing, BTreeSet::from([2, 4]));
    }
}
