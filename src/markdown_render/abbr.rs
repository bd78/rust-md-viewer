//! abbr.py's abbreviations, applied to the parsed events.

use crate::html;
use pulldown_cmark::{Event, Tag, TagEnd};
use regex::Regex;
use std::collections::HashMap;

/// abbr.py: defined abbreviations, wrapped in `<abbr title>` wherever they stand as whole
/// words in text (not in code, raw HTML or image alt text).
#[derive(Default)]
pub(super) struct Abbreviations {
    titles: HashMap<String, String>,
    re: Option<Regex>,
}

impl Abbreviations {
    /// Later definitions win; a title of `""` or `''` removes the abbreviation.
    pub(super) fn new(defs: &[(String, String)]) -> Self {
        let mut titles = HashMap::new();
        for (abbr, title) in defs {
            if title == "\"\"" || title == "''" {
                titles.remove(abbr);
            } else {
                titles.insert(abbr.clone(), title.clone());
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
        Self { titles, re }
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
            out.push(Event::Text(
                text.get(last..m.start()).unwrap_or("").to_string().into(),
            ));
            // ElementTree leaves `'` as is in attributes.
            let title = html::escape(title).replace("&#x27;", "'");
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
