//! All WebView2 objects live on GPUI's Windows STA. No nested message loop.
use super::{Event, Op};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::rc::Rc;
use webview2_com::{Microsoft::Web::WebView2::Win32::*, *};
use windows::{
    Win32::Foundation::{HWND, RECT},
    core::{BOOL, HSTRING, Interface, PCWSTR, PWSTR, Result},
};
type Tx = std::sync::mpsc::Sender<Event>;
pub struct Browser(
    ICoreWebView2Controller,
    std::cell::Cell<u16>,
    pub(super) std::cell::Cell<u64>,
    super::video::TrackHints,
);
impl Drop for Browser {
    fn drop(&mut self) {
        // SAFETY: the controller belongs to this UI thread and is closed once.
        unsafe {
            let _ = self.0.Close();
        }
    }
}
pub(super) const PREVIEW: &str = "https://publication.invalid/index.html";
#[derive(Clone)]
pub(super) enum Source {
    Network(super::SharedFilter),
    Video(Rc<super::video::Source>),
    Site(std::sync::Arc<crate::publish::PrintDocument>),
}
pub(super) fn start(
    w: &gpui::Window,
    profile: &std::path::Path,
    url: String,
    events: Tx,
    life: &Rc<()>,
    source: Source,
) -> Result<()> {
    let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(w)
        .map_err(|_| windows::core::Error::from_thread())?
        .as_raw()
    else {
        unreachable!()
    };
    let parent = HWND(h.hwnd.get() as _);
    let alive = Rc::downgrade(life);
    let path = HSTRING::from(profile.as_os_str());
    // SAFETY: WebView2 copies strings on entry. Weak lifetime gates deferred use
    // of the parent HWND. All callbacks run on this same apartment.
    unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            &path,
            None,
            &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
                if alive.upgrade().is_none() {
                    return Ok(());
                }
                let tx = events.clone();
                let source = source.clone();
                let result = (|| -> Result<()> {
                    result?;
                    let env: ICoreWebView2Environment10 =
                        env.ok_or_else(windows::core::Error::from_thread)?.cast()?;
                    let opts = env.CreateCoreWebView2ControllerOptions()?;
                    opts.SetIsInPrivateModeEnabled(true)?;
                    env.CreateCoreWebView2ControllerWithOptions(
                        parent,
                        &opts,
                        &CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                            move |hr, ctrl| {
                                let Some(ctrl) = ctrl else {
                                    let _ =
                                        tx.send(Event::EngineFailed(format!("WebView2 · {hr:?}")));
                                    return Ok(());
                                };
                                let hints = match &source {
                                    Source::Video(source) => source.hints,
                                    _ => Default::default(),
                                };
                                let browser = Browser(
                                    ctrl,
                                    std::cell::Cell::new(100),
                                    Default::default(),
                                    hints,
                                );
                                if alive.upgrade().is_none() {
                                    return Ok(());
                                }
                                match hr
                                    .and_then(|_| browser.setup(tx.clone(), &url, source.clone()))
                                {
                                    Ok(()) => {
                                        let _ = tx.send(Event::Ready(browser));
                                    }
                                    Err(e) => {
                                        let _ = tx.send(Event::EngineFailed(e.to_string()));
                                    }
                                }
                                Ok(())
                            },
                        )),
                    )
                })();
                if let Err(e) = result {
                    let _ = events.send(Event::EngineFailed(e.to_string()));
                }
                Ok(())
            })),
        )
    }
}
impl Browser {
    fn setup(&self, events: Tx, url: &str, source: Source) -> Result<()> {
        let site = matches!(source, Source::Site(_));
        let local = matches!(source, Source::Video(_));
        let navigation_filter = match &source {
            Source::Network(filter) => Some(filter.clone()),
            _ => None,
        };
        let (fragment, resume) = match &source {
            Source::Video(v) => (
                v.time.fragment(),
                v.playback
                    .map(|p| {
                        format!(
                            "data-at=\"{}\" data-speed=\"{}\" data-volume=\"{}\" data-muted=\"{}\"",
                            p.position_ms, p.speed_percent, p.volume_percent, p.muted
                        )
                    })
                    .unwrap_or_default(),
            ),
            _ => (String::new(), String::new()),
        };
        // SAFETY: register handlers before the first navigation. No host objects,
        // script bridge, file drops or extension hooks are exposed to the page.
        unsafe {
            self.0.SetIsVisible(false)?;
            self.0
                .cast::<ICoreWebView2Controller4>()?
                .SetAllowExternalDrop(false)?;
            let web = self.0.CoreWebView2()?;
            let s = web.Settings()?;
            s.SetAreHostObjectsAllowed(false)?;
            s.SetIsWebMessageEnabled(false)?;
            s.SetIsScriptEnabled(false)?;
            s.SetAreDefaultContextMenusEnabled(false)?;
            s.SetAreDefaultScriptDialogsEnabled(false)?;
            s.SetAreDevToolsEnabled(false)?;
            s.SetIsStatusBarEnabled(false)?;
            let s = s.cast::<ICoreWebView2Settings4>()?;
            s.SetIsGeneralAutofillEnabled(false)?;
            s.SetIsPasswordAutosaveEnabled(false)?;
            s.SetAreBrowserAcceleratorKeysEnabled(false)?;
            let mut token = 0;
            web.cast::<ICoreWebView2_10>()?
                .add_BasicAuthenticationRequested(
                    &BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
                        if let Some(a) = args {
                            a.SetCancel(true)?
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            let env = web.cast::<ICoreWebView2_2>()?.Environment()?;
            web.AddWebResourceRequestedFilter(
                &HSTRING::from("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
            )?;
            let blocked = events.clone();
            web.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut raw = PWSTR::null();
                        if let Source::Video(source) = &source {
                            return source.respond(&env, &a);
                        }
                        a.Request()?.Uri(&mut raw)?;
                        let url = take_pwstr(raw);
                        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                        a.ResourceContext(&mut context)?;
                        let blocked_request=match &source{
                            Source::Video(_)=>unreachable!(),
                            Source::Network(filter)=>filter.borrow().blocks(&url),
                            Source::Site(edition)=>{
                                // Respond from the reviewed in-memory edition only. Never
                                // fall through to a network load for a preview request.
                                if context==COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
                                    && url.split('#').next()==Some(PREVIEW)
                                    && let Some(stream)=windows::Win32::UI::Shell::SHCreateMemStream(Some(edition.html().as_bytes())){
                                    let response=env.CreateWebResourceResponse(&stream,200,&HSTRING::from("OK"),
                                        &HSTRING::from("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n"))?;
                                    return a.SetResponse(&response)
                                }
                                true
                            }
                        };
                        if blocked_request {
                            let response = env.CreateWebResourceResponse(
                                None,
                                403,
                                &HSTRING::from("Blocked"),
                                PCWSTR::null(),
                            )?;
                            a.SetResponse(&response)?;
                            let _ = blocked.send(Event::Blocked);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(a) = args {
                        a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(a) = args {
                        a.SetHandled(true)?
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let downloads = events.clone();
            web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        a.SetCancel(true)?;
                        a.SetHandled(true)?;
                        let _ = downloads.send(Event::Blocked);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.cast::<ICoreWebView2_18>()?
                .add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                        if let Some(a) = args {
                            a.SetCancel(true)?
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            web.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(a) = args {
                        a.SetCancel(true)?
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let tx = events.clone();
            web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut raw = PWSTR::null();
                        let allowed = a.Uri(&mut raw).is_ok() && {
                            let target = take_pwstr(raw);
                            if site {
                                target.split('#').next() == Some(PREVIEW)
                            } else if local {
                                target == "about:blank"
                            } else {
                                vault::web::address(&target).is_ok_and(|address| {
                                    navigation_filter
                                        .as_ref()
                                        .is_some_and(|filter| !filter.borrow().blocks(&address))
                                })
                            }
                        };
                        if !allowed {
                            a.SetCancel(true)?;
                            let _ = tx.send(Event::Blocked);
                            let _ = tx.send(Event::Failed("Переход заблокирован".into()));
                        } else {
                            let _ = tx.send(Event::Loading);
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |view, args| {
                    if let (Some(v), Some(a)) = (view, args) {
                        let mut ok = BOOL::default();
                        a.IsSuccess(&mut ok)?;
                        let mut raw = PWSTR::null();
                        v.Source(&mut raw)?;
                        let source = take_pwstr(raw);
                        if local && ok.as_bool() {
                            let _ = events.send(Event::VideoReady);
                        } else if !local && ok.as_bool() && vault::web::address(&source).is_ok() {
                            v.DocumentTitle(&mut raw)?;
                            let _ = events.send(Event::Loaded(source, take_pwstr(raw)));
                        } else {
                            let _ = events.send(Event::Failed("Страница не загружена".into()));
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            if site {
                web.Navigate(&HSTRING::from(PREVIEW))
            } else if local {
                web.NavigateToString(&HSTRING::from(
                    super::video::HTML
                        .replace("/stream\"", &format!("/stream{fragment}\" {resume}")),
                ))
            } else {
                web.Navigate(&HSTRING::from(url))
            }
        }
    }
    pub(super) fn pdf_stream(
        &self,
        tx: async_channel::Sender<vault::Result<Vec<u8>>>,
        pdf: crate::publish::PdfSettings,
    ) -> Result<()> {
        // Keep the COM stream on the controller's STA. Only owned bytes cross
        // the channel, and the renderer never receives the destination path.
        let handler = PrintToPdfStreamCompletedHandler::create(Box::new(move |hr, stream| {
            let result = (|| {
                hr.map_err(|e| format!("Ошибка печати WebView2 · {e}"))?;
                let stream = stream.ok_or("WebView2 не вернул PDF")?;
                let mut pdf = Vec::new();
                let mut buf = vec![0u8; 65536];
                loop {
                    let mut n = 0;
                    // SAFETY: both out parameters remain live throughout Read.
                    unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut n)) }
                        .ok()
                        .map_err(|e| format!("Ошибка чтения PDF · {e}"))?;
                    if n == 0 {
                        break;
                    }
                    if pdf.len() + n as usize > vault::publish::PDF_LIMIT {
                        return Err("PDF больше 64 МиБ".to_string());
                    }
                    pdf.extend_from_slice(&buf[..n as usize]);
                }
                Ok(pdf)
            })();
            let _ = tx.try_send(result);
            Ok(())
        }));
        // SAFETY: called from the owning window after the local document loaded.
        unsafe {
            let web = self.0.CoreWebView2()?;
            let settings = web
                .cast::<ICoreWebView2_2>()?
                .Environment()?
                .cast::<ICoreWebView2Environment6>()?
                .CreatePrintSettings()?;
            let (width, height) = pdf.page_mm();
            let margin = pdf.margin_mm() / 25.4;
            settings.SetPageWidth(width / 25.4)?;
            settings.SetPageHeight(height / 25.4)?;
            settings.SetOrientation(if pdf.landscape {
                COREWEBVIEW2_PRINT_ORIENTATION_LANDSCAPE
            } else {
                COREWEBVIEW2_PRINT_ORIENTATION_PORTRAIT
            })?;
            settings.SetMarginTop(margin)?;
            settings.SetMarginBottom(margin)?;
            settings.SetMarginLeft(margin)?;
            settings.SetMarginRight(margin)?;
            settings.SetScaleFactor(pdf.scale())?;
            settings.SetShouldPrintBackgrounds(pdf.backgrounds)?;
            settings.SetShouldPrintHeaderAndFooter(false)?;
            web.cast::<ICoreWebView2_16>()?
                .PrintToPdfStream(&settings, &handler)
        }
    }

    pub(super) fn print_preview(&self) -> Result<()> {
        // SAFETY: invoked on the controller's STA after the offline page loaded.
        unsafe {
            self.0
                .CoreWebView2()?
                .cast::<ICoreWebView2_16>()?
                .ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER)
        }
    }

    #[cfg(test)]
    pub fn visible(&self) -> bool {
        let mut visible = BOOL::default();
        let mut rect = RECT::default();
        // SAFETY: the two outputs point to live stack storage.
        unsafe {
            let web = self.0.CoreWebView2().unwrap();
            let profile = web.cast::<ICoreWebView2_13>().unwrap().Profile().unwrap();
            let mut flag = BOOL::default();
            profile.IsInPrivateModeEnabled(&mut flag).unwrap();
            assert!(flag.as_bool());
            let settings = web.Settings().unwrap();
            settings.AreHostObjectsAllowed(&mut flag).unwrap();
            assert!(!flag.as_bool());
            settings.IsWebMessageEnabled(&mut flag).unwrap();
            assert!(!flag.as_bool());
            settings.IsScriptEnabled(&mut flag).unwrap();
            assert!(!flag.as_bool());
            self.0.IsVisible(&mut visible).unwrap();
            self.0.Bounds(&mut rect).unwrap();
        }
        visible.as_bool() && rect.right > rect.left && rect.bottom > rect.top
    }
    pub(super) fn video_visible(&self) -> bool {
        let mut visible = BOOL::default();
        // SAFETY: queried on the owning STA with a live output pointer.
        unsafe { self.0.IsVisible(&mut visible).is_ok() && visible.as_bool() }
    }
    pub fn pause_video(&self) {
        // SAFETY: this command is constant, issued only on the local video controller.
        unsafe {
            if let Ok(web) = self.0.CoreWebView2() {
                let _ = web.ExecuteScript(
                    &HSTRING::from("document.querySelector('video')?.pause()"),
                    &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                );
            }
        }
    }
    pub(super) fn tab_shortcuts(
        &self,
        handle: impl Fn(String, bool) -> bool + 'static,
    ) -> Result<()> {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        };
        let mut token = 0;
        // SAFETY: the controller owns the callback on the window STA. Key state
        // is read on that same message thread, for native accelerators.
        unsafe {
            self.0.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let down = |key: u16| GetKeyState(i32::from(key)) < 0;
                    let modifiers = gpui::Modifiers {
                        control: down(VK_CONTROL),
                        alt: down(VK_MENU),
                        shift: down(VK_SHIFT),
                        ..Default::default()
                    };
                    if down(VK_LWIN) || down(VK_RWIN) {
                        return Ok(());
                    }
                    let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    args.PhysicalKeyStatus(&mut status)?;
                    if status.IsKeyReleased.as_bool() {
                        return Ok(());
                    }
                    let mut code = 0;
                    args.VirtualKey(&mut code)?;
                    if code == 0x1b && modifiers == gpui::Modifiers::default() {
                        if handle("Escape".into(), status.WasKeyDown.as_bool()) {
                            args.SetHandled(true)?;
                        }
                        return Ok(());
                    }
                    if modifiers == gpui::Modifiers::default() {
                        if (0x30..=0x39).contains(&code) || (0x60..=0x69).contains(&code) {
                            if handle((code & 15).to_string(), status.WasKeyDown.as_bool()) {
                                args.SetHandled(true)?;
                            }
                            return Ok(());
                        }
                        let key = match code {
                            0x20 => Some("space"),
                            0x23 => Some("end"),
                            0x24 => Some("home"),
                            0x25 => Some("left"),
                            0x26 => Some("up"),
                            0x27 => Some("right"),
                            0x28 => Some("down"),
                            0x4d => Some("m"),
                            _ => None,
                        };
                        if let Some(key) = key {
                            if handle(key.into(), status.WasKeyDown.as_bool()) {
                                args.SetHandled(true)?;
                            }
                            return Ok(());
                        }
                    }
                    let key = match code {
                        0x09 => "tab".to_owned(),
                        0x0d => "enter".to_owned(),
                        0x25 => "left".to_owned(),
                        0x26 => "up".to_owned(),
                        0x27 => "right".to_owned(),
                        0x28 => "down".to_owned(),
                        0x21 => "pageup".to_owned(),
                        0x22 => "pagedown".to_owned(),
                        0x70..=0x87 => format!("F{}", code - 0x6f),
                        _ => match crate::hotkeys::printable_vk(code) {
                            Some(key) => key,
                            None => return Ok(()),
                        },
                    };
                    if let Some(chord) = crate::hotkeys::named_chord(&key, modifiers)
                        && handle(chord, status.WasKeyDown.as_bool())
                    {
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )
        }
    }

    pub fn attach(&self, w: &gpui::Window) -> Result<()> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w)
            .map_err(|_| windows::core::Error::from_thread())?
            .as_raw()
        else {
            unreachable!()
        };
        self.place(None);
        // SAFETY: both GPUI windows and the controller share the same STA.
        // Transfer before the previous parent is destroyed.
        unsafe { self.0.SetParentWindow(HWND(handle.hwnd.get() as _)) }
    }
    pub fn place(&self, rect: Option<[i32; 4]>) {
        // SAFETY: coordinates are relative to the parent client area in pixels.
        unsafe {
            if let Some([left, top, right, bottom]) = rect {
                let zoom = super::WEB_ZOOM.get();
                if self.1.get() != zoom && self.0.SetZoomFactor(f64::from(zoom) / 100.).is_ok() {
                    self.1.set(zoom);
                }
                let _ = self.0.SetBounds(RECT {
                    left,
                    top,
                    right,
                    bottom,
                });
            }
            let _ = self.0.SetIsVisible(rect.is_some());
        }
    }
    pub(super) fn can_move(&self, op: Op) -> bool {
        let mut available = BOOL::default();
        // SAFETY: GPUI reads the controller on its owning STA.
        unsafe {
            let Ok(web) = self.0.CoreWebView2() else {
                return false;
            };
            let result = match op {
                Op::Back => web.CanGoBack(&mut available),
                Op::Forward => web.CanGoForward(&mut available),
                _ => return false,
            };
            result.is_ok() && available.as_bool()
        }
    }

    pub(super) fn navigate_reader(&self, url: &str) -> Result<()> {
        // SAFETY: GPUI owns the controller on the STA. The same navigation
        // filter as for ordinary clicks also checks every redirect.
        unsafe { self.0.CoreWebView2()?.Navigate(&HSTRING::from(url)) }
    }

    pub(super) fn run(
        &self,
        op: Op,
        tx: Tx,
        generation: u64,
        find_host: Option<super::FindRequest>,
    ) -> Result<()> {
        // SAFETY: the extraction script is constant. Treat the response as plain data.
        unsafe {
            let web = self.0.CoreWebView2()?;
            match op {
                Op::Back => web.GoBack(),
                Op::Forward => web.GoForward(),
                Op::Reload => web.Reload(),
                Op::Reader | Op::Find => {
                    // Find searches the page even when a short selection exists.
                    let script = format!(
                        "{}({}, {})",
                        include_str!("reader_snapshot.js"),
                        matches!(op, Op::Find),
                        include_str!("reader_selection.js")
                    );
                    web.ExecuteScript(
                        &HSTRING::from(script.as_str()),
                        &ExecuteScriptCompletedHandler::create(Box::new(move |hr, json| {
                            let raw = if hr.is_ok() && json.len() <= 12_000_000 {
                                json
                            } else {
                                String::new()
                            };
                            let _ = tx.send(Event::Markup(generation, raw, find_host));
                            Ok(())
                        })),
                    )
                }
                _ => Ok(()),
            }
        }
    }
}

impl Browser {
    pub(super) fn local_video(
        &self,
        action: super::mcp::Action,
        time: vault::MediaTime,
        complete: impl FnOnce(chekakobs_mcp::Reply) + 'static,
    ) -> Result<()> {
        use super::{controls::Op as Button, mcp::Action};
        if !matches!(action, Action::Inspect | Action::CopyTime) {
            self.2.set(self.2.get().wrapping_add(1));
        }
        // Only numeric literals and fixed expressions enter this script.
        let command = match action {
            Action::Inspect | Action::CopyTime => String::new(),
            Action::Control(button) => match button {
                Button::Toggle => "toggle();",
                Button::Mute => "v.muted=!v.muted;if(!v.muted&&!v.volume)v.volume=0.5;",
                Button::Louder => {
                    "v.muted=false;v.volume=Math.min(100,Math.round(v.volume*100)+10)/100;"
                }
                Button::Quieter => {
                    "v.muted=false;v.volume=Math.max(0,Math.round(v.volume*100)-10)/100;"
                }
                Button::Speed => "v.playbackRate=v.playbackRate>=2?0.5:v.playbackRate+0.25;",
                _ => "return null;",
            }
            .into(),
            Action::Play => "if(!play(false))return null;".into(),
            Action::Pause => "v.pause();".into(),
            Action::Restart => "if(!play(true))return null;".into(),
            Action::Seek(ms) => format!(
                "if(v.readyState<1 || !({ms}>=start && {ms}<stop()))return null;v.currentTime={ms}/1000;"
            ),
            Action::Percent(percent) => format!(
                "const end=stop();
                 if(v.readyState<1 || !Number.isFinite(end) || !(end>start))return null;
                 v.currentTime=Math.min(last(end),start+Math.floor((end-start)*{percent}/100))/1000;"
            ),
            Action::Jump { forward } => {
                let delta = if forward { 10_000 } else { -10_000 };
                format!(
                    "if(v.readyState<1 || !Number.isFinite(v.currentTime))return null;
                     const end=stop();
                     if(!(end>start))return null;
                     const at=Math.round(v.currentTime*1000);
                     const ceiling=Math.max(last(end),Math.min(at,end-1));
                     v.currentTime=Math.max(start,Math.min(ceiling,at+({delta})))/1000;"
                )
            }
            Action::Speed(percent) => format!("v.playbackRate={percent}/100;"),
            Action::Volume(percent) => format!("v.volume={percent}/100;"),
            Action::Mute(muted) => format!("v.muted={muted};"),
        };
        let (start, end) = time.milliseconds();
        let limit = end.map_or_else(|| "Infinity".to_owned(), |ms| ms.to_string());
        let duration = self
            .3
            .duration
            .map_or_else(|| "Infinity".to_owned(), |ms| ms.to_string());
        // Relative actions operate on the live element, not a previous poll's
        // speed. Only these commands need the table of frame intervals.
        let seek = if matches!(action, Action::Percent(_) | Action::Jump { .. }) {
            let tail = [50, 75, 100, 125, 150, 175, 200]
                .map(|speed| super::controls::seek_tail_ms(self.3.fps, speed));
            format!(
                "const last=end=>Math.max(start,end-({tail:?}[Math.round(v.playbackRate*4)-2]??{}));",
                tail[2]
            )
        } else {
            String::new()
        };
        let script=r#"(()=>{const v=document.querySelector('video');
            if(!v || v.src.split('#')[0]!=='https://chekakobs-video.invalid/stream')return null;
            const start=START_MS, limit=END_MS;
            const stop=()=>Math.min(Number.isFinite(v.duration)&&v.duration>0?Math.round(v.duration*1000):HINT_MS,limit);
            SEEK_HELPER
            const play=restart=>{
                if(v.readyState<1 || !(stop()>start))return false;
                const at=Math.round(v.currentTime*1000);
                if(restart || v.ended || at<start || at>=stop())v.currentTime=start/1000;
                v.play().catch(()=>{});
                return true;
            };
            const toggle=()=>{if(v.paused || v.ended)play(false);else v.pause()};
            if(v.controls){
                v.controls=false;
                v.style.cursor='pointer';
                v.onclick=toggle;
                if(v.dataset.at!==undefined){
                    v.muted=v.dataset.muted==='true';
                    v.volume=Number(v.dataset.volume)/100;
                    v.defaultPlaybackRate=v.playbackRate=Number(v.dataset.speed)/100;
                    const restore=()=>{
                        const at=Number(v.dataset.at);
                        if(v.paused && at>=start && at<stop())v.currentTime=at/1000;
                    };
                    if(v.readyState>=1)restore();
                    else v.addEventListener('loadedmetadata',restore,{once:true});
                }
                // A manual seek can cancel the browser's media fragment end.
                // Keep the segment bound after a seek or a second playback.
                if(Number.isFinite(limit)){
                    let timer;
                    const enforce=()=>{
                        clearTimeout(timer);
                        if(v.seeking)return;
                        const remaining=limit-v.currentTime*1000;
                        if(remaining<=0){
                            if(!v.paused)v.pause();
                            if(remaining < -0.5)v.currentTime=limit/1000;
                        }else if(!v.paused && v.playbackRate>0){
                            timer=setTimeout(enforce,Math.max(4,Math.min(60000,remaining/v.playbackRate)));
                        }
                    };
                    for(const event of ['timeupdate','seeked','playing','ratechange','pause','seeking'])
                        v.addEventListener(event,enforce);
                    enforce();
                }
            }
            COMMAND
            const hasAudioTrack = v.readyState >= 1 && v.audioTracks != null ? v.audioTracks.length > 0 : null;
            return {backend:'webview2',hasAudioTrack,audioOutputActive:null,audioBackend:hasAudioTrack===false?null:'webview2',playing:!v.paused&&!v.ended,ended:v.ended,positionMs:Math.round(v.currentTime*1000),
                durationMs:Number.isFinite(v.duration)&&v.duration>0?Math.round(v.duration*1000):null,
                speedPercent:Math.round(v.playbackRate*100),volumePercent:Math.round(v.volume*100),muted:v.muted,seeking:v.seeking,
                outputFrame:v.readyState>=2?{width:v.videoWidth,height:v.videoHeight,fps:null,adaptive:null,headerHint:null}:null,
                readyState:v.readyState,error:v.error?.code??null};})()"#.replace("START_MS", &start.to_string()).replace("END_MS", &limit).replace("HINT_MS", &duration).replace("SEEK_HELPER", &seek).replace("COMMAND",&command);
        let hints = self.3;
        // SAFETY: this controller belongs to the GPUI thread. The completion
        // handler forwards the result without borrowing the window.
        unsafe {
            self.0.CoreWebView2()?.ExecuteScript(
                &HSTRING::from(script),
                &ExecuteScriptCompletedHandler::create(Box::new(move |hr, json| {
                    let state = hr
                        .ok()
                        .and_then(|_| serde_json::from_str::<serde_json::Value>(&json).ok())
                        .filter(|value| value.is_object())
                        .map(|mut state| {
                            if state["hasAudioTrack"].is_null() {
                                state["hasAudioTrack"] = serde_json::json!(hints.audio);
                            }
                            if state["hasAudioTrack"] == false {
                                state["audioBackend"] = serde_json::Value::Null;
                            }
                            state["audioStatus"] = if state["hasAudioTrack"] == false
                                && state["playing"] == true
                                && state["seeking"] == false
                            {
                                "noTrack".into()
                            } else {
                                serde_json::Value::Null
                            };
                            if state["durationMs"].is_null() {
                                state["durationMs"] = serde_json::json!(hints.duration);
                            }
                            let end = super::controls::timeline_end(
                                time.milliseconds(),
                                state["durationMs"].as_u64(),
                            );
                            let speed = state["speedPercent"].as_u64().unwrap_or(100) as u32;
                            let last = end.map(|stop| {
                                super::controls::last_seek_position(start, stop, hints.fps, speed)
                            });
                            state["sourceFps"] = serde_json::json!(hints.fps);
                            state["lastSeekMs"] = serde_json::json!(last);
                            let timestamp = video_timestamp(&state, time);
                            state["timestampMs"] = serde_json::json!(timestamp);
                            state["timelineEndMs"] = serde_json::json!(end);
                            state["durationPending"] = serde_json::json!(
                                state["durationMs"].is_null() && state["error"].is_null()
                            );
                            state["previewPending"] = serde_json::json!(
                                state["seeking"] == true && state["playing"] == false
                            );
                            state["message"] = serde_json::json!(if state["error"].is_null() {
                                ""
                            } else {
                                "Video playback failed"
                            });
                            if end.is_some_and(|limit| {
                                state["positionMs"].as_u64().is_some_and(|at| at >= limit)
                            }) {
                                state["ended"] = true.into();
                                state["playing"] = false.into();
                            }
                            state
                        })
                        .ok_or("Video not ready or position unavailable");
                    complete(state);
                    Ok(())
                })),
            )
        }
    }
}

// Media endpoints are exclusive. A stopped player can report exactly the
// endpoint even though the last frame is still displayed.
fn video_timestamp(state: &serde_json::Value, time: vault::MediaTime) -> Option<u64> {
    if state["seeking"] != false || state["readyState"].as_u64()? < 2 || !state["error"].is_null() {
        return None;
    }
    let (start, end) = time.milliseconds();
    let mut at = state["positionMs"].as_u64()?;
    let limit = end.into_iter().chain(state["durationMs"].as_u64()).min();
    if let Some(stop) = limit {
        if at > stop {
            return None;
        }
        if at == stop {
            at = state["lastSeekMs"].as_u64().filter(|&last| last < stop)?;
        }
    }
    (at >= start).then_some(at)
}

#[cfg(test)]
mod endpoint_tests {
    use super::video_timestamp;
    use serde_json::json;

    #[test]
    fn stopped_segment_copies_a_seekable_frame_and_rejects_stale_positions() {
        let segment = vault::MediaTime::parse("clip.mp4#t=1,2").unwrap();
        let mut state = json!({
            "readyState":2,"seeking":false,"error":null,
            "positionMs":2000,"durationMs":5000,"lastSeekMs":1960
        });
        assert_eq!(video_timestamp(&state, segment), Some(1960));
        state["positionMs"] = json!(1983);
        assert_eq!(video_timestamp(&state, segment), Some(1983));
        state["positionMs"] = json!(2001);
        assert_eq!(video_timestamp(&state, segment), None);
        state["positionMs"] = json!(2000);
        state["lastSeekMs"] = json!(999);
        assert_eq!(video_timestamp(&state, segment), None);
        state["lastSeekMs"] = json!(1960);
        state["seeking"] = json!(true);
        assert_eq!(video_timestamp(&state, segment), None);
    }
}
