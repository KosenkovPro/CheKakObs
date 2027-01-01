//! Platform-independent validation of the bundled dependency inventory.
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const PINS: &str = include_str!("../../../../scripts/tls-notices.json");
#[derive(Default)]
pub(crate) struct Notices {
    pub packages: usize,
    pub total: usize,
    pub verified: usize,
    pub manual: Vec<String>,
    pub first_issue: Option<String>,
    pub complete: bool,
}

impl Notices {
    pub fn state(&self) -> Value {
        json!({"packages":self.packages,"files":self.total,"matched":self.verified,
        "manualReviewCount":self.manual.len(),"manualReviewExamples":self.manual.iter().take(8).collect::<Vec<_>>(),
        "firstIssue":self.first_issue,"complete":self.complete})
    }
}

pub(super) fn component(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+ ()@".contains(&b))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit())
}

pub(super) struct Plan {
    pub expected: BTreeSet<String>,
    pub digests: BTreeMap<String, String>,
}

pub(super) fn plan(index: &Value, report: &mut Notices) -> Result<Plan, &'static str> {
    if index["target"] != super::TARGET {
        return Err("candidate");
    }
    let packages = index["packages"]
        .as_array()
        .filter(|p| !p.is_empty() && p.len() <= 8192)
        .ok_or("invalid")?;
    let upstream: Value =
        serde_json::from_str(include_str!("../../../../docs/upstream/index.json"))
            .map_err(|_| "invalid")?;
    let mut pins = BTreeMap::new();
    for entry in upstream.as_array().ok_or("invalid")? {
        for folder in entry["packages"].as_array().ok_or("invalid")? {
            if pins
                .insert(folder.as_str().ok_or("invalid")?, entry)
                .is_some()
            {
                return Err("invalid");
            }
        }
    }
    let mut digests = BTreeMap::new();
    let mut folders = BTreeSet::new();
    let mut expected = BTreeSet::new();
    let mut manual = BTreeSet::new();
    for p in packages {
        let name = p["name"].as_str().ok_or("invalid")?;
        let version = p["version"].as_str().ok_or("invalid")?;
        let folder = format!("{name}-{version}");
        if !component(&folder)
            || name.is_empty()
            || semver::Version::parse(version).is_err()
            || !folders.insert(folder.clone())
        {
            return Err("invalid");
        }
        let files = p["files"].as_array().ok_or("invalid")?;
        let mut supplements = files
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| s.starts_with("upstream/"));
        let first = supplements.next();
        if first.is_some() || !p["upstream"].is_null() {
            report.first_issue = Some(folder.clone());
            let pin = pins.get(folder.as_str()).ok_or("upstream")?;
            let relative = format!("upstream/{}", pin["file"].as_str().ok_or("invalid")?);
            let name = format!("licenses/{folder}/{relative}");
            if first != Some(relative.as_str())
                || supplements.next().is_some()
                || ["source", "revision", "license", "sha256"]
                    .iter()
                    .any(|&field| p["upstream"].get(field) != pin.get(field))
                || digests
                    .insert(name, pin["sha256"].as_str().ok_or("invalid")?.to_owned())
                    .is_some()
            {
                return Err("upstream");
            }
            report.first_issue = None;
        }
        let has_text = files.iter().filter_map(Value::as_str).any(|s| {
            let lower = s.to_ascii_lowercase();
            ["license", "licence", "copying"]
                .iter()
                .any(|needle| lower.contains(needle))
        }) || p["upstream"]["license"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty());
        if !p["license"].as_str().is_some_and(|s| !s.trim().is_empty())
            || files.is_empty()
            || !has_text
        {
            manual.insert(folder.clone());
        }
        for f in files {
            let relative = f.as_str().ok_or("invalid")?;
            if relative.len() > 1024
                || relative.split('/').count() > 12
                || !relative.split('/').all(component)
                || expected.len() >= 32768
                || !expected.insert(format!("licenses/{folder}/{relative}"))
            {
                return Err("invalid");
            }
        }
    }
    let mut declared = BTreeSet::new();
    for value in index["manual_review"].as_array().ok_or("invalid")? {
        let folder = value
            .as_str()
            .filter(|s| folders.contains(*s))
            .ok_or("invalid")?;
        if !declared.insert(folder.to_owned()) {
            return Err("invalid");
        }
    }
    if !manual.is_subset(&declared) {
        return Err("inventory");
    }
    report.packages = folders.len();
    report.manual = declared.into_iter().collect();
    report.total = expected.len();
    let pins: BTreeMap<String, BTreeMap<String, String>> =
        serde_json::from_str(PINS).map_err(|_| "invalid")?;
    for (folder, files) in pins {
        for (relative, hash) in files {
            let path = format!("licenses/{folder}/{relative}");
            if !expected.contains(&path) || digests.insert(path.clone(), hash).is_some() {
                report.first_issue = Some(path);
                return Err("pinned");
            }
        }
    }
    Ok(Plan { expected, digests })
}
