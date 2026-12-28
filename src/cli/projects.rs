use super::common::{date_value_parser, weekday_value_parser};
use crate::schedule::{ScheduleLog, WeekBasedSchedule};
use crate::issue_resolver::Tracker;
use crate::{Config, data, projects, schedule, trackers};
use clap::Subcommand;
use eyre::{Result, bail};
use owo_colors::OwoColorize;
use time::{Date, Weekday};

#[derive(Debug, Subcommand)]
pub enum ProjectCmd {
    /// Create a new project
    Create,
    /// List all existing projects
    List,
    /// Pick a default project
    Default,
    /// Manage issue trackers of the default project
    #[command(subcommand)]
    Tracker(TrackerCmd),
}

#[derive(Debug, Subcommand)]
pub enum TrackerCmd {
    /// Add an issue tracker
    Add {
        /// Unique within the project, used as the `<name>:` prefix of issue input
        name: String,
        /// Issue URL template, `{id}` is replaced with the issue ID
        #[arg(long)]
        url: String,
        /// Regex that must match the whole issue input. Capture group 1, if any, is the
        /// issue ID. Without it the tracker is retired and accepts no input
        #[arg(long)]
        id: Option<String>,
        /// Issue display template [default: {id}]
        #[arg(long)]
        display: Option<String>,
        /// Make this the default tracker, replacing the previous one
        #[arg(long)]
        default: bool,
    },
    /// List issue trackers
    List,
}

#[derive(Debug, Subcommand)]
pub enum ScheduleCmd {
    /// Show current schedule
    Show {
        #[clap(long, value_parser = date_value_parser)]
        for_date: Option<Date>,
    },
    /// Set current schedule
    Set {
        /// Set weekly schedule
        #[clap(long, value_parser = weekday_value_parser, value_delimiter = ',', num_args=1..=7)]
        weekdays: Vec<Weekday>,
        /// Time log entries must be added for exact dates
        #[clap(long)]
        rigid: bool,
    },
}

impl ProjectCmd {
    pub fn dispatch(self) -> Result<()> {
        let config = Config::read()?.unwrap_or_default();
        let mut conn = data::open(config.data_path.as_ref())?;

        match self {
            ProjectCmd::Create => {
                projects::create_interactive(&mut conn)?;
                Ok(())
            }
            ProjectCmd::List => projects::list_all(&mut conn),
            ProjectCmd::Default => projects::set_default_interactive(&mut conn),
            ProjectCmd::Tracker(cmd) => {
                let project = projects::get_default_or_create_interactive(&mut conn)?;
                cmd.dispatch(&mut conn, project.id)
            }
        }
    }
}

impl TrackerCmd {
    fn dispatch(
        self,
        conn: &mut diesel::SqliteConnection,
        project: projects::ProjectId,
    ) -> Result<()> {
        match self {
            TrackerCmd::Add {
                name,
                url,
                id,
                display,
                default,
            } => {
                let retired = id.is_none();
                let tracker = Tracker {
                    is_default: default,
                    ..Tracker::new(name, url, id, display)
                };
                trackers::add(conn, project, &tracker)?;
                eprintln!(
                    "{} Tracker '{}' added",
                    "Success:".green().bold(),
                    tracker.name
                );
                if retired {
                    eprintln!(
                        "{} The tracker has no ID regex, so it's retired and accepts no issues",
                        "Warning:".yellow().bold()
                    );
                }
                Ok(())
            }
            TrackerCmd::List => trackers::list(conn, project),
        }
    }
}

impl ScheduleCmd {
    pub fn dispatch(self) -> Result<()> {
        let config = Config::read()?.unwrap_or_default();
        let mut conn = data::open(config.data_path.as_ref())?;
        let project = projects::get_default_or_create_interactive(&mut conn)?;

        match self {
            ScheduleCmd::Show { for_date } => {
                if let Some(date) = for_date {
                    if let Some(bitmap) = schedule::get_log(&mut conn, project.id, date)? {
                        print_calendar(date, bitmap);
                        Ok(())
                    } else {
                        bail!("No results")
                    }
                } else if let Some(result) = schedule::get(&mut conn, project.id)? {
                    println!("Active schedule:");
                    println!(
                        "{}",
                        result
                            .to_weekdays()
                            .into_iter()
                            .map(|weekday| weekday.to_string())
                            .collect::<Vec<String>>()
                            .join(", ")
                    );
                    println!("Flexible: {}", result.is_flexible());
                    Ok(())
                } else {
                    bail!("No results")
                }
            }
            ScheduleCmd::Set { weekdays, rigid } => schedule::set(
                &mut conn,
                project.id,
                WeekBasedSchedule::new(&weekdays, !rigid),
            ),
        }
    }
}

pub fn print_calendar(date: time::Date, schedule: ScheduleLog) {
    let date = date.replace_day(1).unwrap();
    let weekday_ord = date.weekday().number_days_from_monday();
    println!(" Mo Tu We Th Fr Sa Su");
    print!("{: <1$}", "", weekday_ord as usize * 3);
    for i in 1..=time::util::days_in_month(date.month(), date.year()) {
        if (weekday_ord + i) % 7 == 1 && i != 0 {
            println!();
        }
        let style = if schedule.is_workday(i) {
            owo_colors::Style::new().bold()
        } else {
            owo_colors::Style::new().red()
        };
        print!(" {: >2}", i.style(style));
    }
    println!()
}
