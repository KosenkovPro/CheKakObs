use super::*;
use crate::properties::changes;

const BAD: &str = "Правка затрагивает структуру YAML";
const GROUP: &str = "Укажите существующую группу свойств";

fn checked(
    src: &str,
    expected: &[Field],
    patch: (Range<usize>, String),
) -> Result<(Range<usize>, String)> {
    let mut next = src[..src.len() - body(src).len()].to_owned();
    next.get(patch.0.clone()).ok_or(BAD)?;
    next.replace_range(patch.0.clone(), &patch.1);
    let parsed = projection(&next).ok_or(BAD)?;
    if tree(expected).ok_or(BAD)? != tree(&parsed).ok_or(BAD)? {
        return Err(BAD.into());
    }
    Ok(patch)
}

pub(in crate::properties) fn add_leaf(
    src: &str,
    key: &str,
    format: Format,
    encoded: &str,
) -> Result<(Range<usize>, String)> {
    let (mut expected, names) = located_leaves(src).ok_or(BAD)?;
    let (parent, leaf) = key.rsplit_once('.').unwrap_or(("", key));
    if key.len() > 1024 || key.starts_with('.') || encoded.len() > MAX_HEADER {
        return Err(BAD.into());
    }
    changes::check_name(&[], leaf, None)?;
    if names.contains_key(&key.to_lowercase()) {
        return Err("Свойство с таким именем уже есть".into());
    }
    // Parse the encoded value alone before splicing it into its actual context.
    let mut new = fields(&format!("---\nvalue: {encoded}\n---\n"))?
        .pop()
        .ok_or(BAD)?;
    if new.format() != Some(format) {
        return Err(BAD.into());
    }
    new.key = key.to_owned();
    let label = if plain(leaf) && kind(leaf) == Kind::Text {
        leaf.to_owned()
    } else {
        serde_json::to_string(leaf).map_err(crate::err)?
    };
    let entry = format!("{label}: {encoded}");
    let prefix = if parent.is_empty() {
        String::new()
    } else {
        format!("{parent}.")
    };
    let first = expected
        .iter()
        .filter(|f| f.key.starts_with(&prefix))
        .filter_map(|f| {
            let part = f.key[prefix.len()..].split('.').next()?;
            names
                .get(&format!("{prefix}{part}").to_lowercase())
                .map(|r| r.start)
        })
        .min()
        .ok_or(GROUP)?;
    let start = src[..first].rfind('\n').ok_or(BAD)? + 1;
    let indent = &src[start..first];
    let token = if indent.trim().is_empty() {
        let newline = if src[..start].ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        format!("{entry}{newline}{indent}")
    } else if indent.trim_end().ends_with('{') {
        format!("{entry}, ")
    } else {
        return Err(GROUP.into());
    };
    expected.push(new);
    checked(src, &expected, (first..first, token))
}

pub fn can_delete_field(fields: &[Field], key: &str) -> bool {
    if !fields.iter().any(|f| f.key == key && !f.read_only) {
        return false;
    }
    if !values_only(fields) {
        return true;
    }
    let Some((parent, _)) = key.rsplit_once('.') else {
        return true;
    };
    let prefix = format!("{parent}.");
    fields
        .iter()
        .any(|f| f.key != key && f.key.starts_with(&prefix))
}

pub(in crate::properties) fn delete_leaf(src: &str, key: &str) -> Result<(Range<usize>, String)> {
    let (mut expected, names) = located_leaves(src).ok_or(BAD)?;
    if !can_delete_field(&expected, key) {
        return Err("Нельзя оставить группу без свойств".into());
    }
    let i = expected.iter().position(|f| f.key == key).ok_or(BAD)?;
    let field = expected.remove(i);
    let anchor = names.get(&key.to_lowercase()).ok_or(BAD)?;
    let start = src[..anchor.start].rfind('\n').ok_or(BAD)? + 1;
    let patch = if src[start..anchor.start].trim().is_empty() {
        changes::remove(src, &field, start)?
    } else {
        let mut end = field.values.last().map_or(anchor.end + 1, |v| v.span.end);
        if field.list {
            end += src[end..].find(']').ok_or(BAD)? + 1;
        }
        let after = src[end..].trim_start_matches(' ');
        let range = if let Some(rest) = after.strip_prefix(',') {
            anchor.start..src.len() - rest.trim_start_matches(' ').len()
        } else {
            let before = src[..anchor.start]
                .trim_end_matches(' ')
                .strip_suffix(',')
                .ok_or(BAD)?;
            before.len()..end
        };
        (range, String::new())
    };
    checked(src, &expected, patch)
}

#[test]
fn scoped_add_and_remove() {
    let src = "---\r\nteam:\r\n  meta: {rank: 1, tags: ['a,b']} # stay\r\n  name: X\r\n---\r\nBody";
    for key in ["team.meta.label", "team.label", "label"] {
        let (r, t) = change(src, Action::Add(Format::Text), key, "a,b").unwrap();
        let mut next = src.to_owned();
        next.replace_range(r, &t);
        let (r, t) = change(&next, Action::Delete, key, "").unwrap();
        next.replace_range(r, &t);
        assert_eq!(next, src);
    }
    assert!(change(src, Action::Add(Format::Text), "team.META", "x").is_err());
    assert!(change(src, Action::Add(Format::Text), "no.key", "x").is_err());
    assert!(change("---\na: {b: 1}\n---\n", Action::Delete, "a.b", "").is_err());
}
