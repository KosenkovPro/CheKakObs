//! Internal PDF destinations only. Never dispatch a document action.
use hayro_interpret::hayro_syntax::{
    Pdf,
    object::{Array, Dict, Name, ObjRef, Object, String as PdfString},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Called in the isolated PDF worker. No outline or text extraction needed.
pub fn pdf_page_count(bytes: Vec<u8>) -> crate::Result<u32> {
    let doc = Pdf::new(bytes).map_err(|_| "Не удалось прочитать PDF")?;
    u32::try_from(doc.pages().len())
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| "Не удалось определить число страниц PDF".into())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct PdfSection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<PdfDestination>,
    pub title: String,
    pub page: Option<u32>,
    pub depth: u8,
}
pub(crate) fn plain_text(raw: &[u8]) -> String {
    let text = if let Some(s) = raw.strip_prefix(&[0xfe, 0xff]) {
        String::from_utf16_lossy(
            &s.as_chunks::<2>()
                .0
                .iter()
                .take(1024)
                .map(|p| u16::from_be_bytes(*p))
                .collect::<Vec<_>>(),
        )
    } else if let Some(s) = raw.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        String::from_utf8_lossy(&s[..s.len().min(4096)]).into_owned()
    } else {
        // PDFDocEncoding, including characters outside Latin-1.
        raw.iter()
            .take(1024)
            .map(|&b| match b {
                0x18..=0x1f => "˘ˇˆ˙˝˛˚˜".chars().nth((b - 24) as usize).unwrap_or('�'),
                0x80..=0x9e => "•†‡…—–ƒ⁄‹›−‰„“”‘’‚™ﬁﬂŁŒŠŸŽıłœšž"
                    .chars()
                    .nth((b - 128) as usize)
                    .unwrap_or('�'),
                0xa0 => '€',
                0x7f | 0x9f | 0xad => '�',
                _ => char::from(b),
            })
            .collect()
    };
    let clean: String = text
        .chars()
        .take(512)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    clean.trim().to_owned()
}

fn title(raw: &[u8]) -> String {
    let text = plain_text(raw);
    if text.is_empty() {
        "Без названия".into()
    } else {
        text
    }
}
/// PDF user coordinates and zoom factors in thousandths, independent of raster size.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum PdfDestination {
    Xyz(Option<i64>, Option<i64>, Option<i64>),
    Fit,
    FitH(Option<i64>),
    FitV(Option<i64>),
    FitR([i64; 4]),
    FitB,
    FitBH(Option<i64>),
    FitBV(Option<i64>),
}
type Destination = (u32, Option<PdfDestination>);
type Pages = HashMap<ObjRef, u32>;
fn direct(value: Object<'_>, pages: &Pages) -> Option<Destination> {
    let dest = match value {
        Object::Array(a) => a,
        Object::Dict(d) => d.get::<Array>("D")?,
        _ => return None,
    };
    let page = *pages.get(&dest.raw_iter().next()?.as_obj_ref()?)?;
    let view = (|| {
        let mut args = dest.iter::<Object>().skip(1);
        let Object::Name(mode) = args.next()? else {
            return None;
        };
        let mut number = || match args.next()? {
            Object::Null(_) => Some(None),
            Object::Number(n) => {
                let v = f64::from(n.as_f32());
                (v.is_finite() && v.abs() <= 1e9).then_some(Some((v * 1000.).round() as i64))
            }
            _ => None,
        };
        use PdfDestination::*;
        Some(match mode.as_str() {
            "XYZ" => Xyz(number()?, number()?, number()?.filter(|v| *v > 0)),
            "Fit" => Fit,
            "FitH" => FitH(number()?),
            "FitV" => FitV(number()?),
            "FitB" => FitB,
            "FitBH" => FitBH(number()?),
            "FitBV" => FitBV(number()?),
            "FitR" => FitR([number()??, number()??, number()??, number()??]),
            _ => return None,
        })
    })();
    Some((page, view))
}
fn named(root: &Dict<'_>, pages: &Pages) -> crate::Result<HashMap<Vec<u8>, Destination>> {
    let mut names = HashMap::new();
    let mut stack = vec![];
    if let Some(tree) = root
        .get::<Dict>("Names")
        .and_then(|d| d.get::<Dict>("Dests"))
    {
        stack.push(tree)
    }
    let mut seen = HashSet::new();
    let mut budget = 20000usize;
    while let Some(node) = stack.pop() {
        if !seen.insert(node.data().as_ptr()) {
            continue;
        }
        if let Some(kids) = node.get::<Array>("Kids") {
            for kid in kids.filter_iter::<Dict>() {
                budget = budget
                    .checked_sub(1)
                    .ok_or("Слишком много узлов назначения PDF")?;
                stack.push(kid)
            }
        }
        if let Some(pairs) = node.get::<Array>("Names") {
            let mut entries = pairs.flex_iter();
            while let Some(key) = entries.next::<PdfString>() {
                budget = budget
                    .checked_sub(1)
                    .ok_or("Слишком много назначений PDF")?;
                let Some(value) = entries.next::<Object>() else {
                    break;
                };
                if key.len() <= 512
                    && let Some(page) = direct(value, pages)
                {
                    names.insert(key.as_bytes().to_vec(), page);
                }
            }
        }
    }
    Ok(names)
}
pub(crate) struct Destinations {
    pages: Pages,
    names: HashMap<Vec<u8>, Destination>,
}
impl Destinations {
    pub(crate) fn new(doc: &Pdf, root: &Dict<'_>) -> crate::Result<Self> {
        let pages: Pages = doc
            .pages()
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((p.raw().obj_id()?.into(), i as u32 + 1)))
            .collect();

        let names = named(root, &pages)?;

        Ok(Self { pages, names })
    }
    pub(crate) fn page(&self, root: &Dict<'_>, item: &Dict<'_>) -> Option<Destination> {
        let target = item.get::<Object>("Dest").or_else(|| {
            let action = item.get::<Dict>("A")?;
            if action.get::<Name>("S")?.as_str() != "GoTo" || action.get::<Object>("Next").is_some()
            {
                return None;
            }
            action.get::<Object>("D")
        });
        let legacy = root.get::<Dict>("Dests");
        target.and_then(|obj| match obj {
            Object::Name(n) => direct(legacy.as_ref()?.get::<Object>(n.as_ref())?, &self.pages),
            Object::String(s) => self.names.get(s.as_bytes()).copied(),
            other => direct(other, &self.pages),
        })
    }
}
/// Read a bounded hierarchy from a worker snapshot. Missing or external targets
/// retain a heading, so their local descendants are still reachable.
pub fn pdf_outline(bytes: Vec<u8>) -> crate::Result<(Vec<PdfSection>, u32)> {
    let doc = Pdf::new(bytes).map_err(|_| "Не удалось прочитать оглавление PDF")?;
    let root = doc
        .xref()
        .get::<Dict>(doc.xref().root_id())
        .ok_or("Отсутствует каталог PDF")?;
    let count = doc.pages().len() as u32;
    let Some(first) = root
        .get::<Dict>("Outlines")
        .and_then(|d| d.get::<Dict>("First"))
    else {
        return Ok((vec![], count));
    };
    let destinations = Destinations::new(&doc, &root)?;
    let mut stack = vec![(first, 0u8)];
    let mut seen = HashSet::new();
    let mut sections = vec![];
    while let Some((item, depth)) = stack.pop() {
        if !seen.insert(item.data().as_ptr()) {
            continue;
        }
        if depth > 64 || sections.len() >= 5000 {
            return Err("Слишком большое оглавление PDF".into());
        }
        let destination = destinations.page(&root, &item);
        let label = item.get::<PdfString>("Title");
        sections.push(PdfSection {
            title: title(label.as_deref().unwrap_or_default()),
            page: destination.map(|d| d.0),
            view: destination.and_then(|d| d.1),
            depth,
        });
        if let Some(next) = item.get::<Dict>("Next") {
            stack.push((next, depth))
        }
        if let Some(child) = item.get::<Dict>("First") {
            stack.push((child, depth + 1))
        }
    }
    Ok((sections, count))
}

#[test]
fn pdf_outline_labels() {
    assert_eq!(title(&[254, 255, 4, 1, 4, 54]), "Ёж");
    assert_eq!(title(b"Caf\xe9 \x80 A"), "Café • A");
    assert_eq!(title("\u{feff}План\nБ".as_bytes()), "План Б");
    assert_eq!(title(&[]), "Без названия")
}
