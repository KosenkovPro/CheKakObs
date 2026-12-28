use super::parser::Expr;

/// Produce a single-line expression without treating selected Markdown as
/// operators. Match both LF and CRLF when copying between notes.
pub fn selected_query(parts: &[String], literal: bool) -> Option<String> {
    if parts.is_empty() || parts.iter().any(|s| s.is_empty() || s.contains('\0')) {
        return None;
    }
    let mut total = 0usize;
    let mut terms = Vec::new();
    for part in parts {
        total = total.checked_add(part.len())?;
        if total > 4096 {
            return None;
        }
        let term = if part.chars().any(char::is_control) {
            let normalized = part.replace("\r\n", "\n").replace('\r', "\n");
            let mut pattern = String::new();
            for c in normalized.chars() {
                match c {
                    '\n' => pattern.push_str(r"\r?\n"),
                    '/' => pattern.push_str(r"\/"),
                    c if c.is_control() => pattern.push_str(&format!(r"\x{{{:x}}}", c as u32)),
                    _ => pattern.push_str(&regex::escape(&c.to_string())),
                }
            }
            format!("/{pattern}/")
        } else if parts.len() == 1 && !literal {
            // Existing shortcut accepts a selected query, including search operators.
            return Some(part.clone());
        } else {
            format!("\"{}\"", part.replace('\\', "\\\\").replace('"', "\\\""))
        };
        if !terms.contains(&term) {
            terms.push(term);
        }
    }
    let query = terms.join(" OR ");
    Expr::parse(&query, false).ok()?;
    Some(query)
}
