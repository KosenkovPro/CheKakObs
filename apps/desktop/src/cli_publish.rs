use super::*;

pub(super) fn run(a: &Args, reader: &mut VaultReader, out: &mut Output<'_>) -> Result<()> {
    if a.cmd == "publish:status" {
        let filtered = ["new", "changed", "deleted", "blocked"]
            .iter()
            .any(|key| a.has(key));
        let mut count = 0;
        for change in reader.publication_changes()? {
            if filtered && !a.has(change.status) {
                continue;
            }
            out.row(
                &format!("{}\t{}", change.status, change.path),
                || json!({"status":change.status, "path":change.path}),
            )?;
            count += 1;
        }
        return out.finish(count);
    }
    let published = reader.published_site()?;
    if a.cmd == "publish:list" {
        let Some(site) = published else {
            return out.finish(0);
        };
        for path in site.files() {
            out.row(path, || json!(path))?;
        }
        return out.finish(site.files().len());
    }
    let site = published.ok_or("Нет подтверждённой публикации")?;
    let name = site.site().label();
    let url = site.url();
    let count = site.files().len();
    if out.json {
        out.write(&json!({"name":name, "url":url, "home":site.site().home, "files":count, "source":"lastVerifiedUpload"}).to_string())?;
        out.write("\n")
    } else {
        out.write(&format!(
            "name\t{name}\nurl\t{}\nfiles\t{count}\n",
            url.as_deref().unwrap_or_default()
        ))
    }
}
