//! A unified diff held as one text buffer plus a flat list of rows pointing into it.

/// A stored diff that starts with this holds a reason it could not be fetched, not a diff.
pub const UNAVAILABLE: char = '!';

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    File,
    Hunk,
    Context,
    Add,
    Del,
}

pub struct Row {
    pub kind: Kind,
    /// Line number in the old file, 0 when the row has none.
    pub old: u32,
    pub new: u32,
    start: u32,
    end: u32,
}

pub struct Diff {
    text: String,
    pub rows: Vec<Row>,
    /// Longest row in bytes, for sizing the horizontal scroll.
    pub widest: u32,
}

impl Diff {
    pub fn parse(text: String) -> Self {
        let mut rows = Vec::new();
        let (mut old, mut new, mut widest, mut at, mut in_hunk) = (0, 0, 0, 0, false);
        for raw in text.split_inclusive('\n') {
            let start = at;
            at += raw.len();
            let line = raw.trim_end_matches(['\n', '\r']);
            let mut numbers = (0, 0);
            let (kind, skip) = if let Some(rest) = line.strip_prefix("diff --git ") {
                in_hunk = false;
                (Kind::File, 11 + rest.rfind(" b/").map_or(0, |i| i + 3))
            } else if line.starts_with("@@ ") {
                let mut starts = line.split(' ').skip(1).map(|part| {
                    let digits = part[1..].split(',').next().unwrap_or("");
                    digits.parse().unwrap_or(0)
                });
                old = starts.next().unwrap_or(0);
                new = starts.next().unwrap_or(0);
                in_hunk = true;
                (Kind::Hunk, 0)
            } else if !in_hunk {
                continue; // file metadata between the file line and its first hunk
            } else {
                match line.as_bytes().first() {
                    Some(b'+') => {
                        numbers = (0, new);
                        new += 1;
                        (Kind::Add, 1)
                    }
                    Some(b'-') => {
                        numbers = (old, 0);
                        old += 1;
                        (Kind::Del, 1)
                    }
                    Some(b'\\') => continue, // "\ No newline at end of file"
                    first => {
                        numbers = (old, new);
                        old += 1;
                        new += 1;
                        (Kind::Context, first.is_some() as usize)
                    }
                }
            };
            widest = widest.max((line.len() - skip) as u32);
            rows.push(Row {
                kind,
                old: numbers.0,
                new: numbers.1,
                start: (start + skip) as u32,
                end: (start + line.len()) as u32,
            });
        }
        Self { text, rows, widest }
    }

    pub fn text(&self, row: &Row) -> &str {
        &self.text[row.start as usize..row.end as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_files_hunks_and_line_numbers() {
        let text = "diff --git a/src/a b.rs b/src/a b.rs\nindex 1..2 100644\n--- a/src/a b.rs\n+++ b/src/a b.rs\n@@ -10,3 +10,3 @@ fn main() {\n keep\n-old\n+new\n\n\\ No newline at end of file\ndiff --git a/x b/x\n@@ -1 +1,2 @@\n-- dashes\n+é\n";
        let diff = Diff::parse(text.into());
        let got: Vec<_> = diff
            .rows
            .iter()
            .map(|r| (r.kind, r.old, r.new, diff.text(r)))
            .collect();
        assert_eq!(
            got,
            [
                (Kind::File, 0, 0, "src/a b.rs"),
                (Kind::Hunk, 0, 0, "@@ -10,3 +10,3 @@ fn main() {"),
                (Kind::Context, 10, 10, "keep"),
                (Kind::Del, 11, 0, "old"),
                (Kind::Add, 0, 11, "new"),
                (Kind::Context, 12, 12, ""),
                (Kind::File, 0, 0, "x"),
                (Kind::Hunk, 0, 0, "@@ -1 +1,2 @@"),
                (Kind::Del, 1, 0, "- dashes"),
                (Kind::Add, 0, 1, "é"),
            ]
        );
        assert_eq!(diff.widest, 29);
    }
}
