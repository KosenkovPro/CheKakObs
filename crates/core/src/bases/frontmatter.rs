//! Read-only fallback for properties outside the editor's lossless subset.
//! Never pass this projection to a YAML writer.
use super::{File, Result, Value, properties};

fn safe(value: &Value) -> bool {
    match value {
        // Only the evaluator can create tagged formula values.
        Value::Object(map) => {
            !map.contains_key("$link")
                && !(map.contains_key("$address") && map.contains_key("$split"))
                && !map.contains_key("$url")
                && !map.contains_key("$file")
                && !map.contains_key("$image")
                && super::computed::regexp(value).is_none()
                && !map.contains_key("$icon")
                && !map.contains_key("$html")
                && !map.contains_key("$date")
                && !map.contains_key("$duration")
                && map.values().all(safe)
        }
        Value::Array(values) => values.iter().all(safe),
        _ => true,
    }
}

impl File<'_> {
    pub(super) fn read_nested(&mut self, text: &str, scan_links: bool) -> Result<()> {
        if let Some(mut props) = properties::nested(text).filter(|map| {
            !map.get("$regexp")
                .is_some_and(|v| v.get("source").and_then(Value::as_str).is_some())
                && !(map.contains_key("$address") && map.contains_key("$split"))
                && map.values().all(safe)
        }) {
            if scan_links {
                for value in props.values() {
                    self.collect_value(value)?;
                }
            }
            properties::project_plain_dates(text, &mut props, |s| super::temporal::parse(s).ok());
            self.props = props;
        } else {
            self.incomplete_yaml = true;
        }
        if scan_links {
            self.collect_body(properties::body(text))?;
        }
        Ok(())
    }

    fn collect_value(&mut self, value: &Value) -> Result<()> {
        match value {
            Value::String(s) => {
                for (_, _, raw) in crate::defined_links::occurrences(s) {
                    self.add_link(raw)?;
                }
            }
            Value::Array(values) => {
                for v in values {
                    self.collect_value(v)?;
                }
            }
            Value::Object(map) => {
                for v in map.values() {
                    self.collect_value(v)?;
                }
            }
            _ => (),
        }
        Ok(())
    }
}
