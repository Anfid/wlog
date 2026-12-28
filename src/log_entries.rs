use crate::comments;
use crate::issues::{self, Issue};
use crate::projects::{Project, ProjectId};
use crate::schedule;
use crate::schema::log_entries;
use crate::schema::{tasks, trackers};
use crate::tasks::{DbTask, Task, TaskId, task_select};
use crate::trackers::DbTracker;
use crate::utils::csv_field;
use diesel::prelude::*;
use diesel::upsert::excluded;
use eyre::Result;
use std::io::IsTerminal;
use time::{Date, Duration};

#[derive(Debug)]
pub struct LogEntry {
    pub date: Date,
    pub task: TaskId,
    pub duration: Duration,
}

#[derive(Debug)]
pub struct LogEntryExpanded {
    pub task_id: TaskId,
    pub task_name: String,
    pub issue: Option<Issue>,
    pub date: Date,
    pub duration: Duration,
}

pub struct Period {
    pub from: Date,
    pub to: Date,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Table,
    Csv,
}

pub fn add_log(conn: &mut SqliteConnection, project: ProjectId, entry: LogEntry) -> Result<()> {
    schedule::log(conn, project, entry.date)?;
    new_log(conn, entry.into())
}

pub fn show_by_day(
    conn: &mut SqliteConnection,
    project: &Project,
    period: Option<&Period>,
    show_comments: bool,
    format: Format,
) -> Result<()> {
    let entries = get_by_day_expanded(conn, project.id, period)?;

    let comment_entries = if show_comments {
        comments::get_by_period(conn, project.id, period)?
    } else {
        Vec::new()
    };

    let rows = merge_entries_and_comments(&entries, &comment_entries);

    if format == Format::Csv {
        print!("{}", csv_by_day(&rows));
        return Ok(());
    }

    let mut table = comfy_table::Table::new();
    table.load_preset(crate::utils::TABLE_STYLE);
    table.set_header(["Date", "Weekday", "Issue", "Task", "Duration"]);
    table.add_rows(rows.iter().map(|row| {
        match row {
            DisplayRow::LogEntry(entry) => [
                entry.date.to_string(),
                entry.date.weekday().to_string(),
                fmt_issue_cell(entry),
                entry.task_name.clone(),
                entry.duration.to_string(),
            ],
            DisplayRow::Comment(comment) => [
                comment.date.to_string(),
                comment.date.weekday().to_string(),
                "-".to_string(),
                fmt_comment(comment),
                comment
                    .duration
                    .map(|d| d.to_string())
                    .unwrap_or_else(|| "-".to_string()),
            ],
        }
    }));

    println!("{table}");

    let total_duration = entries
        .iter()
        .fold(Duration::ZERO, |total, log| total + log.duration);
    eprintln!("Total: {}h", total_duration.whole_hours(),);

    Ok(())
}

pub fn show_by_task(
    conn: &mut SqliteConnection,
    project: &Project,
    period: Option<&Period>,
    format: Format,
) -> Result<()> {
    let entries = get_by_task_expanded(conn, project.id, period)?;
    let csv = csv_by_task(&entries);

    if format == Format::Csv {
        print!("{csv}");
        return Ok(());
    }

    let mut table = comfy_table::Table::new();
    table.load_preset(crate::utils::TABLE_STYLE);
    table.set_header(vec!["Issue", "Task", "Duration"]);
    table.add_rows(entries.iter().map(|entry| {
        [
            fmt_issue_cell(entry),
            entry.task_name.clone(),
            entry.duration.to_string(),
        ]
    }));
    println!("{table}");

    let mut clipboard = arboard::Clipboard::new().unwrap();
    clipboard.set_text(&csv).unwrap();

    Ok(())
}

/// Issue as shown in tables. Hyperlink escape codes are only emitted to a terminal
fn fmt_issue_cell(entry: &LogEntryExpanded) -> String {
    issues::table_cell(entry.issue.as_ref(), std::io::stdout().is_terminal())
}

fn fmt_comment(comment: &comments::CommentExpanded) -> String {
    format!("~ {} ~", comment.text)
}

/// Invoice format: `[#issue] Name;hours`, only whole hours are counted
fn csv_by_task(entries: &[LogEntryExpanded]) -> String {
    entries
        .iter()
        .map(|entry| {
            format!(
                "{};{}\n",
                csv_field(&csv_task(entry)),
                entry.duration.whole_hours()
            )
        })
        .collect()
}

/// `date;[#issue] Name;hours`, hours are decimal
fn csv_by_day(rows: &[DisplayRow]) -> String {
    rows.iter()
        .map(|row| {
            let (date, text, hours) = match row {
                DisplayRow::LogEntry(entry) => {
                    (entry.date, csv_task(entry), decimal_hours(entry.duration))
                }
                DisplayRow::Comment(comment) => (
                    comment.date,
                    fmt_comment(comment),
                    comment.duration.map(decimal_hours).unwrap_or_default(),
                ),
            };
            format!("{date};{};{hours}\n", csv_field(&text))
        })
        .collect()
}

fn csv_task(entry: &LogEntryExpanded) -> String {
    match &entry.issue {
        Some(issue) => format!("{} {}", issues::render(issue).text, entry.task_name),
        None => entry.task_name.clone(),
    }
}

/// Hours rounded to at most 2 decimal places, without trailing zeros
fn decimal_hours(duration: Duration) -> String {
    let hours = format!("{:.2}", duration.whole_minutes() as f64 / 60.0);
    hours
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

pub fn get_by_day_expanded(
    conn: &mut SqliteConnection,
    project: ProjectId,
    period: Option<&Period>,
) -> Result<Vec<LogEntryExpanded>> {
    let mut query = log_entries::table
        .inner_join(tasks::table.left_join(trackers::table))
        .filter(tasks::project_id.eq(project.0))
        .into_boxed();
    if let Some(period) = period {
        query = query
            .filter(log_entries::date.ge(period.from))
            .filter(log_entries::date.le(period.to));
    }
    query
        .select((DbLogEntry::as_select(), task_select()))
        .order_by(log_entries::date)
        .load_iter::<(DbLogEntry, (DbTask, Option<DbTracker>)), _>(conn)?
        .map(|row| {
            let (log, task) = row?;
            Ok(LogEntryExpanded::from((log, Task::try_from(task)?)))
        })
        .collect()
}

pub fn get_by_task_expanded(
    conn: &mut SqliteConnection,
    project: ProjectId,
    period: Option<&Period>,
) -> Result<Vec<LogEntryExpanded>> {
    let mut query = log_entries::table
        .inner_join(tasks::table.left_join(trackers::table))
        .filter(tasks::project_id.eq(project.0))
        .into_boxed();
    if let Some(period) = period {
        query = query
            .filter(log_entries::date.ge(period.from))
            .filter(log_entries::date.le(period.to));
    }
    query
        .select((DbLogEntry::as_select(), task_select()))
        .order_by(log_entries::date)
        .load_iter::<(DbLogEntry, (DbTask, Option<DbTracker>)), _>(conn)?
        .try_fold(Vec::<LogEntryExpanded>::new(), |mut acc, entry| {
            let (log, task) = entry?;
            let task = Task::try_from(task)?;
            if let Some(el) = acc.iter_mut().find(|el| el.task_id == log.task_id) {
                el.duration += Duration::minutes(log.duration_minutes as i64);
            } else {
                acc.push(LogEntryExpanded::from((log, task)))
            }
            Ok(acc)
        })
}

enum DisplayRow<'a> {
    LogEntry(&'a LogEntryExpanded),
    Comment(&'a comments::CommentExpanded),
}

fn merge_entries_and_comments<'a>(
    entries: &'a [LogEntryExpanded],
    comments: &'a [comments::CommentExpanded],
) -> Vec<DisplayRow<'a>> {
    let mut rows = Vec::with_capacity(entries.len() + comments.len());
    let mut ei = 0;
    let mut ci = 0;
    while ei < entries.len() && ci < comments.len() {
        if entries[ei].date <= comments[ci].date {
            rows.push(DisplayRow::LogEntry(&entries[ei]));
            ei += 1;
        } else {
            rows.push(DisplayRow::Comment(&comments[ci]));
            ci += 1;
        }
    }
    rows.extend(entries[ei..].iter().map(DisplayRow::LogEntry));
    rows.extend(comments[ci..].iter().map(DisplayRow::Comment));
    rows
}

fn new_log(conn: &mut SqliteConnection, entry: DbNewEntry) -> Result<()> {
    diesel::insert_into(log_entries::table)
        .values(entry)
        .on_conflict((log_entries::date, log_entries::task_id))
        .do_update()
        .set(
            log_entries::duration_minutes
                .eq(log_entries::duration_minutes + excluded(log_entries::duration_minutes)),
        )
        .execute(conn)?;
    Ok(())
}

#[derive(Debug, Queryable, Selectable)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
#[diesel(table_name = crate::schema::log_entries)]
#[diesel(belongs_to(crate::tasks::Task))]
struct DbLogEntry {
    date: time::Date,
    task_id: TaskId,
    duration_minutes: i32,
}

#[derive(Insertable)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
#[diesel(table_name = crate::schema::log_entries)]
struct DbNewEntry {
    date: time::Date,
    task_id: TaskId,
    duration_minutes: i32,
}

impl From<LogEntry> for DbNewEntry {
    fn from(value: LogEntry) -> Self {
        DbNewEntry {
            date: value.date,
            task_id: value.task,
            duration_minutes: value.duration.whole_minutes() as i32,
        }
    }
}

impl From<DbLogEntry> for LogEntry {
    fn from(value: DbLogEntry) -> Self {
        LogEntry {
            date: value.date,
            task: value.task_id,
            duration: Duration::minutes(value.duration_minutes as i64),
        }
    }
}

impl From<(DbLogEntry, Task)> for LogEntryExpanded {
    fn from((log, task): (DbLogEntry, Task)) -> Self {
        Self {
            task_id: task.id,
            task_name: task.name,
            issue: task.issue,
            date: log.date,
            duration: Duration::minutes(log.duration_minutes as i64),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::Month;

    use crate::issues::test_support::github_issue;

    fn entry(day: u8, issue: Option<&str>, name: &str, minutes: i64) -> LogEntryExpanded {
        LogEntryExpanded {
            task_id: TaskId(1),
            task_name: name.to_string(),
            issue: issue.map(github_issue),
            date: Date::from_calendar_date(2026, Month::December, day).unwrap(),
            duration: Duration::minutes(minutes),
        }
    }

    fn comment(day: u8, text: &str, minutes: Option<i64>) -> comments::CommentExpanded {
        comments::CommentExpanded {
            date: Date::from_calendar_date(2026, Month::December, day).unwrap(),
            text: text.to_string(),
            duration: minutes.map(Duration::minutes),
        }
    }

    #[test]
    fn by_task_csv() {
        let entries = [
            entry(1, Some("123"), "Name", 7 * 60 + 30),
            entry(1, None, "No issue, plain", 60),
            entry(1, Some("1"), "a;b", 60),
            entry(1, None, "say \"hi\"", 0),
        ];
        assert_eq!(
            csv_by_task(&entries),
            "[#123] Name;7\n\
             No issue, plain;1\n\
             \"[#1] a;b\";1\n\
             \"say \"\"hi\"\"\";0\n"
        );
        assert_eq!(csv_by_task(&[]), "");
    }

    #[test]
    fn by_day_csv() {
        let entries = [
            entry(1, Some("123"), "Name", 7 * 60 + 30),
            entry(3, None, "Other", 8 * 60),
        ];
        let comments = [comment(1, "text", Some(30)), comment(2, "two\nlines", None)];
        assert_eq!(
            csv_by_day(&merge_entries_and_comments(&entries, &comments)),
            "2026-12-01;[#123] Name;7.5\n\
             2026-12-01;~ text ~;0.5\n\
             2026-12-02;\"~ two\nlines ~\";\n\
             2026-12-03;Other;8\n"
        );
    }

    #[test]
    fn linear_csv() {
        let linear = crate::issue_resolver::Tracker::new(
            "linear".to_owned(),
            "https://linear.app/acme/issue/{id}".to_owned(),
            Some(r"(?i)([a-z][a-z0-9]*-\d+)".to_owned()),
            None,
        );
        let entries = [
            LogEntryExpanded {
                issue: Some(Issue {
                    tracker_id: crate::trackers::TrackerId(2),
                    tracker: linear,
                    id: "ENG-123".to_owned(),
                }),
                ..entry(1, None, "Name", 90)
            },
            entry(2, Some("7"), "Other", 60),
        ];
        assert_eq!(
            csv_by_task(&entries),
            "ENG-123 Name;1\n\
             [#7] Other;1\n"
        );
        assert_eq!(
            csv_by_day(&merge_entries_and_comments(&entries, &[])),
            "2026-12-01;ENG-123 Name;1.5\n\
             2026-12-02;[#7] Other;1\n"
        );
    }

    #[test]
    fn decimal_hours_format() {
        let data = [
            (0, "0"),
            (20, "0.33"),
            (30, "0.5"),
            (60, "1"),
            (75, "1.25"),
            (600, "10"),
            (6000, "100"),
        ];
        for (minutes, expected) in data {
            assert_eq!(decimal_hours(Duration::minutes(minutes)), expected);
        }
    }
}
