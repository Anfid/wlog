use std::io::IsTerminal;

use crate::issues::{self, Issue};
use crate::projects::{Project, ProjectId};
use crate::schema::{tasks, trackers};
use crate::trackers::{DbTracker, ProjectTrackers, TrackerId};
use crate::utils::{prompt, prompt_opt, yn_prompt};
use diesel::deserialize::{FromSql, FromSqlRow};
use diesel::dsl::AsSelect;
use diesel::expression::AsExpression;
use diesel::prelude::*;
use diesel::serialize::ToSql;
use diesel::sqlite::Sqlite;
use eyre::Result;
use owo_colors::OwoColorize;

#[derive(Debug, Eq, PartialEq, Hash, AsExpression, FromSqlRow)]
#[diesel(sql_type = diesel::sql_types::Integer)]
pub struct TaskId(pub i32);

#[derive(Debug)]
pub struct Task {
    pub id: TaskId,
    pub name: String,
    pub issue: Option<Issue>,
}

/// Task columns, loaded together with the task's tracker into a [`Task`]
#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = crate::schema::tasks)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct DbTask {
    id: TaskId,
    name: String,
    issue: Option<String>,
}

/// Selection for `tasks LEFT JOIN trackers` that converts into a [`Task`]
pub fn task_select() -> (
    AsSelect<DbTask, Sqlite>,
    AsSelect<Option<DbTracker>, Sqlite>,
) {
    (DbTask::as_select(), Option::<DbTracker>::as_select())
}

impl TryFrom<(DbTask, Option<DbTracker>)> for Task {
    type Error = eyre::Report;

    fn try_from((task, tracker): (DbTask, Option<DbTracker>)) -> Result<Self> {
        let issue = Issue::from_columns(task.issue, tracker)
            .map_err(|e| eyre::eyre!("Task {} is corrupted: {e}", task.id.0))?;
        Ok(Task {
            id: task.id,
            name: task.name,
            issue,
        })
    }
}

pub fn get_or_create_interactive(
    conn: &mut SqliteConnection,
    project: &Project,
    issue: Option<Issue>,
    name: Option<&str>,
) -> Result<TaskId> {
    let project_id = project.id;
    match (issue, name) {
        (None, None) => create_interactive(conn, project, None),
        (None, Some(name)) => {
            if let Some(task) = get_by_name(conn, project_id, name)? {
                Ok(task)
            } else {
                new_task(conn, NewTask::new(project_id, name, None))
            }
        }
        (Some(issue), None) => {
            if let Some(task) = get_by_issue(conn, project_id, &issue)? {
                Ok(task)
            } else {
                create_interactive(conn, project, Some(issue))
            }
        }
        (Some(issue), Some(name)) => {
            let task = tasks::table
                .select(tasks::id)
                .filter(tasks::project_id.eq(project_id.0))
                .filter(tasks::tracker_id.eq(issue.tracker_id))
                .filter(tasks::issue.eq(&issue.id))
                .filter(tasks::name.eq(name))
                .first(conn)
                .optional()?;
            if let Some(task) = task {
                Ok(TaskId(task))
            } else {
                new_task(conn, NewTask::new(project_id, name, Some(&issue)))
            }
        }
    }
}

pub fn create_interactive(
    conn: &mut SqliteConnection,
    project: &Project,
    issue: Option<Issue>,
) -> Result<TaskId> {
    let task_name: String = prompt("Task name")?;
    let issue = match issue {
        Some(issue) => Some(issue),
        None => match prompt_opt::<String>("Issue")? {
            Some(input) => {
                let trackers = ProjectTrackers::load(conn, project.id)?;
                Some(issues::parse(&input, &trackers)?)
            }
            None => None,
        },
    };

    let issue_confirm = issue
        .as_ref()
        .map(|issue| format!("issue {}", issues::render(issue).text))
        .unwrap_or_else(|| String::from("no issue"));
    if yn_prompt(&format!(
        "Create a new task with {issue_confirm} and name \"{task_name}\"?"
    ))? {
        new_task(conn, NewTask::new(project.id, &task_name, issue.as_ref()))
    } else {
        eyre::bail!("A task wasn't created")
    }
}

pub fn list(conn: &mut SqliteConnection, project: &Project) -> Result<()> {
    let tasks = get_all(conn, project.id, None)?;
    print_task_list(&tasks);
    Ok(())
}

pub fn search_interactive(conn: &mut SqliteConnection, project: &Project) -> Result<()> {
    let tasks = get_all(conn, project.id, None)?;

    let out = pick_task_list(tasks).unwrap();
    println!("{out:?}");

    Ok(())
}

pub fn search(conn: &mut SqliteConnection, project: &Project, query: String) -> Result<()> {
    let mut query = query
        .replace("\\", "\\\\")
        .replace("%", "\\%")
        .replace("_", "\\_");
    query.insert(0, '%');
    query.push('%');

    let tasks = get_all(conn, project.id, Some(&query))?;
    print_task_list(&tasks);

    Ok(())
}

/// `issue` is `Some(None)` to remove the task's issue
pub fn update(
    conn: &mut SqliteConnection,
    project: &Project,
    id: TaskId,
    name: Option<&str>,
    issue: Option<Option<Issue>>,
) -> Result<()> {
    if let Some(Some(_)) = issue {
        // The issue was resolved against this project's trackers
        let in_project: bool = diesel::select(diesel::dsl::exists(
            tasks::table
                .find(id.0)
                .filter(tasks::project_id.eq(project.id.0)),
        ))
        .get_result(conn)?;
        if !in_project {
            eyre::bail!("Task {} doesn't belong to the default project", id.0);
        }
    }

    let changes = TaskUpdate {
        name,
        tracker_id: issue
            .as_ref()
            .map(|issue| issue.as_ref().map(|issue| issue.tracker_id)),
        issue: issue
            .as_ref()
            .map(|issue| issue.as_ref().map(|issue| issue.id.as_str())),
    };
    let updated = diesel::update(tasks::table.find(id.0))
        .set(changes)
        .execute(conn)?;
    if updated == 0 {
        eyre::bail!("Task {} doesn't exist", id.0);
    }

    let task: Task = tasks::table
        .find(id.0)
        .left_join(trackers::table)
        .select(task_select())
        .get_result::<(DbTask, Option<DbTracker>)>(conn)?
        .try_into()?;

    eprintln!("{} Task has been updated", "Success:".green().bold());
    print_task_list(&[task]);

    Ok(())
}

pub fn new_task(conn: &mut SqliteConnection, new_task: NewTask) -> Result<TaskId> {
    diesel::insert_into(tasks::table)
        .values(&new_task)
        .returning(tasks::id)
        .get_result::<i32>(conn)
        .map(TaskId)
        .map_err(Into::into)
}

/// Tasks of the project, optionally filtered by a `LIKE` pattern on the name
fn get_all(
    conn: &mut SqliteConnection,
    project: ProjectId,
    name_like: Option<&str>,
) -> Result<Vec<Task>> {
    let mut query = tasks::table
        .left_join(trackers::table)
        .filter(tasks::project_id.eq(project.0))
        .select(task_select())
        .into_boxed();
    if let Some(pattern) = name_like {
        query = query.filter(tasks::name.like(pattern));
    }
    query
        .load_iter::<(DbTask, Option<DbTracker>), _>(conn)?
        .map(|row| row?.try_into())
        .collect()
}

fn get_by_issue(
    conn: &mut SqliteConnection,
    project: ProjectId,
    issue: &Issue,
) -> Result<Option<TaskId>> {
    tasks::table
        .select(tasks::id)
        .filter(tasks::project_id.eq(project.0))
        .filter(tasks::tracker_id.eq(issue.tracker_id))
        .filter(tasks::issue.eq(&issue.id))
        .first(conn)
        .map(TaskId)
        .optional()
        .map_err(Into::into)
}

fn get_by_name(
    conn: &mut SqliteConnection,
    project: ProjectId,
    name: &str,
) -> Result<Option<TaskId>> {
    tasks::table
        .select(tasks::id)
        .filter(tasks::project_id.eq(project.0))
        .filter(tasks::name.eq(name))
        .first(conn)
        .map(TaskId)
        .optional()
        .map_err(Into::into)
}

fn print_task_list(tasks: &[Task]) {
    let hyperlink = std::io::stdout().is_terminal();
    let mut table = comfy_table::Table::new();
    table.load_preset(crate::utils::TABLE_STYLE);
    table.set_header(["ID", "Issue", "Name"]);
    table.add_rows(tasks.iter().map(|task| {
        [
            task.id.0.to_string(),
            issues::table_cell(task.issue.as_ref(), hyperlink),
            task.name.clone(),
        ]
    }));
    println!("{table}");
}

fn pick_task_list(tasks: Vec<Task>) -> eyre::Result<skim::SkimOutput> {
    let items = tasks.iter().map(picker_text);
    skim::Skim::run_items(skim::SkimOptions::default(), items)
}

fn picker_text(task: &Task) -> String {
    match &task.issue {
        Some(issue) => format!(
            "{} - {} {}",
            task.id.0,
            issues::render(issue).text,
            task.name
        ),
        None => format!("{} - {}", task.id.0, task.name),
    }
}

/// Issue and tracker are changed together, `Some(None)` clears both
#[derive(Debug, AsChangeset)]
#[diesel(table_name = crate::schema::tasks)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
struct TaskUpdate<'a> {
    name: Option<&'a str>,
    tracker_id: Option<Option<TrackerId>>,
    issue: Option<Option<&'a str>>,
}

#[derive(Insertable)]
#[diesel(table_name = crate::schema::tasks)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct NewTask<'a> {
    project_id: ProjectId,
    name: &'a str,
    tracker_id: Option<TrackerId>,
    issue: Option<&'a str>,
}

impl<'a> NewTask<'a> {
    pub fn new(project_id: ProjectId, name: &'a str, issue: Option<&'a Issue>) -> Self {
        Self {
            project_id,
            name,
            tracker_id: issue.map(|issue| issue.tracker_id),
            issue: issue.map(|issue| issue.id.as_str()),
        }
    }
}

impl FromSql<diesel::sql_types::Integer, Sqlite> for TaskId {
    fn from_sql(
        bytes: <Sqlite as diesel::backend::Backend>::RawValue<'_>,
    ) -> diesel::deserialize::Result<Self> {
        <i32 as FromSql<diesel::sql_types::Integer, Sqlite>>::from_sql(bytes).map(TaskId)
    }
}

impl ToSql<diesel::sql_types::Integer, Sqlite> for TaskId {
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, Sqlite>,
    ) -> diesel::serialize::Result {
        <i32 as ToSql<diesel::sql_types::Integer, Sqlite>>::to_sql(&self.0, out)
    }
}
