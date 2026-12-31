use gpui::Modifiers;

// GPUI may emit the shifted printable character without the Shift bit.
// Convert only physical key events here. Saved bindings and MCP use a
// layout-independent spelling even when the OS keyboard layout changes.
pub(super) fn event(name: &str, mut modifiers: Modifiers) -> Option<String> {
    if !modifiers.control && !modifiers.alt && !name.starts_with(['f', 'F']) {
        return None;
    }
    let mut chars = name.chars();
    if let Some(ch) = chars.next()
        && chars.next().is_none()
        && !ch.is_ascii_alphanumeric()
    {
        #[cfg(windows)]
        if let Ok(code) = u16::try_from(ch.to_lowercase().next()? as u32) {
            // SAFETY: VkKeyScanW takes one UTF-16 value and has no pointer arguments.
            let vk = unsafe { windows_sys::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW(code) };
            if vk >= 0
                && vk >> 8 <= 1
                && let Some(base) = printable_vk((vk & 255) as u32)
            {
                modifiers.shift |= vk >> 8 == 1;
                return super::named_chord(&base, modifiers);
            }
        }
        if let Some(base) = shifted_base(ch) {
            modifiers.shift = true;
            return super::named_chord(base, modifiers);
        }
    }
    super::named_chord(name, modifiers)
}

// Shared fallback for shifted US symbols. Imported settings must not query
// the active OS layout, which can change between preview and commit.
pub(super) fn shifted_base(ch: char) -> Option<&'static str> {
    let shifted = "!@#$%^&*()_+{}|:\"<>?~";
    let base = "1234567890-=[]\\;',./\x60";
    let index = shifted.chars().position(|v| v == ch)?;
    Some(&base[index..index + 1])
}

#[cfg(windows)]
pub(crate) fn printable_vk(code: u32) -> Option<String> {
    let ch = match code {
        0x30..=0x39 | 0x41..=0x5a => code as u8 as char,
        0xba => ';',
        0xbb => '=',
        0xbc => ',',
        0xbd => '-',
        0xbe => '.',
        0xbf => '/',
        0xc0 => '\x60',
        0xdb => '[',
        0xdc => '\\',
        0xdd => ']',
        0xde => '\'',
        _ => return None,
    };
    Some(ch.to_string())
}
