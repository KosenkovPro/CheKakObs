use super::{Result, Vault};

/// Validate again on navigation, including redirects from an allowed page.
pub fn address(raw: &str) -> Result<String> {
    let bad = "Укажите адрес http:// или https:// без пароля";
    let raw = raw.trim();
    if raw.len() > 8192
        || raw.contains(['\\', '\0'])
        || raw
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return Err(bad.into());
    }
    let (scheme, tail) = raw.split_once("://").ok_or(bad)?;
    if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https")
        || tail.starts_with('/')
        || tail
            .split(['/', '?', '#'])
            .next()
            .is_some_and(|s| s.contains('@'))
    {
        return Err(bad.into());
    }
    let url = url::Url::parse(raw).map_err(|_| bad)?;
    if url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.as_str().len() > 8192
    {
        return Err(bad.into());
    }
    Ok(url.into())
}
/// Match complete host labels only. No remote filter list is fetched.
pub fn blocked_resource(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return true;
    };
    if !matches!(url.scheme(), "http" | "https") {
        return true;
    }
    let host = url.host_str().unwrap_or("").trim_end_matches('.');
    [
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "adnxs.com",
        "ads.localhost",
    ]
    .iter()
    .any(|suffix| host == *suffix || host.strip_suffix(suffix).is_some_and(|s| s.ends_with('.')))
}
impl Vault {
    pub fn web_profile(&self) -> Result<std::path::PathBuf> {
        let dir = self.state_dir("web", &self.root)?;
        std::fs::create_dir_all(&dir).map_err(super::err)?;
        self.state_dir("web", &self.root)
    }
    /// Web text stays literal, even if it contains embeds, HTML or front matter.
    pub fn save_page(&mut self, raw: &str, title: &str, text: &str) -> Result<String> {
        let url = address(raw)?;
        if text.trim().is_empty() || text.len() > 2_000_000 || text.contains('\0') {
            return Err("Пустая или слишком большая страница".into());
        }
        let name = title
            .chars()
            .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            .take(72)
            .collect::<String>();
        let name = if name.trim().is_empty() {
            "Веб-страница"
        } else {
            name.trim()
        };
        let mut depth = 3;
        for l in text.lines() {
            depth = depth.max(l.trim_start().bytes().take_while(|b| *b == b'~').count() + 1);
        }
        if depth > 128 {
            return Err("Слишком длинная граница блока".into());
        }
        let fence = "~".repeat(depth);
        let source = url
            .replace('<', "%3C")
            .replace('>', "%3E")
            .replace('[', "%5B")
            .replace(']', "%5D");
        let body = format!(
            "# {name}\n\n[Источник](<{source}>)\n\n{fence}text\n{}\n{fence}\n",
            text.replace("\r\n", "\n").replace('\r', "\n")
        );
        for i in 1..=999 {
            let path = if i == 1 {
                format!("{name}.md")
            } else {
                format!("{name} {i}.md")
            };
            if self.contains_note(&path)
                || self.destination(&path)?.try_exists().map_err(super::err)?
            {
                continue;
            }
            self.create(&path, &body)?;
            return Ok(path);
        }
        Err("Нет свободного имени для страницы".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn block_subresources() {
        assert!(blocked_resource("https://x.doubleclick.net/a"));
        assert!(blocked_resource("https://DOUBLECLICK.NET./"));
        assert!(blocked_resource("file:///C:/test"));
        assert!(!blocked_resource("https://notdoubleclick.net/"));
        assert!(!blocked_resource("https://example.org/doubleclick.net"));
    }
    #[test]
    fn schemes() {
        for raw in [
            "file:///C:/test",
            "javascript:alert(1)",
            "data:text/plain,x",
            "https://user:pass@site/",
            "https://host\\@bad",
            "//localhost",
            "https://a/\nb",
            "obsidian://open",
            "https:///bad",
        ] {
            assert!(address(raw).is_err(), "{raw}");
        }
        assert_eq!(
            address("HTTPS://EXAMPLE.COM/а").unwrap(),
            "https://example.com/%D0%B0"
        );
    }
    #[test]
    fn link_and_safe_copy() {
        let d = tempfile::tempdir().unwrap();
        let mut v = Vault::open(d.path()).unwrap();
        let url = "http://127.0.0.1:8137/demo";
        v.create("Тест.md", &format!("[Ссылка]({url})")).unwrap();
        let page = v.reading_page("Тест.md", None).unwrap();
        assert!(page.lines.iter().any(|l| l.text == "Ссылка"
            && matches!(&l.spans[0].1,crate::Inline::Link{target,..} if target==url)));
        let name = v
            .save_page(url, "..//Тест", "~~~\n![[Тест]]\n---\n#tag")
            .unwrap();
        assert_eq!(name, "Тест 2.md");
        let saved = v.read(&name).unwrap();
        assert!(saved.text.contains("~~~~text"));
        assert!(!saved.links.contains(&"Тест".to_string()));
        assert!(v.save_page("file:///bad", "Тест", "x").is_err());
        assert_eq!(v.read("Тест.md").unwrap().text, format!("[Ссылка]({url})"));
    }
}
