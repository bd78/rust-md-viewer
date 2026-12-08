//! Python-Markdown's footnotes extension markup: `<sup id="fnref:x">` references and a
//! `<div class="footnote">` list at the end, in definition order, with back links.

use crate::html;
use pulldown_cmark::{Event, Tag, TagEnd};
use std::collections::HashMap;

/// Moves footnote definitions to the end of `events` and rewrites references, as
/// footnotes.py does. pulldown-cmark only reports references to defined labels.
pub(super) fn apply(events: Vec<Event<'_>>) -> Vec<Event<'_>> {
    if !events
        .iter()
        .any(|e| matches!(e, Event::Start(Tag::FootnoteDefinition(_))))
    {
        return events;
    }
    // Definitions in document order; a label defined twice keeps its first place and
    // takes the later text, as an OrderedDict assignment does.
    let mut labels: Vec<String> = Vec::new();
    let mut bodies: HashMap<String, Vec<Event<'_>>> = HashMap::new();
    let mut body: Vec<Event<'_>> = Vec::with_capacity(events.len());
    let mut current: Option<(String, Vec<Event<'_>>)> = None;
    let mut depth = 0usize;
    for event in events {
        if let Some((_, inner)) = current.as_mut() {
            match &event {
                Event::Start(Tag::FootnoteDefinition(_)) => depth += 1,
                Event::End(TagEnd::FootnoteDefinition) if depth == 0 => {
                    if let Some((label, inner)) = current.take() {
                        if !bodies.contains_key(&label) {
                            labels.push(label.clone());
                        }
                        bodies.insert(label, inner);
                    }
                    continue;
                }
                Event::End(TagEnd::FootnoteDefinition) => depth -= 1,
                _ => {}
            }
            inner.push(event);
            continue;
        }
        match event {
            Event::Start(Tag::FootnoteDefinition(label)) => {
                current = Some((label.to_string(), Vec::new()));
                depth = 0;
            }
            other => body.push(other),
        }
    }
    let numbers: HashMap<&str, usize> = labels
        .iter()
        .enumerate()
        .map(|(i, l)| (l.as_str(), i + 1))
        .collect();
    let mut refs: HashMap<String, usize> = HashMap::new();
    let out = references(body, &numbers, &mut refs);

    // Every reference is counted before any back link is written, so each one gets its link.
    let mut rewritten = Vec::new();
    for label in &labels {
        if let Some(inner) = bodies.remove(label) {
            rewritten.push((label, references(inner, &numbers, &mut refs)));
        }
    }
    let mut section = String::from("<div class=\"footnote\">\n<hr />\n<ol>\n");
    let mut tail = Vec::new();
    for (label, inner) in rewritten {
        let number = numbers.get(label.as_str()).copied().unwrap_or(0);
        let id = html::escape(label);
        let backrefs: String = (1..=refs.get(label).copied().unwrap_or(0).max(1))
            .map(|n| {
                let prefix = if n == 1 { String::new() } else { n.to_string() };
                format!(
                    "<a class=\"footnote-backref\" href=\"#fnref{prefix}:{id}\" title=\"Jump back to footnote {number} in the text\">&#8617;</a>"
                )
            })
            .collect();
        tail.push(Event::Html(
            format!("{section}<li id=\"fn:{id}\">\n").into(),
        ));
        section.clear();
        // The links go at the end of a last paragraph, else in a paragraph of their own.
        let ends_in_paragraph = matches!(inner.last(), Some(Event::End(TagEnd::Paragraph)));
        let mut inner = inner;
        if ends_in_paragraph {
            let last = inner.pop();
            inner.push(Event::InlineHtml(format!("&#160;{backrefs}").into()));
            inner.extend(last);
        } else {
            inner.push(Event::Html(format!("<p>{backrefs}</p>\n").into()));
        }
        tail.extend(inner);
        tail.push(Event::Html("</li>\n".into()));
    }
    tail.push(Event::Html("</ol>\n</div>\n".into()));
    place_section(out, tail)
}

const MARKER: &str = "///Footnotes Go Here///";

/// The section replaces a paragraph holding only `///Footnotes Go Here///`, or a whole tight
/// list item whose leading text holds it, else ends the document. footnotes.py replaces the
/// element whose own text holds the marker, so a tight item goes with its other text and
/// nested lists, and the section sits straight in the list.
fn place_section<'a>(mut out: Vec<Event<'a>>, tail: Vec<Event<'a>>) -> Vec<Event<'a>> {
    let found = out.iter().enumerate().find_map(|(at, event)| match event {
        Event::Start(Tag::Paragraph) => matches!(
            out.get(at + 1..at + 3),
            Some([Event::Text(t), Event::End(TagEnd::Paragraph)]) if t.as_ref() == MARKER
        )
        .then_some(at..at + 3),
        Event::Start(Tag::Item) if item_text_holds_marker(out.get(at + 1..)?) => {
            item_end(&out, at).map(|end| at..end + 1)
        }
        _ => None,
    });
    match found {
        Some(range) => {
            out.splice(range, tail);
        }
        None => out.extend(tail),
    }
    out
}

/// Whether the text an item starts with (its ElementTree `.text`, before any child element)
/// holds the marker.
fn item_text_holds_marker(events: &[Event<'_>]) -> bool {
    let mut text = String::new();
    for event in events {
        match event {
            Event::Text(t) => text.push_str(t),
            Event::SoftBreak => text.push('\n'),
            _ => break,
        }
    }
    text.contains(MARKER)
}

/// The index of the `End(Item)` closing the item that starts at `start`.
fn item_end(events: &[Event<'_>], start: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, event) in events.iter().enumerate().skip(start) {
        match event {
            Event::Start(Tag::Item) => depth += 1,
            Event::End(TagEnd::Item) => {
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

/// Replaces each reference to a defined footnote with its `<sup>`, counting references per
/// label (`fnref:x`, then `fnref2:x`…); one to an unknown label stays text.
fn references<'a>(
    events: Vec<Event<'a>>,
    numbers: &HashMap<&str, usize>,
    refs: &mut HashMap<String, usize>,
) -> Vec<Event<'a>> {
    events
        .into_iter()
        .map(|event| match event {
            Event::FootnoteReference(label) => match numbers.get(label.as_ref()) {
                Some(number) => {
                    let count = refs.entry(label.to_string()).or_insert(0);
                    *count += 1;
                    let prefix = if *count == 1 {
                        String::new()
                    } else {
                        count.to_string()
                    };
                    let id = html::escape(&label);
                    Event::InlineHtml(
                        format!(
                            "<sup id=\"fnref{prefix}:{id}\"><a class=\"footnote-ref\" href=\"#fn:{id}\">{number}</a></sup>"
                        )
                        .into(),
                    )
                }
                None => Event::Text(format!("[^{label}]").into()),
            },
            other => other,
        })
        .collect()
}
