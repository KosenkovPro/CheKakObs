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
pub struct Browser(ICoreWebView2Controller);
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
    Site(std::sync::Arc<vault::publish::Edition>),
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
                                    let _ = tx.send(Event::Failed(format!("WebView2 · {hr:?}")));
                                    return Ok(());
                                };
                                let browser = Browser(ctrl);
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
                                        let _ = tx.send(Event::Failed(e.to_string()));
                                    }
                                }
                                Ok(())
                            },
                        )),
                    )
                })();
                if let Err(e) = result {
                    let _ = events.send(Event::Failed(e.to_string()));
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
        let fragment = match &source {
            Source::Video(v) => v.time.fragment(),
            _ => String::new(),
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
                            Source::Network(filter)=>context!=COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT && filter.borrow().blocks(&url),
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
                                vault::web::address(&target).is_ok()
                            }
                        };
                        if !allowed {
                            a.SetCancel(true)?;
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
                    super::video::HTML.replace("/stream\"", &format!("/stream{fragment}\"")),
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
    pub fn run(&self, op: Op, tx: Tx, generation: u64) -> Result<()> {
        // SAFETY: the extraction script is constant. Treat the response as plain data.
        unsafe {
            let web = self.0.CoreWebView2()?;
            match op{
                Op::Back=>web.GoBack(),
                Op::Forward=>web.GoForward(),
                Op::Reload=>web.Reload(),
                Op::Reader=>web.ExecuteScript(&HSTRING::from("(()=>{const s=window.getSelection()?.toString().trim();const n=document.querySelector('article,main,[role=main]')||document.body;const t=s||n.innerText;return [!!s,t.length>500000,t.length>500000?'':t]})()"),
                    &ExecuteScriptCompletedHandler::create(Box::new(move|hr,json|{
                        let value=hr.ok().and_then(|_|serde_json::from_str::<(bool,bool,String)>(&json).ok());
                        let _=tx.send(Event::Text(generation,value));
                        Ok(())
                    }))),
                _=>Ok(())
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
        use super::mcp::Action;
        // Only numeric literals and fixed expressions enter this script.
        let command = match action {
            Action::Inspect | Action::CopyTime => String::new(),
            Action::Play => "v.play().catch(()=>{});".into(),
            Action::Pause => "v.pause();".into(),
            Action::Restart => format!(
                "v.currentTime={}/1000;v.play().catch(()=>{{}});",
                time.milliseconds().0
            ),
            Action::Seek(ms) => format!(
                "if(v.readyState<1 || {ms}/1000>=v.duration)return null;v.currentTime={ms}/1000;"
            ),
            Action::Jump { forward } => {
                let (start, end) = time.milliseconds();
                let limit = end.map_or_else(|| "Infinity".to_owned(), |ms| ms.to_string());
                let delta = if forward { 10_000 } else { -10_000 };
                format!(
                    "if(v.readyState<1 || !Number.isFinite(v.currentTime))return null;
                     const stop=Math.min(v.duration*1000,{limit});
                     if(!(stop>{start}))return null;
                     v.currentTime=Math.max({start},Math.min(stop-1,v.currentTime*1000+({delta})))/1000;"
                )
            }
            Action::Speed(percent) => format!("v.playbackRate={percent}/100;"),
            Action::Volume(percent) => format!("v.volume={percent}/100;"),
            Action::Mute(muted) => format!("v.muted={muted};"),
        };
        let script=r#"(()=>{const v=document.querySelector('video');
            if(!v || v.src.split('#')[0]!=='https://chekakobs-video.invalid/stream')return null;
            COMMAND
            return {playing:!v.paused&&!v.ended,ended:v.ended,positionMs:Math.round(v.currentTime*1000),
                durationMs:Number.isFinite(v.duration)?Math.round(v.duration*1000):null,
                speedPercent:Math.round(v.playbackRate*100),volumePercent:Math.round(v.volume*100),muted:v.muted,seeking:v.seeking,
                readyState:v.readyState,error:v.error?.code??null};})()"#.replace("COMMAND",&command);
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
                            let timestamp = video_timestamp(&state, time);
                            state["timestampMs"] = serde_json::json!(timestamp);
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
            at = stop.checked_sub(1)?;
        }
    }
    (at >= start).then_some(at)
}
