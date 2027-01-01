use super::*;
use serde_json::{Value, json};
use vault::LocalMedia;

#[derive(Default, Clone, Copy)]
pub(super) enum OpenMode {
    #[default]
    Default,
    Beside,
    Split,
    Below,
    Window,
    Toggle,
}

pub(super) enum Destination {
    Picture(String),
    Web(String),
    Pdf(vault::PdfTarget),
    Audio(String, Option<vault::MediaTime>),
    Video(String, vault::MediaTime),
    Canvas(String),
    Base(String, String),
    Note(String, String),
    PrepareNote(vault::graph::MissingSource),
    Link(String, String),
    Tag(String),
    Fold(String, usize, vault::board::CardFold, bool),
}

pub(super) fn placement_chord(m: gpui::Modifiers) -> bool {
    crate::hotkeys::primary(m) && m.alt
}

impl Destination {
    pub(super) fn picture_link(
        view: &View,
        node: &Node,
        vault: &vault::Vault,
        pic: &vault::Picture,
    ) -> Option<Self> {
        let (from, target) = pic.link.as_ref()?;
        Self::inline(
            view,
            node,
            vault,
            &vault::Inline::Link {
                from: from.clone(),
                target: target.clone(),
            },
        )
    }

    pub(super) fn inline(
        view: &View,
        node: &Node,
        vault: &vault::Vault,
        action: &vault::Inline,
    ) -> Option<Self> {
        match action {
            vault::Inline::Link { from, target } => {
                if from == &view.path
                    && let Some(source) = vault::graph::MissingSource::canvas_text(
                        vault, from, &view.data, node, target,
                    )
                {
                    return Some(Self::PrepareNote(source));
                }
                Some(Self::Link(from.clone(), target.clone()))
            }
            vault::Inline::Picture(pic) if vault.is_board(&pic.path) => {
                Some(Self::Canvas(pic.path.clone()))
            }
            vault::Inline::Picture(pic) => Some(Self::Picture(pic.path.clone())),
            vault::Inline::Tag(name) => Some(Self::Tag(name.clone())),
            _ => None,
        }
    }

    pub(super) fn places(&self, desk: &Desk, cx: &App) -> crate::navigation::LinkPlaces {
        use crate::navigation::LinkPlaces;
        use vault::FileKind;
        let owner = desk.file_host.as_ref().and_then(|host| host.owner_desk(cx));
        let desk = match (&desk.file_host, &owner) {
            (Some(_), Some(owner)) => owner.read(cx),
            (Some(_), None) => return LinkPlaces::default(),
            _ => desk,
        };
        let (kind, path) = match self {
            Self::Link(from, target) => return desk.link_places(from, target),
            Self::Note(path, _) => (FileKind::Note, path),
            Self::Pdf(t) => (FileKind::Pdf, &t.path),
            Self::Canvas(path) => (FileKind::Canvas, path),
            Self::Base(path, _) => (FileKind::Base, path),
            Self::Picture(path) => (FileKind::Image, path),
            Self::Audio(path, _) => (FileKind::Audio, path),
            Self::Video(path, _) => (FileKind::Video, path),
            _ => return LinkPlaces::default(),
        };
        LinkPlaces {
            beside: desk.can_open_document_tab(path),
            split: crate::navigation::LinkOpen::supports_split(kind)
                && desk.can_split_document(path),
            window: desk.can_window_document(kind, path),
        }
    }

    pub(super) fn placement(&self, m: gpui::Modifiers) -> Option<OpenMode> {
        if !placement_chord(m) {
            return None;
        }
        if m.shift {
            self.modes().contains(&"window").then_some(OpenMode::Window)
        } else {
            matches!(
                self,
                Self::Note(..)
                    | Self::Link(..)
                    | Self::Pdf(_)
                    | Self::Canvas(_)
                    | Self::Base(..)
                    | Self::Picture(_)
                    | Self::Audio(..)
                    | Self::Video(..)
            )
            .then_some(OpenMode::Split)
        }
    }

    pub(super) fn modes(&self) -> &'static [&'static str] {
        match self {
            Self::Link(..)
            | Self::Note(..)
            | Self::Picture(_)
            | Self::Audio(..)
            | Self::Video(..)
            | Self::Pdf(_)
            | Self::Canvas(_)
            | Self::Base(..) => &["default", "beside", "window"],
            Self::Tag(_) => &["default", "toggle"],
            _ => &["default"],
        }
    }

    pub(super) fn click(
        self,
        d: &mut Desk,
        m: gpui::Modifiers,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        let mode = if let Some(mode) = self.placement(m) {
            mode
        } else if m.control || m.platform {
            match self {
                Self::Tag(_) => OpenMode::Toggle,
                Self::Note(..)
                | Self::Link(..)
                | Self::Picture(_)
                | Self::Audio(..)
                | Self::Video(..)
                | Self::Pdf(_)
                | Self::Canvas(_)
                | Self::Base(..) => OpenMode::Beside,
                _ => OpenMode::Default,
            }
        } else {
            OpenMode::Default
        };
        self.activate(d, mode, w, cx);
    }

    pub(super) fn describe(&self) -> Value {
        match self {
            Self::PrepareNote(source) => {
                json!({"kind":"prepareNote","graphLink":crate::graph::missing::details(source)})
            }
            Self::Picture(path) => json!({"kind":"picture","path":path}),
            Self::Web(url) => json!({"kind":"web","url":url}),
            Self::Pdf(t) => {
                json!({"kind":"pdf","path":t.path,"page":t.page,"area":t.area,"selection":t.selection,"annotation":t.annotation,"color":t.color,"width":t.width,"height":t.height})
            }
            Self::Audio(path, segment) => {
                let (start, end) = segment.unwrap_or_default().milliseconds();
                json!({"kind":"audio","path":path,"startMs":start,"endMs":end,"segment":segment.is_some()})
            }
            Self::Video(path, time) => {
                let (start, end) = time.milliseconds();
                json!({"kind":"video","path":path,"startMs":start,"endMs":end})
            }
            Self::Canvas(path) => json!({"kind":"canvas","path":path}),
            Self::Base(path, part) | Self::Note(path, part) => {
                json!({"kind":if matches!(self,Self::Base(..)){"base"}else{"note"},"path":path,"subpath":part})
            }
            Self::Link(from, target) => json!({"kind":"link","from":from,"target":target}),
            Self::Fold(_, block, vault::board::CardFold::Heading(level), collapsed) => {
                json!({"kind":"headingFold","block":block,"level":level,"collapsed":collapsed})
            }
            Self::Fold(_, block, vault::board::CardFold::List, collapsed) => {
                json!({"kind":"listFold","block":block,"collapsed":collapsed})
            }
            Self::Fold(_, block, vault::board::CardFold::Callout(identifier), collapsed) => {
                json!({"kind":"calloutFold","block":block,"identifier":identifier.as_ref(),"collapsed":collapsed})
            }
            Self::Tag(name) => json!({"kind":"tag","tag":name}),
        }
    }

    pub(super) fn activate(
        self,
        desk: &mut Desk,
        mode: OpenMode,
        w: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        if let Self::Fold(id, block, _, collapsed) = &self {
            if let Some(view) = &mut desk.board {
                view.set_card_fold(id, *block, !collapsed);
                cx.notify();
            }
            return;
        }
        if let Some(host) = &desk.file_host {
            host.with_owner(
                move |d, w, cx| {
                    if !d.mcp_dialog_open() && !d.jump_busy(cx) && d.guard_file_edit(cx) {
                        w.activate_window();
                        self.activate(d, mode, w, cx);
                    }
                },
                cx,
            );
            return;
        }
        if matches!(mode, OpenMode::Beside) {
            let result = match &self {
                Self::Picture(path) | Self::Canvas(path) => {
                    Some(desk.open_document_tab(path, w, cx))
                }
                Self::Audio(path, time) => {
                    Some(desk.new_media_tab(path.clone(), time.unwrap_or_default(), w, cx))
                }
                Self::Video(path, time) => Some(desk.new_media_tab(path.clone(), *time, w, cx)),
                Self::Pdf(target) => Some(desk.pdf_tab_at(target.clone(), w, cx)),
                Self::Base(path, part) => Some(desk.document_tab_at(path.clone(), part, w, cx)),
                _ => None,
            };
            if let Some(result) = result {
                if let Err(message) = result {
                    desk.status = message;
                    cx.notify();
                }
                return;
            }
        }
        if matches!(mode, OpenMode::Window) && !self.places(desk, cx).window {
            desk.status = desk
                .appearance
                .language
                .text(
                    "Нельзя открыть в отдельном окне",
                    "Cannot open in a separate window",
                )
                .into();
            cx.notify();
            return;
        }
        if matches!(mode, OpenMode::Split | OpenMode::Below) {
            let down = matches!(mode, OpenMode::Below);
            if !self.places(desk, cx).split {
                desk.status = desk
                    .appearance
                    .language
                    .text(
                        "Документ недоступен для открытия в новой группе",
                        "Document unavailable for a new split",
                    )
                    .into();
                cx.notify();
                return;
            }
            let result = match self {
                Self::Note(path, part) => {
                    return desk.action(Cmd::FollowSplit(path, part, down), w, cx);
                }
                Self::Link(from, target) => {
                    return desk.action(Cmd::SplitLink(from, target, down), w, cx);
                }
                Self::Pdf(t) => {
                    // A Canvas preview carries the parsed page, selection and region.
                    desk.quick_file_split(&t.path, down, w, cx)
                        .map(|()| desk.show_pdf(t, false, w, cx))
                }
                Self::Base(path, part) => {
                    desk.split_file_link(vault::FileTarget::Base(path), &part, down, w, cx)
                }
                Self::Canvas(path) => desk.quick_file_split(&path, down, w, cx),
                Self::Picture(path) => desk.quick_file_split(&path, down, w, cx),
                Self::Audio(path, time) => {
                    desk.split_media_at(path, time.unwrap_or_default(), down, w, cx)
                }
                Self::Video(path, time) => desk.split_media_at(path, time, down, w, cx),
                _ => return,
            };
            if let Err(message) = result {
                desk.status = message;
                cx.notify();
            }
            return;
        }
        match self {
            Self::PrepareNote(source) => {
                if desk.mcp_dialog_open() || desk.jump_busy(cx) || !desk.guard_file_edit(cx) {
                    return;
                }
                if let Err(message) = desk.review_graph_note(&source, w, cx) {
                    desk.status = message.into();
                }
                cx.notify();
            }
            Self::Fold(..) => unreachable!(),
            Self::Picture(path) if matches!(mode, OpenMode::Window) => {
                if let Err(message) = desk.open_quick_file(&path, true, w, cx) {
                    desk.status = message;
                    cx.notify();
                }
            }
            Self::Picture(path) => desk.show_picture(Some(path), w, cx),
            Self::Web(url) => desk.open_web(&url, w, cx),
            Self::Pdf(t) => desk.follow_pdf(t, matches!(mode, OpenMode::Window), w, cx),
            Self::Audio(path, segment) => {
                let result = if matches!(mode, OpenMode::Window) {
                    desk.launch_audio_at(path, segment, w, cx)
                } else {
                    desk.play_audio(Ok(path), segment.unwrap_or_default(), None, w, cx)
                };
                if let Err(message) = result {
                    desk.status = message;
                    cx.notify();
                }
            }
            Self::Video(path, time) if matches!(mode, OpenMode::Window) => {
                if let Err(message) = desk.launch_video_at(&path, time, true, w, cx) {
                    desk.status = message;
                    cx.notify();
                }
            }
            Self::Video(path, time) => desk.open_video(path, time, w, cx),
            Self::Canvas(path) if matches!(mode, OpenMode::Window) => {
                if let Err(message) = desk.open_quick_file(&path, true, w, cx) {
                    desk.status = message;
                    cx.notify();
                }
            }
            Self::Base(path, part) if matches!(mode, OpenMode::Window) => {
                if let Err(message) = desk.open_base_link_window(path, &part, w, cx) {
                    desk.status = message;
                    cx.notify();
                }
            }
            Self::Canvas(path) => desk.action(Cmd::Open(path), w, cx),
            Self::Base(path, part) => desk.show_base_link(path, &part, w, cx),
            Self::Note(path, part) => desk.action(
                match mode {
                    OpenMode::Beside => Cmd::FollowBeside(path, part),
                    OpenMode::Window => Cmd::FollowWindow(path, part),
                    _ => Cmd::Follow(path, part),
                },
                w,
                cx,
            ),
            Self::Link(from, target) => desk.action(
                match mode {
                    OpenMode::Beside => Cmd::LinkBeside(from, target),
                    OpenMode::Window => Cmd::WindowLink(from, target),
                    _ => Cmd::Link(from, target),
                },
                w,
                cx,
            ),
            Self::Tag(name) => desk.select_tag(&name, matches!(mode, OpenMode::Toggle), w, cx),
        }
    }
}

impl View {
    pub(super) fn card_destination(
        &self,
        node: &Node,
        vault: &vault::Vault,
    ) -> Option<Destination> {
        use Destination::*;
        if let Kind::Link { url } = &node.kind {
            return Some(Web(url.clone()));
        }
        if let Some(preview) = self.previews.get(&node.id) {
            if let Some(pic) = &preview.picture {
                return Some(Picture(pic.path.clone()));
            }
            if let Some(t) = &preview.pdf {
                return Some(Pdf(t.clone()));
            }
            if let Some(m) = &preview.media {
                return match vault.local_media(&m.path) {
                    Some(LocalMedia::Video) => Some(Video(m.path.clone(), m.time)),
                    Some(LocalMedia::Audio) => {
                        Some(Audio(m.path.clone(), m.explicit_time.then_some(m.time)))
                    }
                    _ => None,
                };
            }
        }
        let Kind::File { file, subpath } = &node.kind else {
            return None;
        };
        let part = subpath.as_deref().unwrap_or_default();
        if vault.local_media(file) == Some(LocalMedia::Pdf) {
            return vault::PdfTarget::new(file.clone())
                .fragment(part)
                .ok()
                .map(Pdf);
        }
        if vault.is_base(file) {
            return Some(Base(file.clone(), part.into()));
        }
        if vault.contains_note(file) {
            return Some(Note(file.clone(), part.into()));
        }
        if let Some(source) =
            vault::graph::MissingSource::canvas_file(vault, &self.path, &self.data, node)
        {
            return Some(PrepareNote(source));
        }
        if part.is_empty() && vault.is_board(file) {
            return Some(Canvas(file.clone()));
        }
        if part.is_empty() && vault.local_media(file) == Some(LocalMedia::Picture) {
            return Some(Picture(file.clone()));
        }
        None
    }
}

#[cfg(test)]
mod placement_tests {
    use super::*;

    #[test]
    fn canvas_document_shortcuts_preserve_alt_and_window_gestures() {
        for platform in [false, true] {
            let split = gpui::Modifiers {
                control: !platform,
                platform,
                alt: true,
                ..Default::default()
            };
            let window = gpui::Modifiers {
                shift: true,
                ..split
            };
            if platform && !cfg!(target_os = "macos") {
                assert!(!placement_chord(split));
                assert!(!placement_chord(window));
                continue;
            }
            for target in [
                Destination::Video("clip.mp4".into(), Default::default()),
                Destination::Note("A.md".into(), "#Title".into()),
                Destination::Canvas("Map.canvas".into()),
                Destination::Base("List.base".into(), "#Table".into()),
                Destination::Pdf(vault::PdfTarget::new("Guide.pdf".into())),
                Destination::Link("A.md".into(), "B#Heading".into()),
            ] {
                assert!(matches!(target.placement(split), Some(OpenMode::Split)));
                assert!(matches!(target.placement(window), Some(OpenMode::Window)));
                assert!(
                    target
                        .placement(gpui::Modifiers {
                            alt: true,
                            ..Default::default()
                        })
                        .is_none()
                );
                assert!(
                    target
                        .placement(gpui::Modifiers {
                            alt: false,
                            ..split
                        })
                        .is_none()
                );
            }
            for target in [
                Destination::Picture("map.png".into()),
                Destination::Audio("clip.wav".into(), None),
            ] {
                assert!(matches!(target.placement(split), Some(OpenMode::Split)));
                assert!(matches!(target.placement(window), Some(OpenMode::Window)));
            }
            let tag = Destination::Tag("work".into());
            assert!(tag.placement(split).is_none());
            assert!(tag.placement(window).is_none());
        }
    }
}
