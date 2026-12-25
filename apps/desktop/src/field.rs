//! A single-line text field, with selection and text still being composed by an IME.
#[derive(Default)]
pub struct Field {
    pub text: String,
    pub cursor: usize,
    pub anchor: usize,
    pub preedit: String,
    pub focused: bool,
}

impl Field {
    pub fn set(&mut self, text: &str) {
        self.text = text.to_owned();
        self.preedit.clear();
        self.select_all();
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.cursor = self.text.len();
    }
    pub fn selection(&self) -> std::ops::Range<usize> {
        self.cursor.min(self.anchor)..self.cursor.max(self.anchor)
    }
    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }
    /// Replaces the selection.
    pub fn insert(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        let range = self.selection();
        self.cursor = range.start + clean.len();
        self.anchor = self.cursor;
        self.text.replace_range(range, &clean);
    }
    fn before(&self) -> usize {
        self.text[..self.cursor].char_indices().next_back().map_or(0, |(i, _)| i)
    }
    fn after(&self) -> usize {
        self.text[self.cursor..].chars().next().map_or(self.cursor, |c| self.cursor + c.len_utf8())
    }
    pub fn backspace(&mut self) {
        if self.selection().is_empty() {
            self.anchor = self.before();
        }
        self.insert("");
    }
    pub fn delete(&mut self) {
        if self.selection().is_empty() {
            self.anchor = self.after();
        }
        self.insert("");
    }
    pub fn left(&mut self, extend: bool) {
        let range = self.selection();
        self.cursor = if extend || range.is_empty() { self.before() } else { range.start };
        self.collapse(extend);
    }
    pub fn right(&mut self, extend: bool) {
        let range = self.selection();
        self.cursor = if extend || range.is_empty() { self.after() } else { range.end };
        self.collapse(extend);
    }
    pub fn to(&mut self, position: usize, extend: bool) {
        self.cursor = position.min(self.text.len());
        self.collapse(extend);
    }
    fn collapse(&mut self, extend: bool) {
        if !extend {
            self.anchor = self.cursor;
        }
    }
    /// The text as shown, with the composition in place, and the caret within it.
    pub fn shown(&self) -> (String, usize) {
        let mut text = self.text.clone();
        text.insert_str(self.cursor, &self.preedit);
        (text, self.cursor + self.preedit.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_whole_characters() {
        let mut f = Field::default();
        f.insert("日本語");
        f.left(false);
        f.backspace();
        assert_eq!(f.text, "日語");
        f.delete();
        assert_eq!(f.text, "日");
        f.left(true);
        f.insert("a\nb");
        assert_eq!((f.text.as_str(), f.cursor), ("ab", 2));
        f.preedit = "か".into();
        assert_eq!(f.shown(), ("abか".into(), 5));
    }
}
