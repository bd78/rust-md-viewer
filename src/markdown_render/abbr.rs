//! abbr.py's abbreviations, applied to the parsed events.

use crate::html;
use pulldown_cmark::{Event, Tag, TagEnd};
use regex::Regex;
use std::cell::Cell;
use std::collections::HashMap;

/// Bytes of `<abbr>` tags one document may add: each use repeats the title, so a small file
/// with a long title could otherwise ask for gigabytes. Past it, words stay unwrapped.
// shortcut: a fixed budget (py-md-view has none); raise it if real files hit it.
const MAX_ABBR_BYTES: usize = 8 << 20;

/// abbr.py: defined abbreviations, wrapped in `<abbr title>` wherever they stand as whole
/// words in text (not in code, raw HTML or image alt text).
#[derive(Default)]
pub(super) struct Abbreviations {
    /// Titles, escaped for the attribute.
    titles: HashMap<String, String>,
    re: Option<Regex>,
    /// What is left of `MAX_ABBR_BYTES`, shared by the body and the admonition titles.
    budget: Cell<usize>,
}

impl Abbreviations {
    /// Later definitions win; a title of `""` or `''` removes the abbreviation.
    pub(super) fn new(defs: &[(String, String)]) -> Self {
        let mut titles = HashMap::new();
        for (abbr, title) in defs {
            if title == "\"\"" || title == "''" {
                titles.remove(abbr);
            } else {
                // ElementTree leaves `'` as is in attributes.
                let title = html::escape(title).replace("&#x27;", "'");
                titles.insert(abbr.clone(), title);
            }
        }
        let mut keys: Vec<&String> = titles.keys().collect();
        keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
        let pattern = keys
            .iter()
            .map(|k| regex::escape(k))
            .collect::<Vec<_>>()
            .join("|");
        // A pattern too big for the regex size limit fails to build: no abbreviations then.
        let re = (!keys.is_empty())
            .then(|| Regex::new(&format!(r"\b(?:{pattern})\b")).ok())
            .flatten();
        Self {
            titles,
            re,
            budget: Cell::new(MAX_ABBR_BYTES),
        }
    }

    pub(super) fn apply<'a>(&self, events: Vec<Event<'a>>) -> Vec<Event<'a>> {
        let Some(re) = &self.re else { return events };
        let mut out = Vec::with_capacity(events.len());
        let mut image_depth = 0u32;
        // pulldown-cmark splits text runs; join them so a word is matched whole.
        let mut text: Option<String> = None;
        for event in events {
            if let Event::Text(t) = &event {
                if image_depth == 0 {
                    text.get_or_insert_with(String::new).push_str(t);
                    continue;
                }
            }
            if let Some(t) = text.take() {
                self.wrap(&t, re, &mut out);
            }
            match &event {
                Event::Start(Tag::Image { .. }) => image_depth = image_depth.saturating_add(1),
                Event::End(TagEnd::Image) => image_depth = image_depth.saturating_sub(1),
                _ => {}
            }
            out.push(event);
        }
        if let Some(t) = text {
            self.wrap(&t, re, &mut out);
        }
        out
    }

    fn wrap(&self, text: &str, re: &Regex, out: &mut Vec<Event<'_>>) {
        let mut last = 0;
        for m in re.find_iter(text) {
            let Some(title) = self.titles.get(m.as_str()) else {
                continue;
            };
            let added = title.len() + "<abbr title=\"\"></abbr>".len();
            let Some(left) = self.budget.get().checked_sub(added) else {
                break;
            };
            self.budget.set(left);
            out.push(Event::Text(
                text.get(last..m.start()).unwrap_or("").to_string().into(),
            ));
            out.push(Event::InlineHtml(
                format!("<abbr title=\"{title}\">").into(),
            ));
            out.push(Event::Text(m.as_str().to_string().into()));
            out.push(Event::InlineHtml("</abbr>".into()));
            last = m.end();
        }
        out.push(Event::Text(
            text.get(last..).unwrap_or("").to_string().into(),
        ));
    }
}
