use super::common::{date_value_parser, weekday_value_parser};
use crate::issue_resolver::Tracker;
use crate::schedule::{ScheduleLog, WeekBasedSchedule};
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
        /// Regex that must match the whole issue input. The first capture group that took part
        /// in the match is the issue ID, or the whole match if none did; use `(?:...)` for
        /// other groups. Without it the tracker is retired and accepts no input
        #[arg(long, value_name = "REGEX")]
        id_regex: Option<String>,
        /// Issue display template [default: {id}]
        #[arg(long)]
        display: Option<String>,
        /// Make this the default tracker, replacing the previous one
        #[arg(long)]
        default: bool,
    },
    /// List issue trackers
    List,
    /// Change an issue tracker. Tasks are never changed, so a new URL template changes the
    /// links of all the tracker's issues
    Edit {
        /// Current name of the tracker
        name: String,
        /// New name
        #[arg(long = "name", value_name = "NAME")]
        new_name: Option<String>,
        /// New issue URL template, `{id}` is replaced with the issue ID
        #[arg(long)]
        url: Option<String>,
        /// New ID regex. An empty regex retires the tracker, a regex on a retired tracker
        /// makes it active again
        #[arg(long, value_name = "REGEX", conflicts_with = "retire")]
        id_regex: Option<String>,
        /// New issue display template
        #[arg(long)]
        display: Option<String>,
        /// Make this the default tracker, replacing the previous one
        #[arg(long)]
        default: bool,
        /// Retire the tracker: it accepts no new issues, but its tasks still show and link
        #[arg(long)]
        retire: bool,
    },
    /// Make an issue tracker the default, replacing the previous one
    Default { name: String },
    /// Remove an issue tracker that no task links to
    Remove { name: String },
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
                id_regex,
                display,
                default,
            } => {
                let retired = id_regex.is_none();
                let tracker = Tracker {
                    is_default: default,
                    ..Tracker::new(name, url, id_regex, display)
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
            TrackerCmd::Edit {
                name,
                new_name,
                url,
                id_regex,
                display,
                default,
                retire,
            } => {
                let changes = trackers::TrackerChanges {
                    name: new_name,
                    url_template: url,
                    id_regex: if retire {
                        Some(None)
                    } else {
                        id_regex.map(|id_regex| Some(id_regex).filter(|r| !r.is_empty()))
                    },
                    display_template: display,
                    make_default: default,
                };
                if changes.name.is_none()
                    && changes.url_template.is_none()
                    && changes.id_regex.is_none()
                    && changes.display_template.is_none()
                    && !changes.make_default
                {
                    bail!("Nothing to change, pass at least one option");
                }
                let new_name = changes.name.clone().unwrap_or(name.clone());
                let outcome = trackers::edit(conn, project, &name, changes)?;
                eprintln!("{} Tracker '{}' updated", "Success:".green().bold(), name);
                print_edit_warnings(&new_name, &outcome);
                Ok(())
            }
            TrackerCmd::Default { name } => {
                let changes = trackers::TrackerChanges {
                    make_default: true,
                    ..Default::default()
                };
                trackers::edit(conn, project, &name, changes)?;
                eprintln!(
                    "{} Tracker '{}' is now the default",
                    "Success:".green().bold(),
                    name
                );
                Ok(())
            }
            TrackerCmd::Remove { name } => {
                let was_default = trackers::remove(conn, project, &name)?;
                eprintln!("{} Tracker '{}' removed", "Success:".green().bold(), name);
                if was_default {
                    print_no_default_warning();
                }
                Ok(())
            }
        }
    }
}

fn print_edit_warnings(name: &str, outcome: &trackers::EditOutcome) {
    if outcome.unmatched_ids > 0 {
        eprintln!(
            "{} {} stored issue ID(s) on tracker '{}' don't match the new ID regex",
            "Warning:".yellow().bold(),
            outcome.unmatched_ids,
            name
        );
    }
    if outcome.default_cleared {
        print_no_default_warning();
    }
}

fn print_no_default_warning() {
    eprintln!(
        "{} The project now has no default tracker",
        "Warning:".yellow().bold()
    );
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
