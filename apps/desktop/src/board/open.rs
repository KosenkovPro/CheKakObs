use super::*;
use serde_json::{Value, json};
use vault::LocalMedia;

#[derive(Default, Clone, Copy)]
pub(super) enum OpenMode {
    #[default]
    Default,
    Beside,
    Window,
    Toggle,
}

pub(super) enum Destination {
    Picture(String),
    Web(String),
    Pdf(vault::PdfTarget),
    Audio(String, vault::MediaTime),
    Video(String, vault::MediaTime),
    Canvas(String),
    Base(String, String),
    Note(String, String),
    PrepareNote(vault::graph::MissingSource),
    Link(String, String),
    Tag(String),
    Fold(String, usize, String, bool),
}

pub(super) fn window_chord(m: gpui::Modifiers) -> bool {
    (m.control || m.platform) && m.shift && m.alt
}

impl Destination {
    pub(super) fn picture_link(view:&View, node:&Node, vault:&vault::Vault, pic:&vault::Picture)->Option<Self> {
        let (from,target)=pic.link.as_ref()?;
        Self::inline(view,node,vault,&vault::Inline::Link{from:from.clone(),target:target.clone()})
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
            vault::Inline::Picture(pic) => Some(Self::Picture(pic.path.clone())),
            vault::Inline::Tag(name) => Some(Self::Tag(name.clone())),
            _ => None,
        }
    }

    pub(super) fn modes(&self) -> &'static [&'static str] {
        match self {
            Self::Link(..) | Self::Note(..) => &["default", "beside", "window"],
            Self::Pdf(_) => &["default", "window"],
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
        let mode = if m.control || m.platform {
            match self {
                Self::Tag(_) => OpenMode::Toggle,
                Self::Note(..) | Self::Link(..) | Self::Pdf(_) if window_chord(m) => OpenMode::Window,
                Self::Note(..) | Self::Link(..) => OpenMode::Beside,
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
            Self::Audio(path, time) | Self::Video(path, time) => {
                let (start, end) = time.milliseconds();
                json!({"kind":if matches!(self,Self::Audio(..)){"audio"}else{"video"},"path":path,"startMs":start,"endMs":end})
            }
            Self::Canvas(path) => json!({"kind":"canvas","path":path}),
            Self::Base(path, part) | Self::Note(path, part) => {
                json!({"kind":if matches!(self,Self::Base(..)){"base"}else{"note"},"path":path,"subpath":part})
            }
            Self::Link(from, target) => json!({"kind":"link","from":from,"target":target}),
            Self::Fold(_, block, identifier, collapsed) => json!({"kind":"calloutFold","block":block,"identifier":identifier,"collapsed":collapsed}),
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
            Self::Picture(path) => desk.show_picture(Some(path), w, cx),
            Self::Web(url) => desk.open_web(&url, w, cx),
            Self::Pdf(t) => desk.follow_pdf(t, matches!(mode, OpenMode::Window), w, cx),
            Self::Audio(path, time) => {
                if let Err(message) = desk.play_audio(Ok(path), time, None, w, cx) {
                    desk.status = message;
                    cx.notify();
                }
            }
            Self::Video(path, time) => desk.open_video(path, time, w, cx),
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
                    Some(LocalMedia::Audio) => Some(Audio(m.path.clone(), m.time)),
                    _ => None,
                };
            }
        }
        let Kind::File { file, subpath } = &node.kind else {
            return None;
        };
        let part = subpath.as_deref().unwrap_or_default();
        if vault.local_media(file) == Some(LocalMedia::Pdf) {
            return vault::PdfTarget::new(file.clone()).fragment(part).ok().map(Pdf);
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
