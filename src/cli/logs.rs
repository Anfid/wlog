use super::common::{DateArgGroup, PeriodArgGroup, duration_value_parser};
use crate::trackers::ProjectTrackers;
use crate::{Config, data, issues, log_entries, projects, tasks};
use clap::{Args, ValueEnum};
use eyre::Result;
use std::io::IsTerminal;
use time::{Duration, OffsetDateTime};

#[derive(Debug, Args)]
pub struct AddLogCmd {
    /// Duration in hours and minutes. Default unit is hours
    #[arg(short, long, value_parser = duration_value_parser)]
    time: Duration,
    /// Date
    #[clap(flatten)]
    date: DateArgGroup,
    /// Link an issue: an ID or URL accepted by one of the project's trackers,
    /// optionally prefixed with `<tracker>:`
    #[arg(short, long)]
    issue: Option<String>,
    /// Task name
    #[arg(long)]
    name: Option<String>,
}

#[derive(Debug, Args)]
pub struct ShowCmd {
    /// Group entries by
    #[arg(long, required = false, default_value = "day")]
    by: GroupBy,
    /// Output format
    #[arg(short, long, value_enum, default_value_t)]
    format: OutputFormat,
    /// Period
    #[clap(flatten)]
    period: PeriodArgGroup,
    /// Include comments in the output
    #[arg(short, long)]
    comments: bool,
}

#[derive(Debug, Default, Clone, Copy, ValueEnum)]
pub enum GroupBy {
    #[default]
    #[clap(alias("date"))]
    Day,
    #[clap(alias("issue"))]
    Task,
}

#[derive(Debug, Default, Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    /// Table when printing to a terminal, CSV otherwise
    #[default]
    Auto,
    /// Human-readable table
    Table,
    /// Delimited values without a header, using the number format of the system locale
    Csv,
}

impl OutputFormat {
    fn resolve(self, is_terminal: bool) -> log_entries::Format {
        match self {
            OutputFormat::Auto if is_terminal => log_entries::Format::Table,
            OutputFormat::Auto => log_entries::Format::Csv,
            OutputFormat::Table => log_entries::Format::Table,
            OutputFormat::Csv => log_entries::Format::Csv,
        }
    }
}

impl std::str::FromStr for GroupBy {
    type Err = &'static str;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        match s.to_lowercase().as_str() {
            "issue" => Ok(GroupBy::Task),
            "day" => Ok(GroupBy::Day),
            _ => Err("Unknown grouping"),
        }
    }
}

impl AddLogCmd {
    pub fn dispatch(self) -> Result<()> {
        let config = Config::read()?.unwrap_or_default();

        let mut conn = data::open(config.data_path.as_ref())?;

        let now = OffsetDateTime::now_local()?;
        let date = self.date.to_date(&config, now)?;
        let project = projects::get_default_or_create_interactive(&mut conn)?;

        let issue = match &self.issue {
            Some(input) => {
                let trackers = ProjectTrackers::load(&mut conn, project.id)?;
                Some(issues::parse(input, &trackers)?)
            }
            None => None,
        };

        let issue =
            tasks::get_or_create_interactive(&mut conn, &project, issue, self.name.as_deref())?;

        let entry = log_entries::LogEntry {
            date,
            duration: self.time,
            task: issue,
        };

        log_entries::add_log(&mut conn, project.id, entry)?;

        Ok(())
    }
}

impl ShowCmd {
    pub fn dispatch(self) -> Result<()> {
        let config = Config::read()?.unwrap_or_default();
        let mut conn = data::open(config.data_path.as_ref())?;

        let now = OffsetDateTime::now_local()?;
        let period = self.period.to_period(&config, now);

        let project = projects::get_default_or_create_interactive(&mut conn)?;

        let format = self.format.resolve(std::io::stdout().is_terminal());

        match self.by {
            GroupBy::Day => log_entries::show_by_day(
                &mut conn,
                &project,
                period.as_ref(),
                self.comments,
                format,
            ),
            GroupBy::Task => {
                log_entries::show_by_task(&mut conn, &project, period.as_ref(), format)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use log_entries::Format;

    #[test]
    fn output_format_resolution() {
        let data = [
            (OutputFormat::Auto, true, Format::Table),
            (OutputFormat::Auto, false, Format::Csv),
            (OutputFormat::Table, true, Format::Table),
            (OutputFormat::Table, false, Format::Table),
            (OutputFormat::Csv, true, Format::Csv),
            (OutputFormat::Csv, false, Format::Csv),
        ];
        for (format, is_terminal, expected) in data {
            assert_eq!(format.resolve(is_terminal), expected);
        }
    }
}
