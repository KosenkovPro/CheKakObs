use super::*;
use crate::{
    mcp_session::digest_hex,
    updates::{CURRENT, Release, TARGET},
};

fn describe(release: &Release) -> Value {
    json!({"tag":release.tag, "preview":release.preview, "newer":release.newer(),
        "url":release.url(), "count":release.assets.len(), "compatibleCount":release.matching().count()})
}

impl Panel {
    pub(crate) fn request(
        &mut self,
        name: &str,
        a: &Value,
        cx: &mut Context<Self>,
    ) -> chekakobs_mcp::Reply {
        let phase = match self.phase {
            Phase::Idle => "idle",
            #[cfg(all(windows, target_arch = "x86_64"))]
            Phase::InspectingInstall => "inspectingInstall",
            #[cfg(all(windows, target_arch = "x86_64"))]
            Phase::InstallReport => "installReport",
            Phase::Checking => "checking",
            Phase::Ready => "ready",
            Phase::Failed => "failed",
            Phase::Picking => "picking",
            Phase::Verifying => "verifying",
            Phase::Verified => "verified",
            Phase::Rejected => "rejected",
            Phase::Cancelled => "cancelled",
        };
        let report = self.report.as_ref();
        let latest = report.and_then(|r| r.latest.as_ref());
        let fallback = report.and_then(|r| r.fallback.as_ref());
        let platform = report.and_then(Report::platform_update);
        let recommended = platform.and_then(Release::recommended);
        let total = latest
            .into_iter()
            .chain(fallback)
            .map(|r| r.assets.len())
            .sum::<usize>();
        let mut actions = vec![];
        if !self.busy {
            actions.extend(["checkStable", "checkPreview", "open"]);
            #[cfg(all(windows, target_arch = "x86_64"))]
            actions.push("inspectInstall");
            if platform.is_some() {
                actions.push("openPlatform");
            }
            if recommended.is_some() {
                actions.extend(["copyName", "copyDigest"]);
            }
            if total > 0 {
                actions.push("verifyPicked");
            }
        }
        let mut state = json!({"current":CURRENT,"target":TARGET,"phase":phase,"busy":self.busy,
            "includePreview":self.preview,"limited":report.is_some_and(|r|r.limited),
            "latest":latest.map(describe),"fallback":fallback.map(describe),
            "url":report.map(Report::url).unwrap_or_else(||RELEASES.into()),
            "platformUpdate":platform.map(|r|&r.tag),"recommended":recommended.map(|a|&a.name),
            "checkError":matches!(self.phase, Phase::Failed).then_some(&self.message),
            "verification":self.verification,"actions":actions,"total":total});
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(result) = &self.installation {
            state["installation"] = result.state();
        }
        let token = digest_hex(&format!("{:?}/{}/{state}", cx.entity_id(), self.revision));
        let offset = a["offset"].as_u64().unwrap_or(0) as usize;
        if offset > total
            || ((name != "desktop_updates" || offset > 0 || a.get("token").is_some())
                && a["token"] != token)
        {
            return Err("Update panel changed. Refresh desktop_updates");
        }
        if name == "desktop_updates" {
            if ["fileName", "size", "sha256"]
                .iter()
                .any(|key| a.get(*key).is_some())
            {
                if self.busy || a["token"] != token {
                    return Err("Wait for the report and include its current token");
                }
                let file = a["fileName"]
                    .as_str()
                    .filter(|s| {
                        !s.is_empty()
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
                    })
                    .ok_or("Supply the original fileName without directories")?;
                let size = a["size"].as_u64().ok_or("Supply size in bytes")?;
                let hash = a["sha256"]
                    .as_str()
                    .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or("Supply a hexadecimal SHA-256 digest")?;
                let (release, asset) = report
                    .ok_or("Check for updates first")?
                    .asset_for(std::path::Path::new(file))
                    .map_err(|_| "No unique release asset for this fileName")?;
                // Metadata supplied by an agent is never a local verification result.
                state["comparison"] = json!({"tag":release.tag,"name":file,"compatible":asset.compatible(),
                    "sizeMatches":size==asset.size,"digestMatches":hash.eq_ignore_ascii_case(&asset.digest)});
            }
            let limit = a["limit"].as_u64().unwrap_or(25).clamp(1, 100) as usize;
            let items = latest
                .into_iter()
                .chain(fallback)
                .flat_map(|r| {
                    r.assets.iter().map(move |asset| {
                        json!({"tag":r.tag,"name":asset.name,"size":asset.size,"sha256":asset.digest,
                            "target":asset.target,"compatible":asset.compatible()})
                    })
                })
                .skip(offset)
                .take(limit)
                .collect::<Vec<_>>();
            let next = offset + items.len();
            state["token"] = json!(token);
            state["nextOffset"] = json!((next < total).then_some(next));
            state["items"] = Value::Array(items);
            return Ok(state);
        }
        let op = a["operation"]
            .as_str()
            .filter(|op| actions.contains(op))
            .ok_or("Update action unavailable")?;
        let task = match op {
            "checkStable" => Task::Check(false),
            "checkPreview" => Task::Check(true),
            "open" => Task::Visit,
            "openPlatform" => Task::VisitPlatform,
            "copyName" => Task::CopyName,
            "copyDigest" => Task::CopyDigest,
            "verifyPicked" => Task::Verify,
            #[cfg(all(windows, target_arch = "x86_64"))]
            "inspectInstall" => Task::InspectInstall,
            _ => return Err("Unknown update action"),
        };
        self.update_task(task, cx);
        Ok(json!({"dispatched":true,"busy":self.busy}))
    }
}
