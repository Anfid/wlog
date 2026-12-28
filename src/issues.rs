//! The single place where issues are read from user input and turned into display text

use crate::issue_resolver::{self, ResolveError, ResolveErrorKind, Tracker};
use crate::trackers::{DbTracker, ProjectTrackers, TrackerId};
use eyre::{Result, bail};
use std::fmt::Write;

/// An issue linked to a task: a canonical ID on one tracker
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub tracker_id: TrackerId,
    pub tracker: Tracker,
    pub id: String,
}

impl Issue {
    /// Builds a task's issue from its stored columns. The issue and the tracker are either
    /// both set or both empty
    pub fn from_columns(id: Option<String>, tracker: Option<DbTracker>) -> Result<Option<Self>> {
        match (id, tracker) {
            (Some(id), Some(tracker)) => {
                let (tracker_id, tracker) = tracker.into_parts();
                Ok(Some(Issue {
                    tracker_id,
                    tracker,
                    id,
                }))
            }
            (None, None) => Ok(None),
            (Some(id), None) => bail!("Issue {id} isn't linked to a tracker"),
            (None, Some(tracker)) => {
                bail!(
                    "Tracker {} is linked without an issue",
                    tracker.into_parts().1.name
                )
            }
        }
    }
}

/// An issue as it should be shown to the user
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedIssue {
    /// Display text, as used by tables, CSV and the task picker
    pub text: String,
    /// URL of the issue
    pub link: String,
}

impl RenderedIssue {
    /// Table cell text, wrapped in an OSC-8 hyperlink when `hyperlink` is set.
    /// Hyperlinks should only be emitted when writing to a terminal
    pub fn table_cell(&self, hyperlink: bool) -> String {
        if hyperlink {
            format!(
                "\u{1b}]8;;{}\u{1b}\\{}\u{1b}]8;;\u{1b}\\",
                self.link, self.text
            )
        } else {
            self.text.clone()
        }
    }
}

pub fn render(issue: &Issue) -> RenderedIssue {
    let rendered = issue_resolver::render(&issue.tracker, &issue.id);
    RenderedIssue {
        text: rendered.text,
        link: rendered.url,
    }
}

/// Table cell for an optional issue, `-` when there's none
pub fn table_cell(issue: Option<&Issue>, hyperlink: bool) -> String {
    issue
        .map(|i| render(i).table_cell(hyperlink))
        .unwrap_or_else(|| "-".to_string())
}

/// Turns user input into an issue on one of the project's trackers
pub fn parse(input: &str, trackers: &ProjectTrackers) -> Result<Issue> {
    let (tracker, id) =
        issue_resolver::resolve(input, trackers.trackers()).map_err(describe_error)?;
    Ok(Issue {
        tracker_id: trackers.id_of(tracker),
        tracker: tracker.clone(),
        id,
    })
}

/// Resolver error followed by the project's trackers and their regexes
fn describe_error(error: ResolveError) -> eyre::Report {
    let mut msg = error.to_string();
    if error.kind == ResolveErrorKind::NoTrackers {
        msg.push_str(
            ". Add one with `wlog project tracker add <name> --url <template> --id-regex <regex>`",
        );
        return eyre::eyre!(msg);
    }
    msg.push_str("\nProject trackers:");
    for tracker in &error.trackers {
        let regex = tracker.id_regex.as_deref().unwrap_or("retired");
        let default = if tracker.is_default { " (default)" } else { "" };
        let _ = write!(msg, "\n  {}{default}: {regex}", tracker.name);
    }
    eyre::eyre!(msg)
}

#[cfg(test)]
pub mod test_support {
    use super::*;

    /// The tracker every pre-existing project is migrated to
    pub fn migrated_github(project_url: &str) -> Tracker {
        Tracker {
            is_default: true,
            ..Tracker::new(
                "github".to_owned(),
                format!("{project_url}/issues/{{id}}"),
                Some(r"#?(\d+)".to_owned()),
                Some("[#{id}]".to_owned()),
            )
        }
    }

    pub fn github_issue(id: &str) -> Issue {
        Issue {
            tracker_id: TrackerId(1),
            tracker: migrated_github("https://github.com/o/r"),
            id: id.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::github_issue;
    use super::*;

    #[test]
    fn render_github() {
        let issue = render(&github_issue("123"));
        assert_eq!(issue.text, "[#123]");
        assert_eq!(issue.link, "https://github.com/o/r/issues/123");
        assert_eq!(issue.table_cell(false), "[#123]");
        assert_eq!(
            issue.table_cell(true),
            "\u{1b}]8;;https://github.com/o/r/issues/123\u{1b}\\[#123]\u{1b}]8;;\u{1b}\\"
        );
        assert_eq!(table_cell(None, true), "-");
    }
}
