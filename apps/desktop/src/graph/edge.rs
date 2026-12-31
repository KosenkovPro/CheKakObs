use super::*;

type P = Point<Pixels>;

/// One projected stroke. Its end tangent is also the arrow's axis.
pub(super) struct Stroke {
    pub start: P,
    pub control: Option<P>,
    pub end: P,
    pub wings: Option<[P; 2]>,
}

fn length(d: P) -> f32 {
    f32::from(d.x).hypot(f32::from(d.y))
}

pub(super) fn separate(
    arrows: bool,
    mode: vault::GraphHighlight,
    center: Option<usize>,
    from: usize,
    to: usize,
) -> bool {
    arrows || (mode != vault::GraphHighlight::Both && (center == Some(from) || center == Some(to)))
}

impl Stroke {
    pub fn project(
        p: P,
        q: P,
        radii: [Pixels; 2],
        bend: bool,
        arrows: bool,
        thickness: f32,
    ) -> Self {
        let straight = Self {
            start: p,
            control: None,
            end: q,
            wings: None,
        };
        if !bend && !arrows {
            return straight;
        }
        let d = q - p;
        let span = length(d);
        let [a, b] = radii.map(f32::from);
        let gap = span - a - b;
        if gap <= 1. {
            return straight;
        }
        let unit = d * (1. / span);
        // Reversing the edge reverses this normal, separating reciprocal links.
        let control = bend.then(|| {
            let bow = (10. + thickness * 2. + gap * 0.045)
                .min(32.)
                .min(span * 0.30);
            p + unit * (a + gap * 0.5) + point(-unit.y, unit.x) * bow
        });
        let (start, end, axis) = if let Some(c) = control {
            let v = c - p;
            let u = (q - c) * (1. / length(q - c));
            (p + v * (a / length(v)), q - u * b, u)
        } else {
            (p + unit * a, q - unit * b, unit)
        };
        let wings = (arrows && gap > 7.).then(|| {
            let base = end - axis * 7.;
            let side = point(-axis.y, axis.x) * 4.;
            [base + side, base - side]
        });
        Self {
            start,
            control,
            end,
            wings,
        }
    }

    pub fn draw(&self, path: &mut PathBuilder) {
        path.move_to(self.start);
        if let Some(c) = self.control {
            path.curve_to(self.end, c);
        } else {
            path.line_to(self.end);
        }
        if let Some([a, b]) = self.wings {
            path.move_to(a);
            path.line_to(self.end);
            path.line_to(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vault::GraphHighlight::{Both, Incoming, Outgoing};

    #[test]
    fn reverse_lookup_uses_filtered_edges_in_layout_order() {
        let data = Layout {
            nodes: [7, 2, 11]
                .map(|id| vault::graph::Vertex {
                    id,
                    pinned: false,
                    x: 0.,
                    y: 0.,
                    degree: 0,
                    incoming: 0,
                    hops: None,
                })
                .into_iter()
                .collect(),
            edges: vec![(2, 1, 4), (0, 1, 1), (1, 2, 1), (2, 2, 3)],
            ..Default::default()
        };
        let pairs = connections::Connections::build(&Index::default(), &data, || false).unwrap();
        assert_eq!(pairs.reverse(0), Some(2));
        assert_eq!(pairs.reverse(2), Some(0));
        assert_eq!(pairs.reverse(1), None);
        assert_eq!(pairs.reverse(3), None);
        assert!(!separate(false, Both, Some(1), 2, 1));
        assert!(separate(false, Incoming, Some(1), 2, 1));
        assert!(separate(false, Outgoing, Some(1), 2, 1));
        assert!(!separate(false, Incoming, Some(0), 2, 1));
        assert!(separate(true, Both, None, 2, 1));
    }

    #[test]
    fn opposite_arcs_end_on_asymmetric_dots_and_short_strokes_omit_arrows() {
        let p = point(px(0.), px(0.));
        let q = point(px(96.), px(0.));
        let r = [px(5.), px(17.)];
        let f = Stroke::project(p, q, r, true, true, 1.);
        let b = Stroke::project(q, p, [r[1], r[0]], true, true, 1.);
        assert!(f.control.unwrap().y > px(0.) && b.control.unwrap().y < px(0.));
        assert!((length(f.end - q) - 17.).abs() < 0.001);
        assert!((length(b.end - p) - 5.).abs() < 0.001);
        assert!(f.wings.is_some() && b.wings.is_some());
        assert!(Stroke::project(p, p, r, true, true, 1.).control.is_none());
        assert!(
            Stroke::project(p, point(px(27.), px(0.)), r, true, true, 1.)
                .wings
                .is_none()
        );
    }
}
