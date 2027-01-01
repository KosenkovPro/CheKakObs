use super::*;
use gpui_component::slider::{Slider, SliderEvent, SliderState};
use std::time::{Duration, Instant};

pub(super) struct Setting {
    name: &'static str,
    english: &'static str,
    min: f32,
    max: f32,
    step: f32,
    button_step: f32,
}

impl Setting {
    const fn new(
        name: &'static str,
        english: &'static str,
        index: usize,
        step: f32,
        button_step: f32,
    ) -> Self {
        Self {
            name,
            english,
            min: vault::graph::PARAMETER_LIMITS[index].0,
            max: vault::graph::PARAMETER_LIMITS[index].1,
            step,
            button_step,
        }
    }
}

const SETTINGS: [Setting; 7] = [
    Setting::new("Размер узла", "Node size", 0, 0.01, 0.2),
    Setting::new("Толщина линии", "Line thickness", 1, 0.01, 0.2),
    Setting::new("Порог подписей", "Text fade threshold", 2, 0.01, 0.2),
    Setting::new("Притяжение", "Center force", 3, 0.01, 0.1),
    Setting::new("Отталкивание", "Repel force", 4, 0.1, 2.),
    Setting::new("Сила связи", "Link force", 5, 0.01, 0.2),
    Setting::new("Расстояние", "Link distance", 6, 1., 25.),
];

pub(super) struct Sliders {
    fields: [Entity<SliderState>; 7],
    depth: Entity<SliderState>,
    _events: Vec<Subscription>,
    due: Option<Instant>,
}

impl Sliders {
    pub(super) fn new(state: &vault::GraphState, cx: &mut Context<Desk>) -> Self {
        let o = &state.options;
        let values = [
            state.radius,
            state.thickness,
            state.fade,
            o.center,
            o.repel,
            o.strength,
            o.distance,
        ];
        let mut events = Vec::new();
        let fields = std::array::from_fn(|i| {
            let spec = &SETTINGS[i];
            let field = cx.new(|_| {
                SliderState::new()
                    .min(spec.min)
                    .max(spec.max)
                    .step(spec.step)
                    .default_value(values[i])
            });
            events.push(
                cx.subscribe(&field, move |desk, source, event: &SliderEvent, cx| {
                    let Some(g) = desk.graph.as_mut() else { return };
                    // A saved layout or another vault can replace all fields between events.
                    if g.sliders.fields[i] != source {
                        return;
                    }
                    let (value, release) = match event {
                        SliderEvent::Change(value) => (value.start(), false),
                        SliderEvent::Release(value) => (value.start(), true),
                    };
                    if !value.is_finite() {
                        return;
                    }
                    let changed = g.set_parameter(i, value);
                    if changed && i >= 3 {
                        g.sliders.due = Some(Instant::now() + Duration::from_millis(300));
                    }
                    if release && i >= 3 && g.sliders.due.is_some() {
                        desk.build_graph(false, cx);
                    }
                    cx.notify();
                }),
            );
            field
        });
        let depth = cx.new(|_| {
            SliderState::new()
                .min(Options::MIN_DEPTH as f32)
                .max(Options::MAX_DEPTH as f32)
                .step(1.)
                .default_value(o.depth as f32)
        });
        events.push(
            cx.subscribe(&depth, |desk, source, event: &SliderEvent, cx| {
                let Some(g) = desk.graph.as_mut() else { return };
                if g.sliders.depth != source || g.options.local.is_none() {
                    return;
                }
                let (value, release) = match event {
                    SliderEvent::Change(value) => (value.start(), false),
                    SliderEvent::Release(value) => (value.start(), true),
                };
                if !value.is_finite() {
                    return;
                }
                let next = (value.round() as usize).clamp(Options::MIN_DEPTH, Options::MAX_DEPTH);
                if next != g.options.depth {
                    // A previous depth must not replace the visible graph during
                    // the debounce interval. Release or the poll timer restarts it.
                    if g.loading {
                        g.cancel.store(true, Ordering::Relaxed);
                    }
                    g.options.depth = next;
                    g.sliders.due = Some(Instant::now() + Duration::from_millis(300));
                }
                if release && g.sliders.due.is_some() {
                    desk.build_graph(false, cx);
                }
                cx.notify();
            }),
        );
        Self {
            fields,
            depth,
            _events: events,
            due: None,
        }
    }
    pub(super) fn due(&self) -> bool {
        self.due.is_some_and(|time| Instant::now() >= time)
    }
    pub(super) fn applied(&mut self) {
        self.due = None;
    }
}

impl Graph {
    pub(super) fn adjust_depth(
        &mut self,
        delta: i32,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        if self.options.local.is_none() {
            return false;
        }
        let next = self
            .options
            .depth
            .saturating_add_signed(delta as isize)
            .clamp(Options::MIN_DEPTH, Options::MAX_DEPTH);
        if next == self.options.depth {
            return self.sliders.due.is_some();
        }
        self.options.depth = next;
        self.sliders
            .depth
            .update(cx, |field, cx| field.set_value(next as f32, w, cx));
        true
    }

    pub(super) fn depth_slider(&self, lang: vault::UiLanguage) -> impl IntoElement {
        let name = lang.text("Глубина", "Depth");
        div()
            .flex()
            .flex_col()
            .px_3()
            .pb_2()
            .gap_1()
            .child(
                Slider::new(&self.sliders.depth)
                    .horizontal()
                    .tab_stop(true)
                    .accessibility_label(name),
            )
            .when(
                !self.loading
                    && self.error.is_none()
                    && self
                        .applied
                        .as_ref()
                        .is_some_and(|p| p.options.depth == self.options.depth),
                |row| {
                    let count = self
                        .layout
                        .levels
                        .get(self.options.depth)
                        .copied()
                        .unwrap_or(0);
                    row.child(div().text_xs().child(format!(
                        "{} · {count}",
                        lang.text("Узлов на этом уровне", "Nodes at this depth")
                    )))
                },
            )
    }

    pub(super) fn parameter_limits(i: usize) -> (f32, f32) {
        (SETTINGS[i].min, SETTINGS[i].max)
    }
    pub(super) fn parameters(&self) -> [f32; 7] {
        let o = &self.options;
        [
            self.radius,
            self.thickness,
            self.fade,
            o.center,
            o.repel,
            o.strength,
            o.distance,
        ]
    }

    fn set_parameter(&mut self, i: usize, value: f32) -> bool {
        let Some(spec) = SETTINGS.get(i) else {
            return false;
        };
        let slot = match i {
            0 => &mut self.radius,
            1 => &mut self.thickness,
            2 => &mut self.fade,
            3 => &mut self.options.center,
            4 => &mut self.options.repel,
            5 => &mut self.options.strength,
            _ => &mut self.options.distance,
        };
        let next = ((value * 100.).round() / 100.).clamp(spec.min, spec.max);
        if *slot == next || !next.is_finite() {
            return false;
        }
        *slot = next;
        true
    }

    pub(super) fn adjust(
        &mut self,
        i: usize,
        delta: f32,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        let Some(&old) = self.parameters().get(i) else {
            return false;
        };
        if !self.set_parameter(i, old + delta) {
            return false;
        }
        let value = self.parameters()[i];
        self.sliders.fields[i].update(cx, |field, cx| field.set_value(value, w, cx));
        true
    }

    pub(super) fn reset_parameters(
        &mut self,
        forces: bool,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) -> bool {
        let o = Options::default();
        let defaults = [1., 1., 0., o.center, o.repel, o.strength, o.distance];
        if !forces {
            self.arrows = false;
            self.highlight = Default::default();
        }
        let mut changed = false;
        for i in if forces { 3..7 } else { 0..3 } {
            if self.set_parameter(i, defaults[i]) {
                changed = true;
            }
            self.sliders.fields[i].update(cx, |field, cx| field.set_value(defaults[i], w, cx));
        }
        changed
    }

    pub(super) fn parameter_panel(
        &self,
        mut panel: Stateful<Div>,
        forces: bool,
        desk: &Desk,
        cx: &Context<Desk>,
    ) -> Stateful<Div> {
        let values = self.parameters();
        for i in if forces { 3..7 } else { 0..3 } {
            let spec = &SETTINGS[i];
            let name = desk.appearance.language.text(spec.name, spec.english);
            let caption = if i == 6 {
                format!("{} {:.0}", name, values[i])
            } else {
                format!("{} {:.2}", name, values[i])
            };
            let button = |positive: bool| {
                desk.btn(
                    70030 + 2 * i + usize::from(positive),
                    if positive { "+" } else { "−" }.into(),
                    Cmd::GraphControl(Control::Value(
                        i,
                        if positive {
                            spec.button_step
                        } else {
                            -spec.button_step
                        },
                    )),
                    cx,
                )
            };
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .pb_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(button(false))
                            .child(caption)
                            .child(button(true)),
                    )
                    .child(
                        div().px_3().child(
                            Slider::new(&self.sliders.fields[i])
                                .horizontal()
                                .tab_stop(true)
                                .accessibility_label(name),
                        ),
                    ),
            );
        }
        let label = if forces {
            desk.appearance
                .language
                .text("Сбросить силы", "Reset forces")
        } else {
            desk.appearance
                .language
                .text("Сбросить отображение", "Reset display")
        };
        panel.child(desk.btn(
            70050 + usize::from(forces),
            label.into(),
            Cmd::GraphControl(Control::ResetParameters(forces)),
            cx,
        ))
    }
}
