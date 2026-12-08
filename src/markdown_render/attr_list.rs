//! Python-Markdown's attr_list extension: `{: .cls #id key=value }` on the last line of a
//! block, at the end of a heading, term or table cell, or right after an inline element.

use pulldown_cmark::{html as cmark_html, Alignment, CowStr, Event, Tag, TagEnd};
use regex::Regex;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

/// attr_list.py's `BASE_RE`.
const BASE: &str = r"\{:?[ ]*([^}\n ][^\n]*)\}";

static HEADER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"[ ]+{BASE}[ ]*$")).ok());
static BLOCK_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(&format!(r"\n[ ]*{BASE}[ ]*$")).ok());
static INLINE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(&format!(r"^{BASE}")).ok());

/// attr_list.py's `_scanner`, one token at a time (leftmost alternative wins, as in Python).
static TOKEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r#"^(?:([^ =}]+)="(.*?)"|([^ =}]+)='(.*?)'|([^ =}]+)=([^ =}]+)|([^ =}]+)| )"#).ok()
});

/// attr_list.py's `NAME_RE`: what is not an XML name character becomes `_`.
static NAME_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"[^A-Z_a-z\x{c0}-\x{d6}\x{d8}-\x{f6}\x{f8}-\x{2ff}\x{370}-\x{37d}\x{37f}-\x{1fff}\x{200c}-\x{200d}\x{2070}-\x{218f}\x{2c00}-\x{2fef}\x{3001}-\x{d7ff}\x{f900}-\x{fdcf}\x{fdf0}-\x{fffd}:\-.0-9\x{b7}\x{300}-\x{36f}\x{203f}-\x{2040}]+",
    )
    .ok()
});

/// Attributes of a tag Python-Markdown's serializer writes in sorted order; values are
/// already escaped, `None` is a bare attribute.
type Attrs = BTreeMap<String, Option<String>>;

/// serializers.py's `BOOLEAN_ATTRIBUTES['xhtml']` (Python-Markdown's default output format).
const BOOLEAN: &[&str] = &[
    "checked", "compact", "declare", "defer", "disabled", "ismap", "multiple", "noresize",
    "noshade", "nowrap", "readonly", "selected",
];

/// One parsed `{…}` entry: `(".", class)`, `("id", id)`, `(key, value)` or `(key, None)`.
type Entry = (String, Option<String>);

/// `get_attrs_and_remainder`: the entries, and what is left from the first `}` on.
fn parse(s: &str) -> (Vec<Entry>, &str) {
    let mut entries = Vec::new();
    let mut rest = s;
    while let Some(caps) = TOKEN.as_ref().and_then(|re| re.captures(rest)) {
        let Some(whole) = caps.get(0).filter(|m| !m.is_empty()) else {
            break;
        };
        let group = |n| caps.get(n).map(|m| m.as_str().to_string());
        let entry = match (group(1), group(3), group(5), group(7)) {
            (Some(k), ..) => Some((k, group(2))),
            (_, Some(k), ..) => Some((k, group(4))),
            (_, _, Some(k), _) => Some((k, group(6))),
            (.., Some(word)) => Some(match (word.strip_prefix('.'), word.strip_prefix('#')) {
                (Some(class), _) => (".".to_string(), Some(class.to_string())),
                (_, Some(id)) => ("id".to_string(), Some(id.to_string())),
                _ => (word, None),
            }),
            _ => None,
        };
        entries.extend(entry);
        rest = rest.get(whole.end()..).unwrap_or("");
    }
    let remainder = rest.find('}').and_then(|i| rest.get(i..)).unwrap_or("");
    (entries, remainder)
}

fn sanitize_name(name: &str) -> String {
    NAME_RE
        .as_ref()
        .map(|re| re.replace_all(name, "_").into_owned())
        .unwrap_or_default()
}

/// serializers.py's `_escape_attrib_html`: `&` is kept when it starts an entity.
fn escape_attr(value: &str) -> String {
    static ENTITY: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(?i)^&(?:#[0-9]+|#x[0-9a-f]+|[0-9a-z]+);").ok());
    let mut out = String::with_capacity(value.len());
    for (i, c) in value.char_indices() {
        match c {
            '&' if ENTITY
                .as_ref()
                .is_some_and(|re| re.is_match(value.get(i..).unwrap_or(""))) =>
            {
                out.push('&')
            }
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}

/// `assign_attrs`: classes are appended, anything else is set.
fn assign(attrs: &mut Attrs, entries: Vec<Entry>) {
    for (key, value) in entries {
        match value {
            Some(v) if key == "." => {
                let v = escape_attr(&v);
                match attrs.get_mut("class") {
                    Some(Some(old)) if !old.is_empty() => {
                        old.push(' ');
                        old.push_str(&v);
                    }
                    _ => {
                        attrs.insert("class".into(), Some(v));
                    }
                }
            }
            Some(v) => {
                attrs.insert(sanitize_name(&key), Some(escape_attr(&v)));
            }
            None => {
                let name = sanitize_name(&key);
                // A boolean attribute is set to its own name; any other stays bare.
                let value = BOOLEAN
                    .contains(&name.to_lowercase().as_str())
                    .then(|| escape_attr(&name));
                attrs.insert(name, value);
            }
        }
    }
}

/// The start tag `<name a="…" b>` with its attributes in Python's sorted order.
pub(super) fn start_tag(name: &str, attrs: &Attrs, close: &str) -> String {
    let mut out = format!("<{name}");
    for (key, value) in attrs {
        out.push(' ');
        out.push_str(key);
        if let Some(value) = value {
            out.push_str("=\"");
            out.push_str(value);
            out.push('"');
        }
    }
    out.push_str(close);
    out
}

/// A heading's attributes: those `apply` left in its tag, and its final id.
pub(super) fn heading_attrs(
    id: &str,
    classes: Vec<CowStr<'_>>,
    attrs: Vec<(CowStr<'_>, Option<CowStr<'_>>)>,
) -> Attrs {
    let entries = classes
        .into_iter()
        .map(|c| (".".to_string(), Some(c.to_string())))
        .chain(
            attrs
                .into_iter()
                .map(|(k, v)| (k.to_string(), v.map(|v| v.to_string()))),
        )
        .chain([("id".to_string(), Some(id.to_string()))])
        .collect();
    let mut out = Attrs::new();
    assign(&mut out, entries);
    out
}

/// The attributes of a start tag pulldown-cmark wrote (` key="escaped value"` pairs).
fn rendered_attrs(tag: &str) -> Attrs {
    static PAIR: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r#" ([A-Za-z-]+)="([^"]*)""#).ok());
    PAIR.as_ref()
        .map(|re| {
            re.captures_iter(tag)
                .map(|c| (c[1].to_string(), Some(c[2].to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn render(events: &[Event<'_>]) -> String {
    let mut out = String::new();
    cmark_html::push_html(&mut out, events.iter().cloned());
    out
}

/// Where a table cell stands, for its `<th>`/`<td>` and alignment.
#[derive(Default)]
struct Table {
    alignments: Vec<Alignment>,
    in_head: bool,
    cell: usize,
}

/// Applies attribute lists to `events` in place and returns the ids they set, which
/// generated heading ids must not take (toc.py collects every `id` in the tree).
/// Headings keep their `Tag::Heading` with the attributes in it; other start tags become HTML.
pub(super) fn apply(events: &mut [Event<'_>]) -> HashSet<String> {
    let mut ids = HashSet::new();
    // Start index of each open tag, and whether an item's own text was already looked at.
    let mut open: Vec<(usize, bool)> = Vec::new();
    let mut table = Table::default();
    for i in 0..events.len() {
        let Some(event) = events.get(i) else { break };
        match event {
            Event::Start(tag) => {
                match tag {
                    Tag::Table(alignments) => table.alignments = alignments.clone(),
                    Tag::TableHead => (table.in_head, table.cell) = (true, 0),
                    Tag::TableRow => table.cell = 0,
                    // attr_list.py walks the tree parent first, so a heading's list is taken
                    // before an inline list inside it reads the same tail (`*d*{.y} e {.z}`).
                    Tag::Heading { .. } | Tag::DefinitionListTitle | Tag::TableCell => {
                        if let Some(end) = matching_end(events, i) {
                            ids.extend(block(events, i, end, HEADER_RE.as_ref(), &table));
                        }
                    }
                    Tag::List(_) => {
                        // An item's text ends where its nested list starts.
                        if let Some((s, checked)) = open.last_mut() {
                            if !*checked && matches!(events.get(*s), Some(Event::Start(Tag::Item)))
                            {
                                *checked = true;
                                let s = *s;
                                ids.extend(block(events, s, i, BLOCK_RE.as_ref(), &table));
                            }
                        }
                    }
                    _ => {}
                }
                open.push((i, false));
            }
            Event::End(end) => {
                let end = *end;
                let Some((s, checked)) = open.pop() else {
                    continue;
                };
                match end {
                    TagEnd::Paragraph | TagEnd::DefinitionListDefinition => {
                        ids.extend(block(events, s, i, BLOCK_RE.as_ref(), &table));
                    }
                    TagEnd::Item if !checked => {
                        ids.extend(block(events, s, i, BLOCK_RE.as_ref(), &table));
                    }
                    TagEnd::Emphasis | TagEnd::Strong | TagEnd::Link | TagEnd::Image => {
                        ids.extend(inline(events, s, i));
                    }
                    _ => {}
                }
                match end {
                    TagEnd::TableHead => table.in_head = false,
                    TagEnd::TableCell => table.cell = table.cell.saturating_add(1),
                    _ => {}
                }
            }
            Event::Code(_) => ids.extend(inline(events, i, i)),
            _ => {}
        }
    }
    ids
}

/// The index of the end event closing the tag that starts at `start`.
fn matching_end(events: &[Event<'_>], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, event) in events.iter().enumerate().skip(start) {
        match event {
            Event::Start(_) => depth += 1,
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The block from `start` to `end` (exclusive) takes an attribute list at the end of its text.
fn block(
    events: &mut [Event<'_>],
    start: usize,
    end: usize,
    re: Option<&Regex>,
    table: &Table,
) -> Option<String> {
    let re = re?;
    // Python looks at the text after the block's last child (or all of it); raw inline HTML
    // is part of it there, as a placeholder.
    let mut run = end;
    while run > start + 1
        && matches!(
            events.get(run - 1),
            Some(Event::Text(_) | Event::SoftBreak | Event::InlineHtml(_))
        )
    {
        run -= 1;
    }
    let pieces: Vec<&str> = events
        .get(run..end)?
        .iter()
        .map(|e| match e {
            Event::Text(t) | Event::InlineHtml(t) => t.as_ref(),
            _ => {
                "
"
            }
        })
        .collect();
    let text = pieces.concat();
    if !text.contains('{') {
        return None;
    }
    let caps = re.captures(&text)?;
    let (entries, remainder) = parse(caps.get(1)?.as_str());
    if !remainder.is_empty() {
        return None;
    }
    // The event the match starts in keeps what comes before it; the rest are emptied.
    let cut = caps.get(0)?.start();
    let mut offset = 0;
    let mut first = None;
    for (n, piece) in pieces.iter().enumerate() {
        if cut < offset + piece.len() {
            first = Some((run + n, cut - offset));
            break;
        }
        offset += piece.len();
    }
    let (first, local) = first?;
    let heading = matches!(events.get(start), Some(Event::Start(Tag::Heading { .. })));
    let kept = match events.get(first)? {
        Event::Text(t) => {
            let kept = t.get(..local)?;
            if heading {
                kept.trim_end_matches('#').trim_end()
            } else {
                kept
            }
            .to_string()
        }
        // A match from inside raw HTML is not one.
        _ if local > 0 => return None,
        _ => String::new(),
    };
    for (n, slot) in events.get_mut(first..end)?.iter_mut().enumerate() {
        *slot = Event::Text(if n == 0 {
            kept.clone().into()
        } else {
            "".into()
        });
    }

    let id = entries
        .iter()
        .rev()
        .find(|(k, _)| k == "id")
        .and_then(|(_, v)| v.clone());
    let slot = events.get_mut(start)?;
    let name = match slot {
        Event::Start(Tag::Heading {
            id: hid,
            classes,
            attrs,
            ..
        }) => {
            // Kept raw in the tag; render_markdown escapes them when it writes the heading.
            // `class=` replaces the classes before it and later `.x` append, as assign does:
            // the class goes in `classes`, which heading_attrs assigns before `attrs`.
            for (key, value) in entries {
                let key = if key == "." { key } else { sanitize_name(&key) };
                match (key.as_str(), value) {
                    (".", Some(v)) => {
                        attrs.retain(|(k, _)| k.as_ref() != "class");
                        classes.push(v.into());
                    }
                    ("id", Some(v)) => *hid = Some(v.into()),
                    ("class", Some(v)) => {
                        attrs.retain(|(k, _)| k.as_ref() != "class");
                        classes.clear();
                        classes.push(v.into());
                    }
                    (_, value) => {
                        if key == "class" {
                            classes.clear();
                        }
                        attrs.retain(|(k, _)| k.as_ref() != key);
                        attrs.push((key.into(), value.map(CowStr::from)));
                    }
                }
            }
            return id;
        }
        Event::Start(Tag::Paragraph) => "p",
        Event::Start(Tag::Item) => "li",
        Event::Start(Tag::DefinitionListTitle) => "dt",
        Event::Start(Tag::DefinitionListDefinition) => "dd",
        Event::Start(Tag::TableCell) if table.in_head => "th",
        Event::Start(Tag::TableCell) => "td",
        _ => return None,
    };
    let mut attrs = Attrs::new();
    if name == "th" || name == "td" {
        let align = match table.alignments.get(table.cell) {
            Some(Alignment::Left) => Some("left"),
            Some(Alignment::Center) => Some("center"),
            Some(Alignment::Right) => Some("right"),
            _ => None,
        };
        if let Some(align) = align {
            attrs.insert("style".into(), Some(format!("text-align: {align}")));
        }
    }
    assign(&mut attrs, entries);
    *slot = Event::Html(start_tag(name, &attrs, ">").into());
    id
}

/// The inline element from `start` to `end` (inclusive) takes an attribute list that
/// starts its tail; the tail keeps what follows (and an unmatched `}…`, as Python does).
fn inline(events: &mut [Event<'_>], start: usize, end: usize) -> Option<String> {
    let mut stop = end + 1;
    while matches!(events.get(stop), Some(Event::Text(_))) {
        stop += 1;
    }
    let tail: String = events
        .get(end + 1..stop)?
        .iter()
        .map(|e| match e {
            Event::Text(t) => t.as_ref(),
            _ => "",
        })
        .collect();
    if !tail.starts_with('{') {
        return None;
    }
    let caps = INLINE_RE.as_ref()?.captures(&tail)?;
    let (entries, remainder) = parse(caps.get(1)?.as_str());
    let new_tail = format!("{}{remainder}", tail.get(caps.get(0)?.end()..)?);
    let id = entries
        .iter()
        .rev()
        .find(|(k, _)| k == "id")
        .and_then(|(_, v)| v.clone());

    let (name, rendered) = match events.get(start)? {
        Event::Code(_) => ("code", render(events.get(start..=start)?)),
        Event::Start(Tag::Emphasis) => ("em", "<em>".to_string()),
        Event::Start(Tag::Strong) => ("strong", "<strong>".to_string()),
        Event::Start(link @ Tag::Link { .. }) => {
            let tag = Event::Start(link.clone());
            ("a", render(&[tag, Event::End(TagEnd::Link)]))
        }
        Event::Start(Tag::Image { .. }) => ("img", render(events.get(start..=end)?)),
        _ => return None,
    };
    // The start tag pulldown-cmark wrote, and what follows it (code text, `</a>`…).
    let open_end = rendered.find('>').map_or(rendered.len(), |i| i + 1);
    let (open_tag, rest) = rendered.split_at(open_end);
    let mut attrs = rendered_attrs(open_tag);
    assign(&mut attrs, entries);
    let new = match name {
        "img" => start_tag(name, &attrs, " />"),
        "code" => format!("{}{rest}", start_tag(name, &attrs, ">")),
        _ => start_tag(name, &attrs, ">"),
    };
    // A link's or emphasis' end tag stays; code and images are whole here.
    let whole = matches!(name, "img");
    for (n, slot) in events.get_mut(start..stop)?.iter_mut().enumerate() {
        let index = start + n;
        if index == start {
            *slot = Event::InlineHtml(new.clone().into());
        } else if index == end + 1 {
            *slot = Event::Text(new_tail.clone().into());
        } else if index > end || whole {
            *slot = Event::Text("".into());
        }
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_matches_python_scanner() {
        let (entries, rest) = parse(r#".a #b k=v q="x y" s='z' bare"#);
        let want: Vec<Entry> = vec![
            (".".into(), Some("a".into())),
            ("id".into(), Some("b".into())),
            ("k".into(), Some("v".into())),
            ("q".into(), Some("x y".into())),
            ("s".into(), Some("z".into())),
            ("bare".into(), None),
        ];
        assert_eq!((entries, rest), (want, ""));
        assert_eq!(parse(".a } x").1, "} x");
        assert_eq!(sanitize_name("\"quoted\""), "_quoted_");
        assert_eq!(
            escape_attr("a&b &amp; <\"'>"),
            "a&amp;b &amp; &lt;&quot;'&gt;"
        );
    }
}
