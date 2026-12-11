//! Splitting markdown into sections, for `geniuz capture --split`.
//!
//! This file held the OpenClaw workspace import until 5.0.5, when it was
//! removed: an agent brings its own memory in with keep, and people use capture.

pub struct Section {
    pub header: Option<String>,
    pub content: String,
}

/// A line that begins with a fence: its character, how many of it there are (three or
/// more), and what follows them. Backticks after a run of backticks make it code in a
/// line of text, not a fence.
fn fence_on(line: &str) -> Option<(char, usize, &str)> {
    let text = line.trim_start();
    let mark = text.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = text.chars().take_while(|c| *c == mark).count();
    let rest = &text[run..];
    (run >= 3 && !(mark == '`' && rest.contains('`'))).then_some((mark, run, rest))
}

/// Split markdown content by ## headers into sections. A "## " line inside a fenced
/// block (``` or ~~~), such as a comment in code, is part of the block. A block ends as
/// markdown ends one: at a fence of the same character, at least as long as the one
/// that opened it, with nothing after it. So a shorter fence inside (a markdown sample
/// shown in a longer one) and a fence that names a language are part of the block.
pub fn split_sections(content: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut current = String::new();
    let mut current_header: Option<String> = None;
    let mut fence: Option<(char, usize)> = None;

    for line in content.lines() {
        match (fence, fence_on(line)) {
            (None, Some((mark, run, _))) => fence = Some((mark, run)),
            (Some((mark, run)), Some((m, n, rest))) if m == mark && n >= run && rest.chars().all(|c| matches!(c, ' ' | '\t')) => fence = None,
            _ => {}
        }
        let heading = fence.is_none() && line.starts_with("## ");
        if heading && !current.trim().is_empty() {
            sections.push(Section {
                header: current_header.take(),
                content: current.trim().to_string(),
            });
            current = String::new();
        }
        if heading {
            current_header = Some(line.trim_start_matches('#').trim().to_string());
        }
        current.push_str(line);
        current.push('\n');
    }

    if !current.trim().is_empty() {
        sections.push(Section {
            header: current_header.take(),
            content: current.trim().to_string(),
        });
    }

    sections
}

#[cfg(test)]
mod tests {
    use super::split_sections;

    /// A "## " line inside a fenced block is part of the block, not a heading.
    #[test]
    fn a_heading_inside_a_fence_does_not_split() {
        let text = "## Setup\n```python\n## a comment\nx = 1\n```\n~~~\n## quoted\n~~~\n## Use\nrun it";
        let sections = split_sections(text);
        let headers: Vec<_> = sections.iter().map(|s| s.header.as_deref()).collect();
        assert_eq!(headers, vec![Some("Setup"), Some("Use")]);
        assert!(sections[0].content.contains("## a comment") && sections[0].content.contains("## quoted"));
    }

    /// A block is closed by a fence of its own character, at least as long as the one
    /// that opened it, with nothing after it: a shorter fence inside a longer one (how a
    /// markdown sample is shown), or a line that opens with a fence and names a language,
    /// is part of the block.
    #[test]
    fn a_shorter_fence_or_one_that_names_a_language_does_not_close_a_block() {
        for (text, inside) in [
            ("## A\n````md\n```\n## inside\n```\n````\n## B\nx", "## inside"),
            ("## A\n```\n```python\n## inside\n```\n## B\nx", "## inside"),
            ("## A\n~~~\n```\n## inside\n~~~\n## B\nx", "## inside"),
            ("## A\n```\n## inside\n`````   \n## B\nx", "## inside"),
        ] {
            let sections = split_sections(text);
            let headers: Vec<_> = sections.iter().map(|s| s.header.as_deref()).collect();
            assert_eq!(headers, vec![Some("A"), Some("B")], "{text:?}");
            assert!(sections[0].content.contains(inside), "{text:?}");
        }
        // Only spaces and tabs may follow a closing fence: a no-break space is text.
        let sections = split_sections("## A\n```\n```\u{a0}\n## inside\n```\n## B\nx");
        let headers: Vec<_> = sections.iter().map(|s| s.header.as_deref()).collect();
        assert_eq!(headers, vec![Some("A"), Some("B")]);
        // Backticks after the run are code in a line of text, not a fence.
        let sections = split_sections("## A\n```not a fence```\n## B\nx");
        assert_eq!(sections.len(), 2);
    }
}
