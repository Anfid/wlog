//! Decides which tracker an issue input belongs to and how an issue is shown.

use regex::Regex;
use std::fmt;

const ID_PLACEHOLDER: &str = "{id}";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracker {
    pub name: String,
    pub url_template: String,
    /// `None` means the tracker is retired and accepts no new input
    pub id_regex: Option<String>,
    pub display_template: String,
    pub is_default: bool,
}

impl Tracker {
    /// Creates a non-default tracker. The display template defaults to `{id}`.
    pub fn new(
        name: String,
        url_template: String,
        id_regex: Option<String>,
        display_template: Option<String>,
    ) -> Self {
        Self {
            name,
            url_template,
            id_regex,
            display_template: display_template.unwrap_or_else(|| ID_PLACEHOLDER.to_owned()),
            is_default: false,
        }
    }

    /// Returns the canonical ID if this tracker is active and accepts the whole input.
    fn match_id(&self, input: &str) -> Result<Option<String>, ResolveErrorKind> {
        let Some(id_regex) = &self.id_regex else {
            return Ok(None);
        };
        let regex = compile_id_regex(id_regex).map_err(|error| ResolveErrorKind::InvalidRegex {
            tracker: self.name.clone(),
            error,
        })?;
        let id = regex
            .captures(input)
            .and_then(|captures| {
                // The first group that took part in the match, or else the whole match
                captures
                    .iter()
                    .skip(1)
                    .flatten()
                    .next()
                    .or_else(|| captures.get(0))
            })
            .map(|id| id.as_str().to_uppercase())
            // An empty ID can't identify an issue
            .filter(|id| !id.is_empty());
        Ok(id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResolveError {
    pub kind: ResolveErrorKind,
    pub input: String,
    /// All trackers of the project, including retired ones
    pub trackers: Vec<Tracker>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResolveErrorKind {
    NoTrackers,
    NoMatch,
    /// Names of the matching trackers
    Ambiguous(Vec<String>),
    UnknownPrefix(String),
    Retired(String),
    /// The tracker was saved without passing [`validate`]
    InvalidRegex {
        tracker: String,
        error: regex::Error,
    },
}

impl fmt::Display for ResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let input = &self.input;
        match &self.kind {
            ResolveErrorKind::NoTrackers => write!(f, "Project has no issue trackers"),
            ResolveErrorKind::NoMatch => write!(f, "Issue '{input}' matches no tracker"),
            ResolveErrorKind::Ambiguous(names) => write!(
                f,
                "Issue '{input}' matches several trackers: {}",
                names.join(", ")
            ),
            ResolveErrorKind::UnknownPrefix(name) => {
                write!(f, "Unknown tracker '{name}' in issue '{input}'")
            }
            ResolveErrorKind::Retired(name) => write!(f, "Tracker '{name}' is retired"),
            ResolveErrorKind::InvalidRegex { tracker, error } => {
                write!(f, "Tracker '{tracker}' has an invalid ID regex: {error}")
            }
        }
    }
}

impl std::error::Error for ResolveError {}

#[derive(Debug, Clone, PartialEq)]
pub enum ValidateError {
    EmptyName,
    NameContainsColon,
    UrlTemplateWithoutId,
    InvalidRegex(regex::Error),
    RetiredDefault,
}

impl fmt::Display for ValidateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => write!(f, "Tracker name must not be empty"),
            Self::NameContainsColon => write!(f, "Tracker name must not contain ':'"),
            Self::UrlTemplateWithoutId => {
                write!(f, "Tracker URL template must contain '{ID_PLACEHOLDER}'")
            }
            Self::InvalidRegex(error) => write!(f, "Invalid tracker ID regex: {error}"),
            Self::RetiredDefault => {
                write!(
                    f,
                    "A retired tracker (one without an ID regex) can't be the default"
                )
            }
        }
    }
}

impl std::error::Error for ValidateError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedIssue {
    pub text: String,
    pub url: String,
}

/// Finds the tracker that `input` belongs to and extracts the canonical issue ID.
///
/// `trackers` are all trackers of one project, at most one of them flagged as default.
pub fn resolve<'a>(
    input: &str,
    trackers: &'a [Tracker],
) -> Result<(&'a Tracker, String), ResolveError> {
    resolve_kind(input, trackers).map_err(|kind| ResolveError {
        kind,
        input: input.to_owned(),
        trackers: trackers.to_vec(),
    })
}

fn resolve_kind<'a>(
    input: &str,
    trackers: &'a [Tracker],
) -> Result<(&'a Tracker, String), ResolveErrorKind> {
    if trackers.is_empty() {
        return Err(ResolveErrorKind::NoTrackers);
    }

    let is_url = input.starts_with("http://") || input.starts_with("https://");
    if !is_url && let Some((name, rest)) = input.split_once(':') {
        let tracker = trackers
            .iter()
            .find(|tracker| tracker.name == name)
            .ok_or_else(|| ResolveErrorKind::UnknownPrefix(name.to_owned()))?;
        if tracker.id_regex.is_none() {
            return Err(ResolveErrorKind::Retired(name.to_owned()));
        }
        let id = tracker.match_id(rest)?.ok_or(ResolveErrorKind::NoMatch)?;
        return Ok((tracker, id));
    }

    let mut matches = Vec::new();
    for tracker in trackers {
        if let Some(id) = tracker.match_id(input)? {
            matches.push((tracker, id));
        }
    }

    if let Some(index) = matches.iter().position(|(tracker, _)| tracker.is_default) {
        return Ok(matches.swap_remove(index));
    }
    match matches.len() {
        0 => Err(ResolveErrorKind::NoMatch),
        1 => Ok(matches.remove(0)),
        _ => Err(ResolveErrorKind::Ambiguous(
            matches
                .iter()
                .map(|(tracker, _)| tracker.name.clone())
                .collect(),
        )),
    }
}

/// Fills the tracker's display and URL templates with a canonical issue ID.
pub fn render(tracker: &Tracker, id: &str) -> RenderedIssue {
    RenderedIssue {
        text: tracker.display_template.replace(ID_PLACEHOLDER, id),
        url: tracker.url_template.replace(ID_PLACEHOLDER, id),
    }
}

/// Checks a tracker definition before it's saved.
///
/// Name uniqueness within the project is up to the caller.
pub fn validate(tracker: &Tracker) -> Result<(), ValidateError> {
    if tracker.name.is_empty() {
        return Err(ValidateError::EmptyName);
    }
    if tracker.name.contains(':') {
        return Err(ValidateError::NameContainsColon);
    }
    if !tracker.url_template.contains(ID_PLACEHOLDER) {
        return Err(ValidateError::UrlTemplateWithoutId);
    }
    if let Some(id_regex) = &tracker.id_regex {
        compile_id_regex(id_regex).map_err(ValidateError::InvalidRegex)?;
    } else if tracker.is_default {
        return Err(ValidateError::RetiredDefault);
    }
    Ok(())
}

/// Whether the tracker's regex still accepts a stored canonical ID and extracts that same ID
/// from it. A retired tracker or an invalid regex accepts nothing.
pub fn matches_stored_id(tracker: &Tracker, id: &str) -> bool {
    matches!(tracker.match_id(id), Ok(Some(matched)) if matched == id)
}

/// Compiles a user regex so that it only matches the whole input.
fn compile_id_regex(id_regex: &str) -> Result<Regex, regex::Error> {
    // Compiled on its own first: a regex with unbalanced parentheses, like `a)|(b`, could
    // otherwise become valid inside the group and escape the anchors
    Regex::new(id_regex)?;
    Regex::new(&format!(r"\A(?:{id_regex})\z"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINEAR_REGEX: &str =
        r"(?i)(?:https://linear\.app/acme/issue/)?([a-z][a-z0-9]*-\d+)(?:/.*)?";

    fn tracker(name: &str, id_regex: Option<&str>) -> Tracker {
        Tracker::new(
            name.to_owned(),
            format!("https://{name}.test/{{id}}"),
            id_regex.map(str::to_owned),
            None,
        )
    }

    fn default_tracker(name: &str, id_regex: Option<&str>) -> Tracker {
        Tracker {
            is_default: true,
            ..tracker(name, id_regex)
        }
    }

    fn github() -> Tracker {
        Tracker {
            is_default: true,
            ..Tracker::new(
                "github".to_owned(),
                "https://github.com/acme/app/issues/{id}".to_owned(),
                Some(r"#?(\d+)".to_owned()),
                Some("[#{id}]".to_owned()),
            )
        }
    }

    type Expected<'a> = Result<(&'a str, &'a str), ResolveErrorKind>;

    fn assert_resolves(trackers: &[Tracker], data: &[(&str, Expected)]) {
        for (input, expected) in data {
            let resolved = resolve(input, trackers);
            let actual = match &resolved {
                Ok((tracker, id)) => Ok((tracker.name.as_str(), id.as_str())),
                Err(error) => {
                    assert_eq!(error.input, *input);
                    assert_eq!(error.trackers, trackers);
                    Err(error.kind.clone())
                }
            };
            assert_eq!(actual, *expected, "input: {input:?}");
        }
    }

    fn unknown(name: &str) -> Expected<'static> {
        Err(ResolveErrorKind::UnknownPrefix(name.to_owned()))
    }

    fn retired(name: &str) -> Expected<'static> {
        Err(ResolveErrorKind::Retired(name.to_owned()))
    }

    fn ambiguous(names: &[&str]) -> Expected<'static> {
        Err(ResolveErrorKind::Ambiguous(
            names.iter().map(|name| name.to_string()).collect(),
        ))
    }

    #[test]
    fn resolve_routes_to_matching_tracker() {
        let trackers = [
            tracker("linear", Some(LINEAR_REGEX)),
            github(),
            tracker("old", None),
        ];
        let data = [
            // Default tracker
            ("123", Ok(("github", "123"))),
            ("#123", Ok(("github", "123"))),
            // Only a non-default tracker matches
            ("ENG-123", Ok(("linear", "ENG-123"))),
            ("eng-123", Ok(("linear", "ENG-123"))),
            // URLs skip prefix detection
            (
                "https://linear.app/acme/issue/ENG-123",
                Ok(("linear", "ENG-123")),
            ),
            (
                "https://linear.app/acme/issue/eng-123/some-title",
                Ok(("linear", "ENG-123")),
            ),
            ("https://other.test/123", Err(ResolveErrorKind::NoMatch)),
            ("http://other.test/123", Err(ResolveErrorKind::NoMatch)),
            // Explicit prefix
            ("linear:eng-123", Ok(("linear", "ENG-123"))),
            (
                "linear:https://linear.app/acme/issue/ENG-123",
                Ok(("linear", "ENG-123")),
            ),
            ("github:#123", Ok(("github", "123"))),
            ("linear:123", Err(ResolveErrorKind::NoMatch)),
            ("linear:", Err(ResolveErrorKind::NoMatch)),
            ("jira:ENG-123", unknown("jira")),
            ("Linear:ENG-123", unknown("Linear")),
            (":123", unknown("")),
            ("old:123", retired("old")),
            // The regex must match the whole input
            ("123abc", Err(ResolveErrorKind::NoMatch)),
            ("abc 123", Err(ResolveErrorKind::NoMatch)),
            ("123\n", Err(ResolveErrorKind::NoMatch)),
            ("", Err(ResolveErrorKind::NoMatch)),
        ];
        assert_resolves(&trackers, &data);
    }

    #[test]
    fn resolve_several_matches() {
        let trackers = [
            tracker("a", Some(r"\d+")),
            tracker("b", Some(r"\d+|X-\d+")),
            default_tracker("main", Some(r"\d\d")),
            tracker("old", None),
        ];
        let data = [
            ("12", Ok(("main", "12"))),
            ("123", ambiguous(&["a", "b"])),
            ("b:123", Ok(("b", "123"))),
            ("a:12", Ok(("a", "12"))),
            ("X-1", Ok(("b", "X-1"))),
        ];
        assert_resolves(&trackers, &data);
    }

    #[test]
    fn resolve_without_default() {
        let trackers = [tracker("a", Some(r"\d+")), tracker("b", Some(r"\d\d"))];
        let data = [
            ("123", Ok(("a", "123"))),
            ("12", ambiguous(&["a", "b"])),
            ("x", Err(ResolveErrorKind::NoMatch)),
        ];
        assert_resolves(&trackers, &data);
    }

    #[test]
    fn resolve_without_active_trackers() {
        let data = [
            ("123", Err(ResolveErrorKind::NoTrackers)),
            ("old:123", Err(ResolveErrorKind::NoTrackers)),
            ("https://old.test/123", Err(ResolveErrorKind::NoTrackers)),
        ];
        assert_resolves(&[], &data);

        let data = [
            ("123", Err(ResolveErrorKind::NoMatch)),
            ("old:123", retired("old")),
        ];
        assert_resolves(&[tracker("old", None)], &data);
    }

    #[test]
    fn resolve_regex_semantics() {
        let data = [
            // No capture group, the whole match is the ID
            (r"#\d+", "#12", Some("#12")),
            // No group took part in the match
            (r"#(\d+)|[a-z]+", "abc", Some("ABC")),
            // The first group that took part is the ID
            (r"#(\d+)|\[(\d+)\]", "[12]", Some("12")),
            // Only the first group that took part is used
            (r"(\w+)-(\d+)", "a-1", Some("A")),
            // Anchors apply to every alternative
            (r"a|ab", "ab", Some("AB")),
            (r"a|b", "ab", None),
            (r"(?m)^a$", "a\nb", None),
            // No flags are added
            (r"[A-Z]+", "abc", None),
            // An empty ID is never accepted
            (r"\d*", "", None),
            (r"#(\d*)", "#", None),
            // Even when a later group isn't empty
            (r"(\d*)(\d+)", "5", None),
        ];
        for (id_regex, input, expected) in data {
            let trackers = [tracker("t", Some(id_regex))];
            let expected = expected
                .map(|id| ("t", id))
                .ok_or(ResolveErrorKind::NoMatch);
            assert_resolves(&trackers, &[(input, expected)]);
        }
    }

    #[test]
    fn resolve_alternatives_with_own_groups() {
        // Each form of a GitHub issue has its own branch and capture group
        let id_regex = r"(?i)https://github\.com/acme/app/(?:issues|pull)/(\d+)(?:[/?#].*)?|\[#(\d+)\]|#?(\d+)";
        let trackers = [default_tracker("github", Some(id_regex))];
        let data = [
            ("123", Ok(("github", "123"))),
            ("#123", Ok(("github", "123"))),
            ("[#123]", Ok(("github", "123"))),
            (
                "https://github.com/acme/app/issues/123",
                Ok(("github", "123")),
            ),
            (
                "https://github.com/Acme/App/pull/123/files",
                Ok(("github", "123")),
            ),
            (
                "https://github.com/acme/app/issues/123#issuecomment-9",
                Ok(("github", "123")),
            ),
            // Brackets come in pairs, and only URLs take trailing text
            ("[123]", Err(ResolveErrorKind::NoMatch)),
            ("[#123", Err(ResolveErrorKind::NoMatch)),
            ("#123]", Err(ResolveErrorKind::NoMatch)),
            ("123/foo", Err(ResolveErrorKind::NoMatch)),
            (
                "https://github.com/other/app/issues/123",
                Err(ResolveErrorKind::NoMatch),
            ),
        ];
        assert_resolves(&trackers, &data);
    }

    #[test]
    fn resolve_reports_invalid_stored_regex() {
        let trackers = [tracker("broken", Some("(")), github()];
        for input in ["123", "broken:123"] {
            let error = resolve(input, &trackers).unwrap_err();
            assert!(
                matches!(&error.kind, ResolveErrorKind::InvalidRegex { tracker, .. } if tracker == "broken"),
                "input: {input:?}, error: {error:?}"
            );
        }
        assert!(resolve("github:123", &trackers).is_ok());
    }

    #[test]
    fn render_issue() {
        let data = [
            (
                github(),
                "123",
                "[#123]",
                "https://github.com/acme/app/issues/123",
            ),
            // Display template defaults to `{id}`
            (
                tracker("linear", Some(LINEAR_REGEX)),
                "ENG-123",
                "ENG-123",
                "https://linear.test/ENG-123",
            ),
            // Retired trackers still render
            (tracker("old", None), "1", "1", "https://old.test/1"),
        ];
        for (tracker, id, text, url) in data {
            let rendered = render(&tracker, id);
            assert_eq!(rendered.text, text);
            assert_eq!(rendered.url, url);
        }
    }

    #[test]
    fn validate_tracker() {
        let url = "https://x.test/{id}";
        let data = [
            ("github", url, Some(r"#?(\d+)"), "ok"),
            ("linear", url, Some(LINEAR_REGEX), "ok"),
            ("retired", url, None, "ok"),
            ("a:b", url, Some(r"\d+"), "name"),
            ("", url, Some(r"\d+"), "empty"),
            ("a", "https://x.test/", Some(r"\d+"), "url"),
            ("a", "https://x.test/{ID}", None, "url"),
            ("a", url, Some("("), "regex"),
            ("a", url, Some("a)|(b"), "regex"),
        ];
        for (name, url_template, id_regex, expected) in data {
            let tracker = Tracker {
                url_template: url_template.to_owned(),
                ..tracker(name, id_regex)
            };
            let actual = match validate(&tracker) {
                Ok(()) => "ok",
                Err(ValidateError::EmptyName) => "empty",
                Err(ValidateError::NameContainsColon) => "name",
                Err(ValidateError::UrlTemplateWithoutId) => "url",
                Err(ValidateError::InvalidRegex(_)) => "regex",
                Err(ValidateError::RetiredDefault) => "retired default",
            };
            assert_eq!(actual, expected, "tracker: {tracker:?}");
        }

        assert_eq!(validate(&default_tracker("a", Some(r"\d+"))), Ok(()));
        assert_eq!(
            validate(&default_tracker("a", None)),
            Err(ValidateError::RetiredDefault)
        );
    }

    #[test]
    fn stored_id_matching() {
        let data = [
            (Some(r"#?(\d+)"), "123", true),
            (Some(LINEAR_REGEX), "ENG-123", true),
            (Some(r"[a-z]+-\d+"), "ENG-123", false),
            (Some(r"(?i)[a-z]+-\d+"), "ENG-123", true),
            (Some(r"\d+"), "ENG-123", false),
            // Matches, but extracts a different ID
            (Some(r"(\d)\d*"), "123", false),
            (Some(r"ENG-(\d+)"), "ENG-123", false),
            (Some(r"#(\d+)|(\d)\d*"), "123", false),
            // Same extraction as resolve: the first group that took part
            (Some(r"\[#(\d+)\]|#?(\d+)"), "123", true),
            (Some("("), "123", false),
            (None, "123", false),
        ];
        for (id_regex, id, expected) in data {
            let tracker = tracker("t", id_regex);
            assert_eq!(
                matches_stored_id(&tracker, id),
                expected,
                "regex: {id_regex:?}, id: {id}"
            );
        }
    }
}
