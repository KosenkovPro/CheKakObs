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
pub fn start(
    w: &gpui::Window,
    profile: &std::path::Path,
    url: String,
    events: Tx,
    life: &Rc<()>,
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
                                match hr.and_then(|_| browser.setup(tx.clone(), &url)) {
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
    fn setup(&self, events: Tx, url: &str) -> Result<()> {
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
                        a.Request()?.Uri(&mut raw)?;
                        let url = take_pwstr(raw);
                        let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                        a.ResourceContext(&mut context)?;
                        if context != COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
                            && vault::web::blocked_resource(&url)
                        {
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
                        if a.Uri(&mut raw).is_err()
                            || vault::web::address(&take_pwstr(raw)).is_err()
                        {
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
                        if ok.as_bool() && vault::web::address(&source).is_ok() {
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
            web.Navigate(&HSTRING::from(url))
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
                Op::Reader=>web.ExecuteScript(&HSTRING::from("(()=>{const n=document.querySelector('article,main,[role=main]')||document.body;return n.innerText.slice(0,500000)})()"),
                    &ExecuteScriptCompletedHandler::create(Box::new(move|hr,json|{
                        let value=hr.ok().and_then(|_|serde_json::from_str::<String>(&json).ok()).filter(|s|!s.trim().is_empty());
                        let _=tx.send(Event::Text(generation,value));
                        Ok(())
                    }))),
                _=>Ok(())
            }
        }
    }
}
