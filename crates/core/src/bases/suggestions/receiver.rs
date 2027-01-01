//! Syntactic hints for the receiver before the cursor. Never evaluate a
//! formula, compile its patterns or access a vault while editing.
use super::{super::expr::string, Parser, callback_frame};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Receiver {
    Text,
    Number,
    Date,
    Duration,
    List,
    File,
    Properties,
    Link,
    Address,
    Pattern,
    Scalar,
    Unknown,
}

// Keep each homogeneous list layer without allocating a type tree. A mixed
// branch retains only the list layers that every alternative shares.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Shape {
    leaf: Receiver,
    lists: usize,
}

#[derive(Clone, Copy)]
struct Frame {
    item: Shape,
    acc: Option<Shape>,
}

use Receiver::*;

fn atomic(leaf: Receiver) -> Shape {
    Shape { leaf, lists: 0 }
}

impl Shape {
    fn kind(self) -> Receiver {
        if self.lists == 0 { self.leaf } else { List }
    }

    fn wrapped(self) -> Self {
        Self {
            lists: self.lists + 1,
            ..self
        }
    }

    fn element(self) -> Self {
        if self.lists == 0 {
            return atomic(Unknown);
        }
        Self {
            lists: self.lists - 1,
            ..self
        }
    }

    fn common(self, other: Self) -> Self {
        if self == other {
            self
        } else {
            Self {
                leaf: Unknown,
                lists: self.lists.min(other.lists),
            }
        }
    }
}

fn field(owner: Receiver, key: &str) -> Shape {
    match (owner, key) {
        (File, "ctime" | "mtime") => atomic(Date),
        (File, "size") | (Text | Address | List, "length") => atomic(Number),
        (File, "name" | "basename" | "folder" | "path" | "ext")
        | (Link | Address, "path" | "display" | "fragment") => atomic(Text),
        (File, "properties") => atomic(Properties),
        (File, "tags") => atomic(Text).wrapped(),
        (File, "links" | "backlinks") => atomic(Address).wrapped(),
        (Date, "year" | "month" | "day" | "hour" | "minute" | "second" | "millisecond") => {
            atomic(Number)
        }
        _ => atomic(Unknown),
    }
}

// Split a complete call or literal only at top-level commas.
fn arguments<'a>(tokens: &'a [&'a str]) -> Vec<&'a [&'a str]> {
    let mut depth = 0usize;
    tokens
        .split(|token| match *token {
            "(" | "[" => {
                depth += 1;
                false
            }
            ")" | "]" => {
                depth = depth.saturating_sub(1);
                false
            }
            "," => depth == 0,
            _ => false,
        })
        .collect()
}

fn opening(tokens: &[&str]) -> Option<usize> {
    let mut depth = 0usize;
    for (i, &token) in tokens.iter().enumerate().rev() {
        match token {
            ")" | "]" => depth += 1,
            "(" | "[" => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

fn namespace(tokens: &[&str]) -> bool {
    matches!(tokens, [prefix @ .., "formula"] if prefix.last() != Some(&"."))
}

#[derive(Default)]
pub(super) struct Inference<'a> {
    catalog: Option<&'a super::super::FormulaCatalog>,
    allowed: Option<&'a dyn Fn(&str) -> bool>,
    cache: std::collections::BTreeMap<String, Shape>,
    bytes: usize,
}

impl<'a> Inference<'a> {
    pub(super) fn new(
        catalog: Option<&'a super::super::FormulaCatalog>,
        allowed: &'a dyn Fn(&str) -> bool,
    ) -> Self {
        Self {
            catalog,
            allowed: Some(allowed),
            ..Default::default()
        }
    }

    pub(super) fn kind(&mut self, tokens: &[&str]) -> Receiver {
        self.infer(tokens, None, 0).kind()
    }

    pub(super) fn pattern_literal(&self, tokens: &[&str]) -> Option<&'a str> {
        fn reference(tokens: &[&str]) -> Option<String> {
            match tokens {
                ["formula", ".", key] => Some((*key).to_owned()),
                ["formula", "[", literal, "]"] => string(literal).ok(),
                _ => None,
            }
        }
        let catalog = self.catalog?;
        let mut key = reference(tokens)?;
        let mut remaining = 32768usize;
        for _ in 0..32 {
            let info = catalog.entries.get(&key)?;
            if info.has_issue() || self.allowed.is_some_and(|ok| !ok(&key)) {
                return None;
            }
            remaining = remaining.checked_sub(info.expression.len())?;
            let tokens = Parser::tokens(&info.expression).ok()?;
            let mut body = tokens.as_slice();
            while let ["(", inner @ .., ")"] = body {
                body = inner;
            }
            if let [literal] = body
                && literal.starts_with('/')
            {
                return Some(*literal);
            }
            key = reference(body)?;
        }
        None
    }

    fn named(&mut self, key: &str, depth: usize) -> Shape {
        if let Some(&known) = self.cache.get(key) {
            return known;
        }
        let Some(info) = self.catalog.and_then(|catalog| catalog.entries.get(key)) else {
            return atomic(Unknown);
        };
        if depth >= 32
            || info.has_issue()
            || self.allowed.is_some_and(|ok| !ok(key))
            || self.bytes + info.expression.len() > 32768
            || self.cache.len() >= 128
        {
            return atomic(Unknown);
        }
        self.bytes += info.expression.len();
        // Install a sentinel before descending. Definitions have their own
        // scope and never inherit value, index or acc from the caller.
        self.cache.insert(key.to_owned(), atomic(Unknown));
        let Ok(tokens) = Parser::tokens(&info.expression) else {
            return atomic(Unknown);
        };
        let shape = self.whole(&tokens, None, depth);
        self.cache.insert(key.to_owned(), shape);
        shape
    }

    // For an entire expression do not mistake the final operand of a binary
    // operator for its result. At the cursor only the final operand matters.
    fn whole(&mut self, tokens: &[&str], value: Option<Frame>, depth: usize) -> Shape {
        if depth >= 32 {
            return atomic(Unknown);
        }
        // Split at the final operator of lowest precedence. A minus at the
        // beginning or after another operator belongs to its right operand.
        use super::super::expr::precedence;
        let mut level = 0usize;
        let mut split = None;
        let mut lowest = u8::MAX;
        for (i, &token) in tokens.iter().enumerate() {
            match token {
                "(" | "[" => level += 1,
                ")" | "]" => level = level.saturating_sub(1),
                _ if level == 0 => {
                    let Some(rank) = precedence(token) else {
                        continue;
                    };
                    if token == "-"
                        && (i == 0 || tokens[i - 1] == "!" || precedence(tokens[i - 1]).is_some())
                    {
                        continue;
                    }
                    if rank <= lowest {
                        lowest = rank;
                        split = Some(i);
                    }
                }
                _ => {}
            }
        }
        if let Some(i) = split {
            let left = self.whole(&tokens[..i], value, depth + 1).kind();
            let right = self.whole(&tokens[i + 1..], value, depth + 1).kind();
            return atomic(match (left, tokens[i], right) {
                (Number, "+" | "-" | "*" | "/" | "%", Number) => Number,
                (Text, "+", Text) => Text,
                (Date, "+" | "-", Duration | Text) => Date,
                (Date, "-", Date)
                | (Duration, "+" | "-", Duration)
                | (Duration, "*" | "/", Number)
                | (Number, "*", Duration) => Duration,
                (_, "==" | "!=" | "<" | ">" | "<=" | ">=" | "&&" | "||", _) => Scalar,
                _ => Unknown,
            });
        }
        if let Some(rest) = tokens.strip_prefix(&["-"]) {
            return atomic(match self.whole(rest, value, depth + 1).kind() {
                kind @ (Number | Duration) => kind,
                _ => Unknown,
            });
        }
        if tokens.first() == Some(&"!") {
            return atomic(Scalar);
        }
        self.infer(tokens, value, depth)
    }

    fn infer(&mut self, tokens: &[&str], value: Option<Frame>, depth: usize) -> Shape {
        if depth >= 32 {
            return atomic(Unknown);
        }
        let depth = depth + 1;
        let Some((&last, head)) = tokens.split_last() else {
            return atomic(Unknown);
        };
        if last.starts_with(['"', '\'']) {
            return atomic(Text);
        }
        if last.starts_with('/') && last.len() > 1 {
            return atomic(Pattern);
        }
        if last.starts_with(|c: char| c.is_ascii_digit()) {
            return atomic(Number);
        }
        if let Some(owner) = head.strip_suffix(&["."]) {
            if namespace(owner) {
                return self.named(last, depth);
            }
            if owner.last() == Some(&"this") && last == "file" {
                return atomic(File);
            }
            return field(self.infer(owner, value, depth).kind(), last);
        }
        match last {
            "file" => return atomic(File),
            "true" | "false" => return atomic(Scalar),
            "index" if value.is_some() || callback_frame(head).is_some() => return atomic(Number),
            "acc" => {
                return value
                    .and_then(|frame| frame.acc)
                    .unwrap_or_else(|| atomic(Unknown));
            }
            "value" => {
                if let Some(frame) = value {
                    return frame.item;
                }
                if let Some((at, _)) = callback_frame(head) {
                    return self.infer(&head[..at], None, depth).element();
                }
                return atomic(Unknown);
            }
            ")" | "]" => {}
            _ => return atomic(Unknown),
        }
        let Some(i) = opening(tokens) else {
            return atomic(Unknown);
        };
        let args = &head[i + 1..];
        let before = &head[..i];
        if last == "]" {
            if before.last().is_none_or(|t| {
                matches!(
                    *t,
                    "(" | "["
                        | ","
                        | "+"
                        | "-"
                        | "*"
                        | "/"
                        | "%"
                        | "!"
                        | "=="
                        | "!="
                        | "<"
                        | ">"
                        | "<="
                        | ">="
                        | "&&"
                        | "||"
                )
            }) {
                return arguments(args)
                    .into_iter()
                    .map(|arg| self.whole(arg, value, depth))
                    .reduce(Shape::common)
                    .unwrap_or_else(|| atomic(Unknown))
                    .wrapped();
            }
            if namespace(before)
                && let [literal] = args
                && let Ok(key) = string(literal)
            {
                return self.named(&key, depth);
            }
            let owner = self.infer(before, value, depth);
            if owner.kind() == List {
                return owner.element();
            }
            if owner.kind() == Text {
                return atomic(Text);
            }
            if let [key] = args
                && let Ok(key) = string(key)
            {
                return field(owner.kind(), &key);
            }
            return atomic(Unknown);
        }
        let Some((&name, prefix)) = before.split_last() else {
            return self.whole(args, value, depth);
        };
        let owner = prefix.strip_suffix(&["."]);
        match name {
            "if" => {
                if let [_, yes, no] = arguments(args).as_slice() {
                    let a = self.whole(yes, value, depth);
                    let b = self.whole(no, value, depth);
                    return a.common(b);
                }
                atomic(Unknown)
            }
            "link" if owner.is_none() => {
                let parts = arguments(args);
                let target = parts.first().copied().unwrap_or_default();
                if let [literal] = target
                    && let Ok(raw) = string(literal)
                {
                    return atomic(if crate::web::address(&raw).is_ok() {
                        Text
                    } else {
                        Link
                    });
                }
                match self.whole(target, value, depth).kind() {
                    File | Link | Address => atomic(Link),
                    _ => atomic(Unknown),
                }
            }
            "asLink" => atomic(Link),
            "file" | "asFile" => atomic(File),
            "today" | "now" | "date" => atomic(Date),
            "duration" => atomic(Duration),
            "number" | "random" | "abs" | "ceil" | "floor" | "round" | "sum" | "mean"
            | "median" | "stddev" => atomic(Number),
            "keys" | "split" => atomic(Text).wrapped(),
            "values" => atomic(Unknown).wrapped(),
            "flat" => {
                // Evaluation flattens exactly one layer, retaining scalar elements.
                let input = self.infer(owner.unwrap_or_default(), value, depth);
                if input.lists > 1 {
                    input.element()
                } else if input.lists == 1 {
                    input
                } else {
                    atomic(Unknown).wrapped()
                }
            }
            "list" => {
                let a = self.whole(args, value, depth);
                if a.kind() == List { a } else { a.wrapped() }
            }
            "map" => {
                let element = self
                    .infer(owner.unwrap_or_default(), value, depth)
                    .element();
                self.whole(
                    args,
                    Some(Frame {
                        item: element,
                        acc: None,
                    }),
                    depth,
                )
                .wrapped()
            }
            "reduce" => {
                let parts = arguments(args);
                let [step, seed] = parts.as_slice() else {
                    return atomic(Unknown);
                };
                let initial = self.whole(seed, value, depth);
                let item = self
                    .infer(owner.unwrap_or_default(), value, depth)
                    .element();
                let frame = Frame {
                    item,
                    acc: Some(initial),
                };
                // Empty inputs return the seed. A step that can change its type
                // must not hide valid methods for either possible result.
                initial.common(self.whole(step, Some(frame), depth))
            }
            "filter" | "sort" | "unique" => self
                .infer(owner.unwrap_or_default(), value, depth)
                .element()
                .wrapped(),
            "min" | "max" => match owner {
                None => atomic(Number),
                Some(tokens) => match self.infer(tokens, value, depth).element().kind() {
                    kind @ (Date | Number | Duration) => atomic(kind),
                    _ => atomic(Unknown),
                },
            },
            "reverse" | "slice" => self.infer(owner.unwrap_or_default(), value, depth),
            "escapeHTML" | "time" | "format" | "relative" | "toString" | "trim" | "replace"
            | "repeat" | "join" | "title" | "lower" | "upper" | "toFixed" => atomic(Text),
            "contains" | "containsAll" | "containsAny" | "startsWith" | "endsWith" | "isEmpty"
            | "isType" | "isTruthy" | "matches" | "linksTo" | "hasProperty" | "hasTag"
            | "hasLink" | "inFolder" => atomic(Scalar),
            _ if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') => {
                self.whole(args, value, depth)
            }
            _ => atomic(Unknown),
        }
    }

    // The seed follows the caret in reduce(acc.<caret>, seed). A comma in a
    // nested call, literal or pattern does not delimit the two arguments.
    fn accumulator(&mut self, args: &[&str], outer: Option<Frame>) -> Option<Shape> {
        let mut level = 0usize;
        let end = args
            .iter()
            .position(|&token| match token {
                "(" | "[" => {
                    level += 1;
                    false
                }
                ")" | "]" if level == 0 => true,
                ")" | "]" => {
                    level -= 1;
                    false
                }
                _ => false,
            })
            .unwrap_or(args.len());
        let parts = arguments(&args[..end]);
        let [_, seed] = parts.as_slice() else {
            return None;
        };
        Some(self.whole(seed, outer, 0))
    }

    pub(super) fn at_cursor(&mut self, tokens: &[&str], source: &str) -> Receiver {
        if tokens.contains(&"acc")
            && let Some((at, true)) = callback_frame(tokens)
            && let Ok(all) = Parser::tokens(source)
            && all.starts_with(tokens)
        {
            // Seeds can themselves refer to the enclosing value or acc. Walk
            // open callbacks from outside in, just as the evaluator does.
            let mut frames = vec![(at, true)];
            let mut before = &tokens[..at];
            while let Some((pos, reduce)) = callback_frame(before) {
                frames.push((pos, reduce));
                before = &before[..pos];
            }
            let mut outer = None;
            let mut start = 0;
            for (pos, reduce) in frames.into_iter().rev() {
                let item = self.infer(&tokens[start..pos], outer, 0).element();
                start = pos + 3;
                let acc = if reduce {
                    self.accumulator(&all[start..], outer)
                } else {
                    None
                };
                outer = Some(Frame { item, acc });
            }
            return self.infer(&tokens[start..], outer, 0).kind();
        }
        self.infer(tokens, None, 0).kind()
    }
}

#[cfg(test)]
mod temporal_hints {
    use super::*;

    #[test]
    fn arithmetic_result_controls_method_hints() {
        for (source, expected) in [
            ("(today() + '1d' - now())", Duration),
            ("(today() + duration('1d') * -2)", Date),
            ("((now() - today()) / 2)", Duration),
            ("(today() + '1d' > now())", Scalar),
            ("[today() - now()].map(value * 2)[0]", Duration),
            ("(duration('1M') - duration('1d'))", Duration),
            ("(2 * duration('1d'))", Duration),
            ("(2 / duration('1d'))", Unknown),
        ] {
            let tokens = Parser::tokens(source).unwrap();
            assert!(Inference::default().kind(&tokens) == expected, "{source}");
        }
    }
}
