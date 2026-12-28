//! The single place where issues are read from user input and turned into display text

use crate::projects::Project;
use eyre::Result;

/// An issue as it should be shown to the user
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedIssue {
    /// Display text, as used by CSV and the task picker
    pub text: String,
    /// URL of the issue
    pub link: String,
    /// Tables still show the bare `#<n>` instead of [`Self::text`]
    table_text: String,
}

impl RenderedIssue {
    /// Table cell text, wrapped in an OSC-8 hyperlink when `hyperlink` is set.
    /// Hyperlinks should only be emitted when writing to a terminal
    pub fn table_cell(&self, hyperlink: bool) -> String {
        if hyperlink {
            format!(
                "\u{1b}]8;;{}\u{1b}\\{}\u{1b}]8;;\u{1b}\\",
                self.link, self.table_text
            )
        } else {
            self.table_text.clone()
        }
    }
}

pub fn render(issue: i32, project: &Project) -> RenderedIssue {
    RenderedIssue {
        text: format!("[#{issue}]"),
        link: format!("{}/issues/{issue}", project.url),
        table_text: format!("#{issue}"),
    }
}

/// Table cell for an optional issue, `-` when there's none
pub fn table_cell(issue: Option<i32>, project: &Project, hyperlink: bool) -> String {
    issue
        .map(|i| render(i, project).table_cell(hyperlink))
        .unwrap_or_else(|| "-".to_string())
}

/// Turns user input into an issue of the given project
pub fn parse(input: &str, _project: &Project) -> Result<i32> {
    input.parse().map_err(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::ProjectId;

    fn project() -> Project {
        Project {
            id: ProjectId(1),
            url: "https://github.com/o/r".to_string(),
            name: None,
        }
    }

    #[test]
    fn render_github() {
        let issue = render(123, &project());
        assert_eq!(issue.text, "[#123]");
        assert_eq!(issue.link, "https://github.com/o/r/issues/123");
        assert_eq!(issue.table_cell(false), "#123");
        assert_eq!(
            issue.table_cell(true),
            "\u{1b}]8;;https://github.com/o/r/issues/123\u{1b}\\#123\u{1b}]8;;\u{1b}\\"
        );
        assert_eq!(table_cell(None, &project(), true), "-");
    }
}
