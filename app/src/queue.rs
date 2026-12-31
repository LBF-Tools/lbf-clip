// SPDX-License-Identifier: MIT
//! Several items at once: joined into one, or pasted one by one with each Ctrl+V.

use crate::store::Content;
use std::collections::VecDeque;

/// The items as one: file lists become one list, texts (and file paths among them) one text with a line per item.
/// None when a picture is among them.
pub fn joined(items: &[Content]) -> Option<Content> {
    if items.is_empty() || items.iter().any(|c| matches!(c, Content::Image { .. })) {
        return None;
    }
    if items.iter().all(|c| matches!(c, Content::Files(_))) {
        return Some(Content::Files(items.iter().flat_map(|c| if let Content::Files(f) = c { f.clone() } else { vec![] }).collect()));
    }
    let parts: Vec<String> = items
        .iter()
        .map(|c| match c {
            // A copied line often ends with its line break already.
            Content::Text(t) => t.trim_end_matches(['\r', '\n']).to_string(),
            Content::Files(f) => f.join("\r\n"),
            Content::Image { .. } => String::new(),
        })
        .collect();
    Some(Content::Text(parts.join("\r\n")))
}

/// Items waiting to be pasted one by one.
#[derive(Default)]
pub struct Queue {
    items: VecDeque<Content>,
}

impl Queue {
    pub fn new(items: Vec<Content>) -> Queue {
        Queue { items: items.into() }
    }

    pub fn left(&self) -> usize {
        self.items.len()
    }

    pub fn is_active(&self) -> bool {
        !self.items.is_empty()
    }

    pub fn first(&self) -> Option<&Content> {
        self.items.front()
    }

    /// The first item was pasted. Items that could not be are asked for again.
    pub fn advance(&mut self) {
        self.items.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Content {
        Content::Text(s.into())
    }

    #[test]
    fn joins_texts_and_files() {
        assert_eq!(joined(&[text("one\r\n"), text("دو"), text("a\nb")]), Some(text("one\r\nدو\r\na\nb")));
        let f = |p: &str| Content::Files(vec![p.into()]);
        assert_eq!(joined(&[f("C:\\a"), f("C:\\b")]), Some(Content::Files(vec!["C:\\a".into(), "C:\\b".into()])));
        assert_eq!(joined(&[f("C:\\a"), text("x")]), Some(text("C:\\a\r\nx")));
        let picture = Content::Image { width: 1, height: 1, raw_len: 44, packed: vec![] };
        assert_eq!(joined(&[text("x"), picture]), None);
        assert_eq!(joined(&[]), None);
    }

    #[test]
    fn hands_out_items_in_order() {
        let mut q = Queue::new(vec![text("1"), text("2")]);
        assert_eq!((q.left(), q.first()), (2, Some(&text("1"))));
        assert_eq!(q.first(), Some(&text("1")), "still there until pasted");
        q.advance();
        assert_eq!(q.first(), Some(&text("2")));
        q.advance();
        assert!(!q.is_active() && q.first().is_none());
    }
}
