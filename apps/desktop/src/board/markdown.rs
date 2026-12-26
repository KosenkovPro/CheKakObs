use super::*;
use vault::{
    ColumnAlignment,
    board::{CardPreview, CardStyle},
};

impl Desk {
    pub(super) fn card_markdown(
        &self,
        view: &View,
        node: &Node,
        preview: &CardPreview,
        cx: &Context<Self>,
    ) -> AnyElement {
        let render = |range| self.card_text(view, node, &preview.line, range, cx);
        if preview.blocks.is_empty() {
            return render(0..preview.text.len());
        }
        let scale = view.scale().min(4.);
        let height = f32::from(view.screen(node).size.height);
        let stroke = rgb(if self.appearance.light {
            0xd6d2df
        } else {
            0x47454f
        });
        let shade = rgb(if self.appearance.light {
            0xf0edf6
        } else {
            0x2d2b34
        });
        let mut stack = div().flex().flex_col().min_w_0().w_full();
        let mut top = 0.;
        // The node clips overflow. Stop laying out rows guaranteed to be
        // below its lower edge, even if none of the cells wrap.
        for block in &preview.blocks {
            if top >= height {
                break;
            }
            let mut item = div().min_w_0().w_full().flex_none();
            let mut line_height = 23.;
            match &block.style {
                CardStyle::Heading(level) => {
                    let size = match level {
                        1 => 26.,
                        2 => 23.,
                        3 => 20.,
                        _ => 17.,
                    };
                    line_height = size + 7.;
                    item = item
                        .text_size(px(size * scale))
                        .line_height(px(line_height * scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(render(block.text.clone()));
                }
                CardStyle::Code => {
                    item = item
                        .bg(shade)
                        .rounded_sm()
                        .font_family(crate::fonts::mono())
                        .text_size(px(14. * scale))
                        .p(px(6. * scale))
                        .child(render(block.text.clone()));
                }
                CardStyle::Paragraph => {
                    if block.text.is_empty() {
                        item = item.h(px(line_height * scale));
                    } else {
                        item = item.child(render(block.text.clone()));
                    }
                }
                CardStyle::Table {
                    header,
                    align,
                    cells,
                } => {
                    item = item
                        .flex()
                        .border_l_1()
                        .border_b_1()
                        .border_color(stroke)
                        .when(*header, |d| {
                            d.border_t_1().bg(shade).font_weight(FontWeight::SEMIBOLD)
                        });
                    for (range, alignment) in cells.iter().zip(align.iter()) {
                        let mut cell = div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .min_h(px(line_height * scale))
                            .border_r_1()
                            .border_color(stroke)
                            .px(px(5. * scale))
                            .py(px(2. * scale))
                            .when(*alignment == ColumnAlignment::Right, |d| d.justify_end())
                            .when(*alignment == ColumnAlignment::Center, |d| {
                                d.justify_center()
                            });
                        if !range.is_empty() {
                            cell = cell
                                .child(div().min_w_0().max_w_full().child(render(range.clone())));
                        }
                        item = item.child(cell);
                    }
                }
            }
            top += line_height * scale;
            stack = stack.child(item);
        }
        stack.into_any_element()
    }
}
