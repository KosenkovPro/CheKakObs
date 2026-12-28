//! Keep line endings in their original slots. Move only the contents and map
//! selections by source row, including when a block is duplicated.
use super::*;
use crate::{Result, references};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineAction {
    Up,
    Down,
    Duplicate,
    RawUp,
    RawDown,
    RawDuplicate,
    SelectLines,
    DeleteLines,
    InsertAbove,
    InsertBelow,
    InsertRule,
    JoinLines,
    SortLinesAsc,
    SortLinesDesc,
    UniqueLines,
}

mod transform;

struct Group {
    rows: Range<usize>,
    list: Option<usize>,
    roots: Vec<usize>,
}

/// Capture whole physical lines once, in source order. The selected bytes
/// differ from the deletion range for a final line without a trailing EOL.
pub fn copy_lines(src: &str, selections: &[(Range<usize>, bool)]) -> Result<String> {
    let mut spans = reorder_lines(src, selections, LineAction::SelectLines)?.selections;
    spans.sort_unstable_by_key(|(range, _)| range.start);
    let mut text = String::new();
    for (range, _) in spans {
        if range.is_empty() {
            // An empty final row has no bytes of its own.
            if src[..range.start].ends_with("\r\n") {
                text.push('\r');
            }
            text.push('\n');
        } else {
            text.push_str(&src[range]);
        }
    }
    Ok(text)
}

/// Insert before each distinct cursor row. Preserve all original columns,
/// including multiple cursors on the same row. The editor uses LF internally.
pub fn paste_lines(
    src: &str,
    selections: &[(Range<usize>, bool)],
    value: &str,
) -> Result<FormatEdit> {
    const LIMIT: usize = 16 * 1024 * 1024;
    if value.is_empty() || value.contains('\0') || value.len() > LIMIT {
        return Err("Для вставки строк нужен текст до 16 МиБ без NUL".into());
    }
    let mut text = value.replace("\r\n", "\n").replace('\r', "\n");
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let mut targets = reorder_lines(src, selections, LineAction::SelectLines)?.selections;
    targets.sort_unstable_by_key(|(r, _)| r.start);
    if selections.iter().any(|(r, _)| !r.is_empty()) {
        return Err("Для вставки строк выше снимите выделение".into());
    }
    let distribute = text.lines().count() == targets.len();
    if !distribute && text.len().saturating_mul(targets.len()) > LIMIT {
        return Err("Суммарный размер вставки превышает 16 МиБ".into());
    }
    let mut lines = text.split_inclusive('\n');
    let start = targets[0].0.start;
    let mut cursor = start;
    let mut output = String::new();
    let mut shifts = Vec::with_capacity(targets.len());
    for (row, _) in targets {
        output.push_str(&src[cursor..row.start]);
        cursor = row.start;
        let part = if distribute {
            lines.next().ok_or("Недостаточно строк")?
        } else {
            &text
        };
        output.push_str(part);
        shifts.push((cursor, start + output.len() - cursor));
    }
    let mut mapped = selections.to_vec();
    for (range, _) in &mut mapped {
        let i = shifts.partition_point(|(at, _)| *at <= range.start);
        let at = range.start + shifts[i - 1].1;
        *range = at..at;
    }
    let edit = FormatEdit {
        range: start..cursor,
        text: output,
        selections: mapped,
    };
    if !edit.body_only(src) {
        return Err("Вставка затрагивает свойства заметки".into());
    }
    Ok(edit)
}

pub fn reorder_lines(
    src: &str,
    selections: &[(Range<usize>, bool)],
    action: LineAction,
) -> Result<FormatEdit> {
    use LineAction::*;
    let smart = matches!(action, Up | Down | Duplicate);
    let duplicate = matches!(action, Duplicate | RawDuplicate);
    let up = matches!(action, Up | RawUp);
    let starts: Vec<_> = std::iter::once(0)
        .chain(src.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    if matches!(
        action,
        SelectLines | DeleteLines | InsertAbove | InsertBelow | InsertRule
            | JoinLines | SortLinesAsc | SortLinesDesc | UniqueLines
    ) {
        return physical_lines(src, selections, &starts, action);
    }
    let count = starts.len() - usize::from(src.ends_with('\n'));
    let row_at = |pos: usize| starts.partition_point(|&i| i <= pos) - 1;
    let raw_line =
        |row: usize| &src[starts[row]..starts.get(row + 1).copied().unwrap_or(src.len())];
    let line = |row: usize| {
        let raw = raw_line(row);
        raw.strip_suffix("\r\n")
            .or_else(|| raw.strip_suffix('\n'))
            .unwrap_or(raw)
    };
    let mut selected = BTreeSet::new();
    for (r, _) in selections {
        src.get(r.clone()).ok_or("Недопустимое выделение")?;
        templates::check_body_position(src, r.start)?;
        let last = row_at(r.end.saturating_sub(usize::from(!r.is_empty())));
        if last >= count {
            return Err("Выберите строку перед концом документа".into());
        }
        selected.extend(row_at(r.start)..=last);
    }
    if selected.is_empty() {
        return Err("Нет выделенных строк".into());
    }
    let base = src.len() - properties::body(src).len();
    let mut items = if smart {
        structure(src, base, &starts, line)
            .ok_or("Не удалось определить границы списка")?
            .items
    } else {
        BTreeMap::new()
    };
    if smart && src.contains("%%") {
        let comments = crate::delimiters::comments(&references::mask_code(src), base);
        items.retain(|&row, item| {
            let at = item.marker_at(starts[row]);
            !comments
                .get(comments.partition_point(|r| r.end <= at))
                .is_some_and(|r| r.contains(&at))
        });
    }
    let mut siblings = BTreeMap::<usize, Vec<usize>>::new();
    for item in items.values() {
        siblings.entry(item.list).or_default().push(item.row);
    }
    let mut groups = Vec::<Group>::new();
    for row in selected {
        let item = items.get(&row);
        let list = item.map(|i| i.list);
        let end = item.map_or(row + 1, |i| i.last + 1);
        if let Some(prev) = groups.last_mut() {
            if row < prev.rows.end {
                continue;
            }
            if duplicate && prev.rows.end == row && prev.list != list {
                // A selection spanning a list and its separate anchor is a
                // single Markdown block. Duplicate its rows together.
                prev.rows.end = end;
                prev.list = None;
                continue;
            }
            if prev.list == list
                && (prev.rows.end == row
                    || list.is_some_and(|id| {
                        let peers = &siblings[&id];
                        let idx = peers.partition_point(|&n| n < row);
                        idx > 0 && peers[idx - 1] == *prev.roots.last().unwrap()
                    }))
            {
                prev.rows.end = end;
                prev.roots.push(row);
                continue;
            }
        }
        groups.push(Group {
            rows: row..end,
            list,
            roots: vec![row],
        });
    }
    let mut anchors = BTreeMap::new();
    if duplicate && src.contains('^') {
        let visible = references::mask_code(src);
        let comments = crate::delimiters::comments(&visible, base);
        for (row, masked) in visible.lines().enumerate() {
            if starts[row] < base {
                continue;
            }
            let Some(id) = references::block_id(masked) else {
                continue;
            };
            let raw = line(row);
            if references::block_id(raw) != Some(id) {
                continue;
            }
            let col = raw.trim_end().len() - id.len();
            let at = starts[row] + col;
            if comments
                .get(comments.partition_point(|r| r.end <= at))
                .is_some_and(|r| r.contains(&at))
            {
                continue;
            }
            anchors.insert(row, (col, id.to_owned(), raw.trim() == id));
        }
    }
    let mut gaps = BTreeSet::new();
    let mut copies = Vec::new();
    let boundary = "Нельзя переместить за границу списка или заметки";
    let overlap = "Блоки пересекаются. Выберите один уровень или используйте команды для строк";
    let mut order = Vec::with_capacity(count);
    let mut cursor = 0;
    let mut touched = BTreeSet::new();
    let mut first = count;
    for group in groups {
        let mut rows = group.rows;
        if let Some(id) = group.list {
            touched.insert(id);
        }
        if duplicate {
            // A standalone ^id binds to the preceding block. Cloning the
            // block between its body and its marker would retarget old links.
            let incomplete = "Выделите блок полностью вместе с отдельным идентификатором";
            if !anchors.is_empty() {
                let mut next = rows.end;
                while next < count && line(next).trim().is_empty() {
                    next += 1;
                }
                if let Some((_, id, true)) = anchors.get(&next) {
                    let target =
                        references::fragment_range(src, &format!("#{id}")).ok_or(incomplete)?;
                    if target.end == rows.end {
                        if target.start < rows.start {
                            return Err(incomplete.into());
                        }
                        rows.end = next + 1;
                    }
                }
                for (&row, (_, id, separate)) in anchors.range(rows.clone()) {
                    if *separate {
                        let target =
                            references::fragment_range(src, &format!("#{id}")).ok_or(incomplete)?;
                        if target.start < rows.start || target.end > row {
                            return Err(incomplete.into());
                        }
                    }
                }
            }
            if rows.start < cursor {
                return Err(overlap.into());
            }
            first = first.min(rows.start);
            order.extend(cursor..rows.end);
            for (&row, (col, id, separate)) in anchors.range(rows.clone()) {
                let dest = order.len() + row - rows.start;
                copies.push((dest, row, *col, id.clone()));
                if *separate || group.list.is_none() {
                    gaps.insert(order.len());
                }
            }
            order.extend(rows.clone());
            cursor = rows.end;
            continue;
        }
        let neighbor = if let Some(id) = group.list {
            let peers = &siblings[&id];
            let idx = peers.partition_point(|&i| i < rows.start);
            let dest = if up {
                idx.checked_sub(1).ok_or(boundary)?
            } else {
                idx + group.roots.len()
            };
            let other = &items[peers.get(dest).ok_or(boundary)?];
            other.row..other.last + 1
        } else if up {
            rows.start.checked_sub(1).ok_or(boundary)?..rows.start
        } else {
            rows.end..rows.end + 1
        };
        let (left, right) = if up {
            (neighbor, rows)
        } else {
            (rows, neighbor)
        };
        if left.start < cursor || left.end > right.start {
            return Err(overlap.into());
        }
        if starts[left.start] < base || right.end > count {
            return Err(boundary.into());
        }
        if group.list.is_some() && (left.end..right.start).any(|i| !line(i).trim().is_empty()) {
            return Err(overlap.into());
        }
        first = first.min(left.start);
        order.extend(cursor..left.start);
        order.extend(right.clone());
        order.extend(left.end..right.start);
        order.extend(left);
        cursor = right.end;
    }
    order.extend(cursor..count);
    if base == 0 && line(order[0]).trim_end() == "---" {
        return Err("Перемещение создаст границу свойств".into());
    }

    // On moves the numeric slots stay put. Duplication extends each
    // sequential run without changing intentional gaps or repeated ones.
    let mut numbers = BTreeMap::<usize, String>::new();
    let mut destinations = BTreeMap::<usize, Vec<(usize, usize)>>::new();
    for (dest, &row) in order.iter().enumerate() {
        if let Some(item) = items.get(&row).filter(|i| touched.contains(&i.list)) {
            destinations.entry(item.list).or_default().push((dest, row));
        }
    }
    for list in touched {
        let peers = &siblings[&list];
        if items[&peers[0]].number().is_none() {
            continue;
        }
        let mut slot = 0;
        let mut previous = None;
        let mut next = 0u32;
        let mut seen = BTreeSet::new();
        for &(dest, row) in &destinations[&list] {
            let item = &items[&row];
            let Some(n) = item.number() else { continue };
            let digits = if !duplicate {
                let original = &items[peers.get(slot).ok_or(overlap)?];
                slot += 1;
                original.marker[..original.marker.len() - 1].to_owned()
            } else {
                let repeat = !seen.insert(row);
                let idx = peers.partition_point(|&r| r < row);
                let ones = n == 1
                    && (idx > 0 && items[&peers[idx - 1]].number() == Some(1)
                        || peers
                            .get(idx + 1)
                            .is_some_and(|r| items[r].number() == Some(1)));
                if ones || (!repeat && previous != n.checked_sub(1)) {
                    next = n;
                }
                if !repeat {
                    previous = Some(n);
                }
                if next > 999_999_999 {
                    return Err("Слишком большой номер списка".into());
                }
                let result = item.digits(next);
                next += 1;
                result
            };
            if digits != item.marker[..item.marker.len() - 1] {
                numbers.insert(dest, digits);
            }
        }
    }

    // A wider marker changes the column where Markdown expects the body.
    // Carry nested content with it, including indented code under that item.
    let mut patches = BTreeMap::<usize, Vec<(Range<usize>, String)>>::new();
    if !copies.is_empty() {
        let digest = crate::hash(src.as_bytes());
        let mut ids = src
            .lines()
            .filter_map(references::block_id)
            .map(str::to_owned)
            .collect();
        for (dest, row, col, id) in copies {
            let value = crate::block_links::fresh_id(&digest, starts[row] + col, &mut ids);
            patches
                .entry(dest)
                .or_default()
                .push((col..col + id.len(), value));
        }
    }
    for (dest, digits) in numbers {
        let header = order[dest];
        let item = &items[&header];
        let at = item.marker_at(0);
        let old = item.marker.len() - 1;
        let delta = digits.len() as isize - old as isize;
        patches
            .entry(dest)
            .or_default()
            .push((at..at + old, digits));
        if delta == 0 || item.space.contains('\t') {
            continue;
        }
        for (i, &source) in order.iter().enumerate().skip(dest + 1) {
            if source <= header || source > item.last {
                break;
            }
            let raw = line(source);
            let Some(rest) = raw.strip_prefix(item.quote) else {
                continue;
            };
            if rest.trim().is_empty() {
                continue;
            }
            let indent = rest.bytes().take_while(|&b| b == b' ').count();
            let min = item.indent.len() + item.marker.len() + item.space.len();
            if indent < min {
                continue;
            }
            let column = item.quote.len() + indent;
            let (remove, add) = if delta > 0 {
                (0, delta as usize)
            } else {
                (delta.unsigned_abs().min(indent), 0)
            };
            patches
                .entry(i)
                .or_default()
                .push((column - remove..column, " ".repeat(add)));
        }
    }
    // Include both copies even when the last item is duplicated at EOF.
    let tail = (count - cursor).min(
        patches
            .last_key_value()
            .map_or(order.len(), |(&i, _)| order.len() - 1 - i),
    );
    let start = starts[first];
    let end = starts.get(count - tail).copied().unwrap_or(src.len());
    let mut positions = vec![None; count];
    let mut result = String::new();
    let newline = if src.contains("\r\n") { "\r\n" } else { "\n" };
    for (dest, &row) in order
        .iter()
        .enumerate()
        .take(order.len() - tail)
        .skip(first)
    {
        let raw = line(row);
        if gaps.contains(&dest) {
            result.push_str(newline);
        }
        let pos = start + result.len();
        let mut from = 0;
        if let Some(changes) = patches.get_mut(&dest) {
            changes.sort_by_key(|(r, _)| (r.start, r.end));
            for (r, value) in changes {
                result.push_str(raw.get(from..r.start).ok_or(overlap)?);
                result.push_str(value);
                from = r.end;
            }
        }
        result.push_str(&raw[from..]);
        if dest + 1 < order.len() || src.ends_with('\n') {
            let separator = if dest < count {
                &raw_line(dest)[line(dest).len()..]
            } else {
                ""
            };
            result.push_str(if separator.is_empty() {
                newline
            } else {
                separator
            });
        }
        positions[row] = Some((dest, pos, start + result.len()));
    }
    let map = |pos: usize, row: usize| -> Result<usize> {
        let (dest, base, after) = positions[row].ok_or(overlap)?;
        let column = pos - starts[row];
        if column > line(row).len() {
            return Ok(after);
        }
        let mut adjusted = column;
        if let Some(changes) = patches.get(&dest) {
            for (r, value) in changes {
                if column >= r.end {
                    adjusted = adjusted - r.len() + value.len();
                } else if column > r.start {
                    adjusted -= (column - r.start).saturating_sub(value.len());
                }
            }
        }
        Ok(base + adjusted)
    };
    let mut mapped = Vec::new();
    for (r, rev) in selections {
        let lo = map(r.start, row_at(r.start))?;
        let last = row_at(r.end.saturating_sub(usize::from(!r.is_empty())));
        let hi = map(r.end, last)?;
        if lo > hi || result.get(lo - start..hi - start).is_none() {
            return Err(overlap.into());
        }
        mapped.push((lo..hi, *rev));
    }
    Ok(FormatEdit {
        range: start..end,
        text: result,
        selections: mapped,
    })
}

// Physical lines never include list descendants implicitly. Keep the final
// empty editor row addressable and preserve the primary selection's order.
fn physical_lines(
    src: &str,
    selections: &[(Range<usize>, bool)],
    starts: &[usize],
    action: LineAction,
) -> Result<FormatEdit> {
    use LineAction::*;
    let base = src.len() - properties::body(src).len();
    let row_at = |offset| starts.partition_point(|&s| s <= offset) - 1;
    let after = |row: usize| starts.get(row + 1).copied().unwrap_or(src.len());
    let content_end = |row: usize| {
        let end = after(row);
        let raw = &src[starts[row]..end];
        end - if raw.ends_with("\r\n") {
            2
        } else {
            usize::from(raw.ends_with('\n'))
        }
    };
    let mut groups = Vec::new();
    for (index, (range, reversed)) in selections.iter().enumerate() {
        src.get(range.clone()).ok_or("Недопустимое выделение")?;
        let first = row_at(range.start);
        let mut last = row_at(range.end - usize::from(!range.is_empty()));
        if matches!(action, JoinLines | SortLinesAsc | SortLinesDesc | UniqueLines) {
            let count = starts.len() - usize::from(src.ends_with('\n'));
            if first == last && action == JoinLines {
                last += 1;
            }
            if last >= count {
                return Err("Выберите строки до конца текста".into());
            }
        }
        groups.push((first, last, index, *reversed));
    }
    groups.sort_unstable();
    let mut blocks: Vec<(usize, usize, usize, bool)> = Vec::new();
    for (first, last, index, reversed) in groups {
        if let Some(prev) = blocks.last_mut()
            && first <= prev.1 + usize::from(action == DeleteLines)
        {
            prev.1 = prev.1.max(last);
            if index < prev.2 {
                prev.2 = index;
                prev.3 = reversed;
            }
        } else {
            blocks.push((first, last, index, reversed));
        }
    }
    let &(first, _, _, _) = blocks.first().ok_or("Нет выбранных строк")?;
    templates::check_body_position(src, starts[first])?;
    if starts[first] < base
        || (base == 0 && src.lines().next().is_some_and(|s| s.trim_end() == "---"))
    {
        return Err("Проверьте границы свойств заметки".into());
    }
    if matches!(action, JoinLines | SortLinesAsc | SortLinesDesc | UniqueLines) {
        return transform::apply(src, starts, &blocks, selections, action);
    }
    let mut mapped = Vec::new();
    let mut rules = Vec::new();
    let mut start = None;
    let mut cursor = 0;
    let mut text = String::new();
    for (first, last, index, reversed) in blocks {
        if action == SelectLines {
            mapped.push((index, (starts[first]..after(last), reversed)));
            continue;
        }
        let (lo, hi, insert) = if action == DeleteLines {
            let mut lo = starts[first];
            // Deleting an unterminated last line consumes the preceding EOL,
            // except the mandatory separator after the YAML closing marker.
            if last + 1 == starts.len() && lo > base {
                lo = content_end(first - 1);
            }
            (lo, after(last), "")
        } else {
            let row = if action == InsertAbove { first } else { last };
            let at = if action == InsertAbove {
                starts[row]
            } else {
                content_end(row)
            };
            let local = if row + 1 == starts.len() {
                row.saturating_sub(1)
            } else {
                row
            };
            let eol = if src[starts[local]..after(local)].ends_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            // Asterisks cannot open front matter or turn preceding prose into
            // a setext heading. Reuse an empty row without deleting any text.
            let insert = match (action, at == starts[row], eol) {
                (InsertRule, true, "\r\n") => "***\r\n",
                (InsertRule, true, _) => "***\n",
                (InsertRule, false, "\r\n") => "\r\n***\r\n",
                (InsertRule, false, _) => "\n***\n",
                _ => eol,
            };
            (at, at, insert)
        };
        if start.is_some() {
            text.push_str(&src[cursor..lo]);
        }
        let begin = *start.get_or_insert(lo);
        let caret = begin
            + text.len()
            + if matches!(action, InsertBelow | InsertRule) {
                insert.len()
            } else {
                0
            };
        if action == InsertRule {
            let at = begin + text.len() + insert.len() - insert.trim_start_matches(['\r', '\n']).len();
            rules.push((lo - base, at - base));
        }
        mapped.push((index, (caret..caret, false)));
        text.push_str(insert);
        cursor = hi;
    }
    if let Some(begin) = start && !rules.is_empty() {
        validate_rules(&src[base..], begin - base..cursor - base, &text, &rules)?;
    }
    if action == DeleteLines
        && start == Some(0)
        && text
            .lines()
            .next()
            .or_else(|| src[cursor..].lines().next())
            .is_some_and(|line| line.trim_end() == "---")
    {
        return Err("Удаление создаст границу свойств".into());
    }
    mapped.sort_unstable_by_key(|(index, _)| *index);
    Ok(FormatEdit {
        range: start.unwrap_or(0)..cursor,
        text,
        selections: mapped.into_iter().map(|(_, selection)| selection).collect(),
    })
}

/// Check the whole batch before the editor applies a single undoable change.
/// Entries are sorted pairs of original insertion point and final marker.
fn validate_rules(
    body: &str,
    replace: Range<usize>,
    replacement: &str,
    rules: &[(usize, usize)],
) -> Result<()> {
    let options = Options::ENABLE_TABLES | Options::ENABLE_MATH | Options::ENABLE_FOOTNOTES;
    for (event, span) in Parser::new_ext(body, options).into_offset_iter() {
        if matches!(event, Event::Start(Tag::Table(_) | Tag::CodeBlock(_)) | Event::DisplayMath(_)) {
            let end = span.start + body[span.clone()].trim_end_matches(['\r', '\n']).len();
            let index = rules.partition_point(|&(old, _)| old < span.start);
            if rules.get(index).is_some_and(|&(old, _)| old < end) {
                return Err("Вставьте черту за пределами таблицы, блока кода или формулы".into());
            }
        }
    }
    let mut next = String::with_capacity(body.len() - replace.len() + replacement.len());
    next.push_str(&body[..replace.start]);
    next.push_str(replacement);
    next.push_str(&body[replace.end..]);
    let mut actual = Parser::new_ext(&next, options).into_offset_iter()
        .filter_map(|(event, span)| matches!(event, Event::Rule).then_some(span.start))
        .peekable();
    for &(_, marker) in rules {
        while actual.next_if(|&offset| offset < marker).is_some() {}
        if actual.next() != Some(marker) {
            return Err("В этой позиции Markdown не распознаёт горизонтальную черту".into());
        }
    }
    Ok(())
}
