use super::{Signal, Surface};
use gpui::KeyDownEvent;

impl Surface {
    // Native children normally receive their own keys. GPUI handles these
    // when it owns focus, including GTK's offscreen Wayland viewport.
    pub(in crate::web) fn key(&self, event: &KeyDownEvent) -> bool {
        let native = self.native.borrow();
        let Some(child) = native.as_ref().filter(|v| v.visible) else {
            return false;
        };
        let key = &event.keystroke;
        let m = key.modifiers;
        let script = match crate::hotkeys::chord(key).as_deref() {
            Some("Ctrl+C") => {
                if event.is_held {
                    return true;
                }
                let tx = self.sender.clone();
                return child.view.evaluate_script_with_callback(
                    "(()=>{const t=window.getSelection()?.toString()||'';return t.length<=500000?t:''})()",
                    move |response|{
                        if let Ok(text)=serde_json::from_str::<String>(&response) && !text.is_empty() {
                            let _=tx.try_send(Signal::Copy(text));
                        }
                    }
                ).is_ok();
            }
            Some("Ctrl+A") => "window.getSelection().selectAllChildren(document.body)",
            _ if m.control || m.platform || m.alt => return false,
            _ => match key.key.as_str() {
                "tab" => {
                    let step = if m.shift { -1 } else { 1 };
                    let js = format!(
                        r#"(()=>{{
                        const items=Array.from(document.querySelectorAll('a[href],summary'))
                            .filter(e=>e.getClientRects().length&&getComputedStyle(e).visibility==='visible');
                        if(!items.length)return;
                        const i=items.indexOf(document.activeElement),step={step};
                        const n=i<0?(step>0?0:items.length-1):(i+step+items.length)%items.length;
                        const e=items[n];e.focus();e.scrollIntoView({{block:'nearest',inline:'nearest'}});
                    }})()"#
                    );
                    return child.view.evaluate_script(&js).is_ok();
                }
                "enter" => {
                    if event.is_held {
                        return true;
                    }
                    "document.activeElement?.closest('a[href],summary')?.click()"
                }
                "escape" => {
                    "window.getSelection().removeAllRanges();document.activeElement?.blur()"
                }
                "home" => "window.scrollTo(0,0)",
                "end" => "window.scrollTo(0,document.scrollingElement.scrollHeight)",
                "left" => "window.scrollBy(-40,0)",
                "right" => "window.scrollBy(40,0)",
                "up" => "window.scrollBy(0,-40)",
                "down" => "window.scrollBy(0,40)",
                "pageup" => "window.scrollBy(0,-Math.max(32,innerHeight-32))",
                "space" if m.shift => "window.scrollBy(0,-Math.max(32,innerHeight-32))",
                "pagedown" | "space" => "window.scrollBy(0,Math.max(32,innerHeight-32))",
                _ => return false,
            },
        };
        child.view.evaluate_script(script).is_ok()
    }
}
