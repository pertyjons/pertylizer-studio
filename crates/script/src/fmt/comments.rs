//! Find comments and map offsets to lines.

// ---- comments + line mapping ----------------------------------------------

pub(super) struct Comment {
    pub(super) line: usize,
    pub(super) own_line: bool,
    pub(super) text: String,
}

/// Scan `#` comments outside double-quoted string literals. Text is
/// canonicalized to `# <content>`.
pub(super) fn scan_comments(src: &str) -> Vec<Comment> {
    let bytes = src.as_bytes();
    let mut comments = Vec::new();
    let mut line = 0usize;
    let mut line_start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                line += 1;
                i += 1;
                line_start = i;
            }
            b'"' => {
                // Skip string literal content so `#` inside a param label/tooltip
                // is never mistaken for a comment. Strings are single-line (v1).
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' && bytes[i] != b'\n' {
                    i += 1;
                }
                if i < bytes.len() && bytes[i] == b'"' {
                    i += 1;
                }
            }
            b'#' => {
                let own_line = src[line_start..i].trim().is_empty();
                let end = src[i..].find('\n').map_or(src.len(), |n| i + n);
                let content = src[i + 1..end].trim();
                let text = if content.is_empty() {
                    "#".to_string()
                } else {
                    format!("# {content}")
                };
                comments.push(Comment {
                    line,
                    own_line,
                    text,
                });
                i = end;
            }
            _ => i += 1,
        }
    }
    comments
}

/// Maps a byte offset to its 0-based line number.
pub(super) struct LineMap {
    starts: Vec<usize>,
}

impl LineMap {
    pub(super) fn new(src: &str) -> Self {
        let mut starts = vec![0usize];
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                starts.push(i + 1);
            }
        }
        Self { starts }
    }

    pub(super) fn line_of(&self, offset: u32) -> usize {
        self.starts
            .partition_point(|&s| s <= offset as usize)
            .saturating_sub(1)
    }
}
