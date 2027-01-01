use super::*;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Search,
    SearchContext,
    ClearQuery,
    CopyBlock,
    CopyViewLink,
    CodeBlock,
    Filter,
    GroupRows,
    SelectRows,
    SelectColumns,
    ColumnWidth,
    Sum,
    Formula,
    DeleteView,
    MoveView,
    RenameView,
    PropertyText,
    PropertyNumber,
    PropertyBoolean,
    PropertyList,
    Globe,
    Confirm,
    New,
    Graph,
    Bookmark,
    PinView,
    SaveConflict,
    ExpandPreview,
    ShrinkPreview,
    SwitchEditor,
    Terminal,
    Layout,
    Calendar,
    Template,
    Tag,
    Dice,
    Clock,
    Reopen,
    Refresh,
    Merge,
    Extract,
    Dock,
    Present,
    Mic,
    Upload,
    Sync,
    Settings,
    FolderPlus,
    SortFiles,
    LocateFile,
    FollowFile,
    FoldFolders,
    UnfoldFolders,
    ChevronLeft,
    ChevronRight,
    ChevronUp,
    ChevronDown,
    Folder,
    Read,
    Add,
    File,
    Canvas,
    Table,
    Cards,
    CellRange,
    Close,
    Left,
    Right,
    Back,
    Forward,
    More,
    Detach,
    Incoming,
    Outgoing,
    Outline,
    Mention,
    TabList,
    Footnote,
}

impl Desk {
    pub(super) fn glyph(&self, icon: Icon, size: f32) -> impl IntoElement {
        Self::themed_glyph(icon, size, self.appearance.light)
    }

    pub(super) fn themed_glyph(icon: Icon, size: f32, light: bool) -> impl IntoElement {
        let color = rgb(if light { 0x56545f } else { 0xbcbac5 });
        Self::colored_glyph(icon, size, color)
    }

    pub(super) fn colored_glyph(icon: Icon, size: f32, color: Rgba) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                let mut path = PathBuilder::stroke(px(size / 12.));
                let pos =
                    |x: f32, y: f32| bounds.origin + point(px(x * size / 24.), px(y * size / 24.));
                let mut stroke = |points: &[(i8, i8)]| {
                    for (i, &(x, y)) in points.iter().enumerate() {
                        let p = pos(x.into(), y.into());
                        if i == 0 {
                            path.move_to(p)
                        } else {
                            path.line_to(p)
                        }
                    }
                };
                use Icon::*;
                let rays: &[&[(i8, i8)]] = match icon {
                    Search => &[&[(15, 15), (21, 21)]],
                    SearchContext => &[
                        &[(5, 4), (19, 4)],
                        &[(5, 20), (19, 20)],
                        &[(3, 8), (21, 8), (21, 16), (3, 16), (3, 8)],
                        &[(7, 12), (17, 12)],
                    ],
                    ClearQuery => &[
                        &[(2, 12), (8, 5), (22, 5), (22, 19), (8, 19), (2, 12)],
                        &[(12, 9), (18, 15)],
                        &[(12, 15), (18, 9)],
                    ],
                    CopyViewLink => &[
                        &[
                            (10, 7),
                            (13, 4),
                            (16, 3),
                            (19, 4),
                            (21, 7),
                            (20, 10),
                            (16, 14),
                        ],
                        &[
                            (14, 17),
                            (11, 20),
                            (8, 21),
                            (5, 20),
                            (3, 17),
                            (4, 14),
                            (8, 10),
                        ],
                        &[(8, 16), (16, 8)],
                    ],
                    CopyBlock => &[
                        &[(8, 8), (21, 8), (21, 21), (8, 21), (8, 8)],
                        &[(5, 16), (3, 16), (3, 3), (16, 3), (16, 5)],
                    ],
                    CodeBlock => &[
                        &[(7, 6), (2, 12), (7, 18)],
                        &[(17, 6), (22, 12), (17, 18)],
                        &[(14, 3), (10, 21)],
                    ],
                    Filter => &[&[
                        (2, 4),
                        (22, 4),
                        (14, 13),
                        (14, 19),
                        (10, 21),
                        (10, 13),
                        (2, 4),
                    ]],
                    SelectRows => &[
                        &[(3, 4), (21, 4)],
                        &[(3, 9), (21, 9), (21, 15), (3, 15), (3, 9)],
                        &[(3, 20), (21, 20)],
                    ],
                    SelectColumns => &[
                        &[(4, 3), (4, 21)],
                        &[(9, 3), (15, 3), (15, 21), (9, 21), (9, 3)],
                        &[(20, 3), (20, 21)],
                    ],
                    GroupRows => &[
                        &[(3, 3), (21, 3), (21, 10), (3, 10), (3, 3)],
                        &[(3, 14), (21, 14), (21, 21), (3, 21), (3, 14)],
                    ],
                    ColumnWidth => &[
                        &[(3, 3), (3, 21)],
                        &[(21, 3), (21, 21)],
                        &[(6, 12), (18, 12)],
                        &[(10, 8), (6, 12), (10, 16)],
                        &[(14, 8), (18, 12), (14, 16)],
                    ],
                    Sum => &[&[
                        (19, 7),
                        (19, 4),
                        (5, 4),
                        (13, 12),
                        (5, 20),
                        (19, 20),
                        (19, 17),
                    ]],
                    Formula => &[
                        &[(13, 4), (11, 3), (9, 4), (6, 20), (4, 21), (2, 20)],
                        &[(4, 10), (12, 10)],
                        &[(13, 12), (21, 20)],
                        &[(21, 12), (13, 20)],
                    ],
                    DeleteView => &[
                        &[(2, 6), (22, 6)],
                        &[(9, 5), (9, 3), (15, 3), (15, 5)],
                        &[(5, 6), (6, 21), (18, 21), (19, 6)],
                        &[(10, 9), (10, 18)],
                        &[(14, 9), (14, 18)],
                    ],
                    MoveView => &[
                        &[(7, 7), (2, 12), (7, 17)],
                        &[(17, 7), (22, 12), (17, 17)],
                        &[(2, 12), (22, 12)],
                    ],
                    RenameView => &[
                        &[(4, 15), (16, 3), (21, 8), (9, 20), (3, 21), (4, 15)],
                        &[(13, 6), (18, 11)],
                        &[(13, 21), (22, 21)],
                    ],
                    PropertyText => &[
                        &[(4, 8), (4, 5), (20, 5), (20, 8)],
                        &[(12, 5), (12, 20)],
                        &[(8, 20), (16, 20)],
                    ],
                    PropertyNumber => &[
                        &[(10, 3), (6, 21)],
                        &[(18, 3), (14, 21)],
                        &[(4, 9), (22, 9)],
                        &[(2, 15), (20, 15)],
                    ],
                    PropertyBoolean => &[
                        &[(21, 11), (21, 20), (3, 20), (3, 4), (15, 4)],
                        &[(7, 11), (11, 15), (21, 4)],
                    ],
                    PropertyList => &[
                        &[(8, 5), (22, 5)],
                        &[(8, 12), (22, 12)],
                        &[(8, 19), (22, 19)],
                    ],
                    SortFiles => &[
                        &[(6, 3), (6, 21)],
                        &[(2, 17), (6, 21), (10, 17)],
                        &[(11, 5), (21, 5)],
                        &[(11, 10), (18, 10)],
                        &[(11, 15), (15, 15)],
                    ],
                    FollowFile => &[
                        &[(6, 2), (18, 2)],
                        &[(3, 7), (21, 7), (21, 17), (3, 17), (3, 7)],
                        &[(6, 22), (18, 22)],
                    ],
                    LocateFile => &[
                        &[(12, 1), (12, 6)],
                        &[(12, 18), (12, 23)],
                        &[(1, 12), (6, 12)],
                        &[(18, 12), (23, 12)],
                    ],
                    FoldFolders => &[&[(5, 4), (12, 10), (19, 4)], &[(5, 20), (12, 14), (19, 20)]],
                    UnfoldFolders => &[&[(5, 9), (12, 3), (19, 9)], &[(5, 15), (12, 21), (19, 15)]],
                    ChevronLeft => &[&[(16, 5), (9, 12), (16, 19)]],
                    ChevronRight => &[&[(8, 5), (15, 12), (8, 19)]],
                    ChevronUp => &[&[(5, 16), (12, 9), (19, 16)]],
                    ChevronDown => &[&[(5, 8), (12, 15), (19, 8)]],
                    Confirm => &[&[(4, 12), (9, 17), (20, 6)]],
                    Globe => &[
                        &[(3, 12), (21, 12)],
                        &[
                            (12, 3),
                            (9, 7),
                            (8, 12),
                            (9, 17),
                            (12, 21),
                            (15, 17),
                            (16, 12),
                            (15, 7),
                            (12, 3),
                        ],
                    ],
                    New => &[
                        &[(12, 4), (4, 4), (4, 20), (20, 20), (20, 12)],
                        &[(10, 14), (11, 10), (19, 2), (22, 5), (14, 13), (10, 14)],
                    ],
                    Graph => &[
                        &[(6, 8), (10, 16)],
                        &[(8, 6), (16, 8)],
                        &[(18, 11), (14, 16)],
                    ],
                    ExpandPreview => &[
                        &[(3, 10), (3, 3), (10, 3)],
                        &[(14, 3), (21, 3), (21, 10)],
                        &[(3, 14), (3, 21), (10, 21)],
                        &[(14, 21), (21, 21), (21, 14)],
                    ],
                    ShrinkPreview => &[
                        &[(3, 9), (9, 9), (9, 3)],
                        &[(15, 3), (15, 9), (21, 9)],
                        &[(3, 15), (9, 15), (9, 21)],
                        &[(15, 21), (15, 15), (21, 15)],
                    ],
                    SaveConflict => &[
                        &[(12, 3), (22, 21), (2, 21), (12, 3)],
                        &[(12, 9), (12, 14)],
                        &[(12, 16), (12, 18)],
                    ],
                    PinView => &[
                        &[
                            (15, 3),
                            (21, 9),
                            (18, 9),
                            (13, 14),
                            (13, 19),
                            (5, 11),
                            (10, 11),
                            (15, 6),
                            (15, 3),
                        ],
                        &[(9, 15), (3, 21)],
                    ],
                    SwitchEditor => &[
                        &[(10, 5), (3, 5), (3, 20), (17, 20), (17, 14)],
                        &[(9, 14), (21, 2)],
                        &[(13, 2), (21, 2), (21, 10)],
                    ],
                    Bookmark => &[&[
                        (5, 21),
                        (5, 4),
                        (6, 3),
                        (18, 3),
                        (19, 4),
                        (19, 21),
                        (12, 16),
                        (5, 21),
                        (5, 19),
                    ]],
                    Terminal => &[&[(4, 5), (11, 12), (4, 19)], &[(12, 19), (21, 19)]],
                    Layout => &[
                        &[(3, 4), (21, 4), (21, 20), (3, 20), (3, 3)],
                        &[(10, 4), (10, 20)],
                        &[(10, 12), (21, 12)],
                    ],
                    Calendar => &[
                        &[(3, 5), (21, 5), (21, 21), (3, 21), (3, 4)],
                        &[(3, 10), (21, 10)],
                        &[(8, 2), (8, 8)],
                        &[(16, 2), (16, 8)],
                        &[(7, 15), (11, 15)],
                    ],
                    Template => &[
                        &[(6, 7), (6, 3), (20, 3), (20, 16), (17, 16)],
                        &[(3, 8), (16, 8), (16, 21), (3, 21), (3, 7)],
                        &[(6, 12), (13, 12)],
                        &[(6, 16), (11, 16)],
                    ],
                    Tag => &[&[(3, 3), (12, 3), (22, 13), (13, 22), (3, 12), (3, 2)]],
                    Dice => &[&[
                        (4, 3),
                        (20, 3),
                        (21, 4),
                        (21, 20),
                        (20, 21),
                        (4, 21),
                        (3, 20),
                        (3, 4),
                        (4, 3),
                    ]],
                    Reopen => &[
                        &[(3, 12), (3, 4), (21, 4), (21, 20), (15, 20)],
                        &[(3, 8), (21, 8)],
                        &[(7, 12), (3, 16), (7, 20)],
                        &[(3, 16), (10, 16), (12, 18), (12, 22)],
                    ],
                    Clock => &[&[(12, 6), (12, 12), (16, 15)]],
                    Mic => &[
                        &[
                            (9, 5),
                            (10, 3),
                            (14, 3),
                            (15, 5),
                            (15, 12),
                            (14, 14),
                            (10, 14),
                            (9, 12),
                            (9, 5),
                        ],
                        &[
                            (5, 10),
                            (5, 13),
                            (7, 16),
                            (10, 18),
                            (14, 18),
                            (17, 16),
                            (19, 13),
                            (19, 10),
                        ],
                        &[(12, 18), (12, 22)],
                        &[(8, 22), (16, 22)],
                    ],
                    Upload => &[
                        &[(6, 9), (12, 3), (18, 9)],
                        &[(12, 3), (12, 16)],
                        &[(3, 14), (3, 20), (21, 20), (21, 14)],
                    ],
                    Refresh => &[
                        &[(21, 4), (21, 10), (15, 10)],
                        &[(21, 10), (18, 5), (14, 3), (10, 3), (6, 5), (3, 10)],
                        &[(3, 20), (3, 14), (9, 14)],
                        &[(3, 14), (6, 19), (10, 21), (14, 21), (18, 19), (21, 14)],
                    ],
                    Merge => &[
                        &[(4, 21), (4, 16), (12, 9), (12, 3)],
                        &[(20, 21), (20, 16), (12, 9)],
                        &[(7, 8), (12, 3), (17, 8)],
                    ],
                    Extract => &[
                        &[(12, 21), (12, 15), (4, 8), (4, 3)],
                        &[(12, 15), (20, 8), (20, 3)],
                        &[(15, 3), (20, 3), (20, 8)],
                        &[(9, 3), (4, 3), (4, 8)],
                    ],
                    Dock => &[
                        &[(19, 14), (19, 20), (3, 20), (3, 4), (13, 4)],
                        &[(22, 3), (10, 15)],
                        &[(10, 8), (10, 15), (17, 15)],
                    ],
                    Present => &[
                        &[(2, 4), (22, 4), (22, 17), (2, 17), (2, 4)],
                        &[(12, 17), (12, 21)],
                        &[(8, 21), (16, 21)],
                        &[(10, 8), (15, 11), (10, 14), (10, 8)],
                    ],
                    Sync => &[&[(3, 8), (19, 8), (14, 3)], &[(21, 16), (5, 16), (10, 21)]],
                    Settings => &[
                        &[(3, 6), (8, 6)],
                        &[(13, 6), (21, 6)],
                        &[(3, 12), (14, 12)],
                        &[(19, 12), (21, 12)],
                        &[(3, 18), (5, 18)],
                        &[(10, 18), (21, 18)],
                    ],
                    Folder => &[&[(3, 6), (9, 6), (11, 8), (21, 8), (21, 19), (3, 19), (3, 6)]],
                    Read => &[&[
                        (12, 6),
                        (8, 4),
                        (2, 4),
                        (2, 18),
                        (8, 18),
                        (12, 20),
                        (16, 18),
                        (22, 18),
                        (22, 4),
                        (16, 4),
                        (12, 6),
                        (12, 20),
                    ]],
                    Add => &[&[(5, 12), (19, 12)], &[(12, 5), (12, 19)]],
                    FolderPlus => &[
                        &[
                            (2, 20),
                            (2, 4),
                            (10, 4),
                            (13, 7),
                            (22, 7),
                            (22, 20),
                            (2, 20),
                            (2, 18),
                        ],
                        &[(8, 13), (16, 13)],
                        &[(12, 9), (12, 17)],
                    ],
                    File => &[
                        &[(5, 2), (14, 2), (20, 8), (20, 22), (5, 22), (5, 1)],
                        &[(14, 2), (14, 8), (20, 8)],
                    ],
                    Canvas => &[
                        &[(2, 4), (10, 4), (10, 12), (2, 12), (2, 3)],
                        &[(14, 12), (22, 12), (22, 20), (14, 20), (14, 11)],
                        &[(6, 12), (6, 16), (14, 16)],
                    ],
                    CellRange => &[
                        &[(2, 4), (22, 4), (22, 20), (2, 20), (2, 3)],
                        &[(2, 10), (22, 10)],
                        &[(10, 4), (10, 20)],
                        &[(12, 12), (20, 12), (20, 18), (12, 18), (12, 11)],
                    ],
                    Cards => &[
                        &[(2, 3), (10, 3), (10, 12), (2, 12), (2, 3)],
                        &[(14, 3), (22, 3), (22, 8), (14, 8), (14, 3)],
                        &[(2, 16), (10, 16), (10, 21), (2, 21), (2, 16)],
                        &[(14, 12), (22, 12), (22, 21), (14, 21), (14, 12)],
                    ],
                    Table => &[
                        &[(2, 4), (22, 4), (22, 20), (2, 20), (2, 3)],
                        &[(2, 10), (22, 10)],
                        &[(9, 10), (9, 20)],
                        &[(2, 15), (22, 15)],
                    ],
                    Close => &[&[(5, 5), (19, 19)], &[(5, 19), (19, 5)]],
                    Left | Right => &[
                        &[(2, 4), (22, 4), (22, 20), (2, 20), (2, 3)],
                        if matches!(icon, Left) {
                            &[(9, 4), (9, 20)]
                        } else {
                            &[(15, 4), (15, 20)]
                        },
                    ],
                    Back => &[&[(11, 5), (4, 12), (11, 19)], &[(4, 12), (21, 12)]],
                    Forward => &[&[(13, 5), (20, 12), (13, 19)], &[(20, 12), (3, 12)]],
                    Incoming => &[&[(20, 5), (5, 20), (5, 10)], &[(5, 20), (15, 20)]],
                    Outgoing => &[&[(5, 20), (20, 5), (10, 5)], &[(20, 5), (20, 15)]],
                    Outline => &[
                        &[(3, 5), (5, 5)],
                        &[(3, 12), (5, 12)],
                        &[(3, 19), (5, 19)],
                        &[(9, 5), (21, 5)],
                        &[(9, 12), (21, 12)],
                        &[(9, 19), (18, 19)],
                    ],
                    Mention => &[&[
                        (16, 8),
                        (16, 14),
                        (18, 16),
                        (21, 14),
                        (21, 9),
                        (18, 5),
                        (13, 3),
                        (8, 4),
                        (4, 8),
                        (3, 13),
                        (6, 19),
                        (12, 21),
                        (16, 20),
                    ]],
                    TabList => &[&[(5, 9), (12, 16), (19, 9)]],
                    Footnote => &[
                        &[(6, 4), (3, 4), (3, 20), (6, 20)],
                        &[(18, 4), (21, 4), (21, 20), (18, 20)],
                        &[(9, 10), (12, 7), (12, 17)],
                        &[(9, 17), (15, 17)],
                    ],
                    Detach => &[
                        &[(11, 4), (3, 4), (3, 21), (20, 21), (20, 13)],
                        &[(10, 14), (21, 3)],
                        &[(13, 3), (21, 3), (21, 11)],
                    ],
                    More => &[],
                };
                for points in rays {
                    stroke(points);
                }
                let circles: &[(i8, i8, f32)] = match icon {
                    Search => &[(10, 10, 7.)],
                    PropertyList => &[(3, 5, 0.8), (3, 12, 0.8), (3, 19, 0.8)],
                    LocateFile => &[(12, 12, 8.), (12, 12, 2.)],
                    Globe => &[(12, 12, 9.)],
                    Graph => &[(5, 6, 3.), (19, 8, 3.), (12, 19, 3.)],
                    Tag => &[(8, 8, 1.3)],
                    Mention => &[(12, 12, 4.)],
                    Clock => &[(12, 12, 9.)],
                    Dice => &[
                        (7, 7, 0.8),
                        (17, 7, 0.8),
                        (12, 12, 0.8),
                        (7, 17, 0.8),
                        (17, 17, 0.8),
                    ],
                    Settings => &[(10, 6, 2.), (16, 12, 2.), (8, 18, 2.)],
                    More => &[(4, 12, 1.), (12, 12, 1.), (20, 12, 1.)],
                    _ => &[],
                };
                for &(x, y, r) in circles {
                    for i in 0..=32 {
                        let a = i as f32 * std::f32::consts::TAU / 32.;
                        let p = pos(x as f32 + r * a.cos(), y as f32 + r * a.sin());
                        if i == 0 {
                            path.move_to(p)
                        } else {
                            path.line_to(p)
                        }
                    }
                }
                if let Ok(p) = path.build() {
                    w.paint_path(p, color)
                }
            },
        )
        .size(px(size))
        .flex_none()
    }
    pub(super) fn tool(
        &self,
        id: usize,
        icon: Icon,
        action: Cmd,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.pane_tool(PaneTarget::Active, id, icon, action, cx)
    }
    pub(super) fn pane_tool(
        &self,
        target: PaneTarget,
        id: usize,
        icon: Icon,
        action: Cmd,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        self.pane_button(target, id, icon, action, None, cx)
    }

    pub(super) fn pane_button(
        &self,
        target: PaneTarget,
        id: usize,
        icon: Icon,
        action: Cmd,
        focus: Option<&FocusHandle>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let hover = self.chrome_hover();
        let lang = self.appearance.language;
        let label = hotkeys::Command::lookup(&action)
            .map(|c| {
                c.view_label(
                    &self.workspace,
                    lang,
                    hotkeys::CommandView::default()
                        .sidebars(self.left, self.right_panel_open())
                        .graph(self.graph.is_some()),
                )
            })
            .or_else(|| {
                matches!(action, Cmd::Menu).then(|| lang.text("Меню вкладки", "Tab menu").into())
            });
        let label = match action {
            Cmd::Popout
                if self
                    .active_file_path()
                    .is_some_and(|p| self.files_out.contains_key(&p)) =>
            {
                Some(
                    lang.text("Перейти в отдельное окно", "Focus separate window")
                        .into(),
                )
            }
            Cmd::ToggleGroupZoom => Some(
                if self.group_zoomed() {
                    lang.text("Показать все группы", "Show all groups")
                } else {
                    lang.text("Развернуть активную группу", "Maximize active group")
                }
                .into(),
            ),
            Cmd::Popout if self.web.active.is_some() => Some(
                lang.text("Открыть в отдельном окне", "Open in new window")
                    .into(),
            ),
            Cmd::Popout if self.special_view() => Some(
                lang.text("Вынести файл в отдельное окно", "Move file to new window")
                    .into(),
            ),
            Cmd::NewOtherTab => Some(
                lang.text(
                    "Новая вкладка в соседней группе",
                    "New tab in adjacent group",
                )
                .into(),
            ),
            Cmd::FindTabs if target != PaneTarget::Active => Some(
                lang.text(
                    "Вкладки группы · Shift+щелчок для всех окон",
                    "Group tabs · Shift+click for all windows",
                )
                .into(),
            ),
            Cmd::FindTabs if self.split.is_some() => Some(
                lang.text(
                    "Все вкладки · Shift+щелчок для текущей группы",
                    "All tabs · Shift+click for current group",
                )
                .into(),
            ),
            Cmd::PlanMove => Some(
                lang.text("Продолжить переименование", "Continue renaming")
                    .into(),
            ),
            Cmd::Cancel if id == 4131 => {
                Some(lang.text("Отменить переименование", "Cancel rename").into())
            }
            Cmd::FilesPane => Some(lang.text("Файлы", "Files").into()),
            Cmd::SearchPane => Some(lang.text("Поиск по хранилищу", "Search vault").into()),
            Cmd::OtherRead => Some(
                if matches!(icon, Icon::New) {
                    lang.text("Редактировать заметку", "Edit note")
                } else {
                    lang.text("Режим чтения", "Reading view")
                }
                .into(),
            ),
            Cmd::Read if self.selected_link(false).is_some() => {
                Some(lang.text("Редактировать здесь", "Edit here").into())
            }
            Cmd::Read
                if self
                    .tabs
                    .get(self.active)
                    .is_some_and(|t| t.popout.is_some()) =>
            {
                Some(
                    lang.text("Вернуть вкладку в окно", "Return tab to this window")
                        .into(),
                )
            }
            Cmd::Read if self.preview() => {
                Some(lang.text("Редактировать заметку", "Edit note").into())
            }
            Cmd::Read => Some(lang.text("Режим чтения", "Reading view").into()),
            _ => label,
        };
        let group_tools = if matches!(action, Cmd::FindTabs) && self.split.is_some() {
            match target {
                PaneTarget::Active => Some(&self.main_links[0].group),
                PaneTarget::Secondary => Some(&self.main_links[1].group),
                PaneTarget::Branch(_) => target.pane(self).map(|p| &p.branch_links.group),
            }
            .map(Arc::downgrade)
        } else {
            None
        };
        let zoom_target = group_tools.clone();
        let label = label.map(|mut text| {
            if group_tools.is_some() {
                text.push_str(&crate::hotkeys::display_chord(if self.group_zoomed() {
                    lang.text(
                        "\nCtrl+щелчок · показать все группы",
                        "\nCtrl+click · show all groups",
                    )
                } else {
                    lang.text(
                        "\nCtrl+щелчок · развернуть группу",
                        "\nCtrl+click · maximize group",
                    )
                }));
                text.push_str(lang.text(
                    "\nПравая кнопка · меню группы",
                    "\nRight-click · group menu",
                ));
            }
            text
        });
        let button = div().id(id).when_some(focus, |button, handle| {
            let accent = self.accent();
            button
                .track_focus(handle)
                .focus_visible(move |b| b.border_1().border_color(accent))
        });
        #[cfg(test)]
        let button = button.when(
            matches!(id, 6 | 12 | 13 | 187000 | 80062..=80064 | 90997),
            |d| smoke::toolbar_point(d, id),
        );
        #[cfg(all(test, windows))]
        let button = if matches!(target, PaneTarget::Branch(_)) {
            smoke::toolbar_point(button, 188300 + id)
        } else if target == PaneTarget::Secondary {
            smoke::toolbar_point(button, 188400 + id)
        } else {
            button
        };
        let history = match action {
            Cmd::GoBack => Some(true),
            Cmd::GoForward => Some(false),
            _ => None,
        };
        let history = history.filter(|_| target != PaneTarget::Active || self.web.active.is_none());
        let label = if let Some(back) = history {
            let Some(path) = navigation::next_visit(self, target, back) else {
                return button
                    .size(px(32.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .role(Role::Button)
                    .aria_label(label.unwrap_or_default())
                    .opacity(0.35)
                    .child(self.glyph(icon, 18.))
                    .into_any_element();
            };
            label.map(|label| {
                if target == PaneTarget::Active {
                    format!("{label} · {path}")
                } else {
                    let hint = lang.text(
                        "Shift+щелчок · в этой заметке без смены группы",
                        "Shift+click · in this note without switching groups",
                    );
                    format!("{label} · {path}\n{hint}")
                }
            })
        } else {
            label
        };
        let button = button
            .size(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |d| d.bg(hover))
            .child(self.glyph(icon, 18.))
            .when_some(label, |d, text| {
                d.role(Role::Button)
                    .aria_label(text.clone())
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
                    })
            })
            .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                cx.stop_propagation();
                if let Some(back) = history
                    && target != PaneTarget::Active
                    && event.modifiers().shift
                {
                    navigation::step_in_place(s, target, back, cx);
                } else if matches!(action, Cmd::FindTabs) && s.split.is_some() {
                    if crate::hotkeys::primary(event.modifiers()) {
                        if let Some(group) = zoom_target.as_ref().and_then(|g| g.upgrade()) {
                            if s.group_zoomed() && Arc::ptr_eq(&group, &s.main_links[0].group) {
                                if tab_search::Views::guard_tabs(s, cx).is_ok() {
                                    s.set_group_zoom(false, cx);
                                }
                            } else {
                                let _ = s.select_group_for_zoom(&group, true, w, cx);
                            }
                        }
                    } else if (target != PaneTarget::Active) ^ event.modifiers().shift {
                        s.group_tab_picker(target, w, cx);
                    } else {
                        s.action(Cmd::FindTabs, w, cx);
                    }
                } else if matches!(action, Cmd::RefreshReading) {
                    s.refresh_reading(target, cx);
                } else if matches!(action, Cmd::OtherRead)
                    && matches!(target, PaneTarget::Branch(_))
                {
                    s.toggle_reader(target, w, cx);
                    cx.notify();
                } else if matches!(action, Cmd::OtherRead) || target.focus(s, w, cx) {
                    s.action(action.clone(), w, cx);
                }
            }));
        if let Some(group) = group_tools {
            let owner = cx.weak_entity();
            return button
                .context_menu(move |mut menu, _, cx| {
                    let Some(group) = group.upgrade() else {
                        return menu;
                    };
                    let Some(entity) = owner.upgrade() else {
                        return menu;
                    };
                    let desk = entity.read(cx);
                    let current = Arc::ptr_eq(&group, &desk.main_links[0].group);
                    let zoomed = desk.group_zoomed();
                    if desk.split.is_none()
                        || !desk.graph_groups().iter().any(|g| Arc::ptr_eq(g, &group))
                    {
                        return menu;
                    }
                    let mut actions = vec![
                        (
                            lang.text("Вкладки этой группы", "Tabs in this group"),
                            "tabs",
                        ),
                        (lang.text("Вкладки всех окон", "Tabs in all windows"), "all"),
                    ];
                    if !current {
                        actions.push((lang.text("Перейти к группе", "Focus group"), "focus"));
                    }
                    if zoomed {
                        actions.push((
                            lang.text("Показать все группы", "Show all groups"),
                            "restore",
                        ));
                    } else {
                        actions.push((
                            lang.text("Развернуть эту группу", "Maximize this group"),
                            "maximize",
                        ));
                        actions.push((
                            lang.text("Выровнять все группы", "Balance all groups"),
                            "balance",
                        ));
                    }
                    for (title, op) in actions {
                        let owner = owner.clone();
                        let group = group.clone();
                        menu = menu.item(PopupMenuItem::new(title).on_click(move |_, w, cx| {
                            let _ = owner.update(cx, |desk, cx| {
                                if desk.split.is_none()
                                    || tab_search::Views::guard_tabs(desk, cx).is_err()
                                {
                                    return;
                                }
                                let Some(pos) = desk
                                    .graph_groups()
                                    .iter()
                                    .position(|g| Arc::ptr_eq(g, &group))
                                else {
                                    return;
                                };
                                match op {
                                    "tabs" => {
                                        desk.scoped_tabs(format!("group:{} ", pos + 1), w, cx);
                                    }
                                    "all" => desk.action(Cmd::FindTabs, w, cx),
                                    "restore" if Arc::ptr_eq(&group, &desk.main_links[0].group) => {
                                        desk.set_group_zoom(false, cx);
                                    }
                                    "balance" if !desk.group_zoomed() => {
                                        desk.action(Cmd::BalanceGroups, w, cx)
                                    }
                                    "maximize" | "focus" => {
                                        let _ = desk.select_group_for_zoom(
                                            &group,
                                            op == "maximize",
                                            w,
                                            cx,
                                        );
                                    }
                                    _ => {}
                                }
                            });
                        }));
                    }
                    menu
                })
                .into_any_element();
        }
        if let Some(back) = history {
            let desk = cx.weak_entity();
            button
                .context_menu(move |menu, w, cx| {
                    navigation::visit_menu(menu, &desk, target, back, w, cx)
                })
                .into_any_element()
        } else {
            button.into_any_element()
        }
    }
}
