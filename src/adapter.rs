//! Splitting markdown into sections, for `geniuz capture --split`.
//!
//! This file held the OpenClaw workspace import until 5.0.5, when it was
//! removed: an agent brings its own memory in with keep, and people use capture.

pub struct Section {
    pub header: Option<String>,
    pub content: String,
}

/// Split markdown content by ## headers into sections. A "## " line inside a fenced
/// block (``` or ~~~), such as a comment in code, is part of the block.
pub fn split_sections(content: &str) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut current = String::new();
    let mut current_header: Option<String> = None;
    let mut fence: Option<&str> = None;

    for line in content.lines() {
        let opens = ["```", "~~~"].into_iter().find(|m| line.trim_start().starts_with(m));
        match (fence, opens) {
            (None, Some(m)) => fence = Some(m),
            (Some(f), Some(m)) if f == m => fence = None,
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
}
