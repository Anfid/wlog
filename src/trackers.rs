//! Issue trackers as stored in the database

use crate::issue_resolver::{self, Tracker};
use crate::projects::ProjectId;
use crate::schema::{tasks, trackers};
use diesel::deserialize::{FromSql, FromSqlRow};
use diesel::expression::AsExpression;
use diesel::prelude::*;
use diesel::serialize::ToSql;
use diesel::sqlite::Sqlite;
use eyre::{Result, bail};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash, AsExpression, FromSqlRow)]
#[diesel(sql_type = diesel::sql_types::Integer)]
pub struct TrackerId(pub i32);

#[derive(Debug, Queryable, Selectable)]
#[diesel(table_name = crate::schema::trackers)]
#[diesel(check_for_backend(diesel::sqlite::Sqlite))]
pub struct DbTracker {
    pub id: TrackerId,
    name: String,
    url_template: String,
    id_regex: Option<String>,
    display_template: String,
    is_default: bool,
}

impl DbTracker {
    pub fn into_parts(self) -> (TrackerId, Tracker) {
        let tracker = Tracker {
            name: self.name,
            url_template: self.url_template,
            id_regex: self.id_regex,
            display_template: self.display_template,
            is_default: self.is_default,
        };
        (self.id, tracker)
    }
}

/// All trackers of one project
#[derive(Debug, Default)]
pub struct ProjectTrackers {
    ids: Vec<TrackerId>,
    /// Same order as `ids`
    trackers: Vec<Tracker>,
}

impl ProjectTrackers {
    pub fn load(conn: &mut SqliteConnection, project: ProjectId) -> Result<Self> {
        let rows = trackers::table
            .filter(trackers::project_id.eq(project.0))
            .order_by(trackers::id)
            .select(DbTracker::as_select())
            .load(conn)?;
        let (ids, trackers) = rows.into_iter().map(DbTracker::into_parts).unzip();
        Ok(Self { ids, trackers })
    }

    pub fn trackers(&self) -> &[Tracker] {
        &self.trackers
    }

    /// ID of a tracker borrowed from [`Self::trackers`]
    pub fn id_of(&self, tracker: &Tracker) -> TrackerId {
        let index = self
            .trackers
            .iter()
            .position(|t| std::ptr::eq(t, tracker))
            .expect("tracker belongs to this project");
        self.ids[index]
    }
}

/// Adds a tracker to a project. A new default replaces the previous one
pub fn add(conn: &mut SqliteConnection, project: ProjectId, tracker: &Tracker) -> Result<()> {
    issue_resolver::validate(tracker)?;
    conn.immediate_transaction(|conn| {
        let name_taken = diesel::select(diesel::dsl::exists(
            trackers::table
                .filter(trackers::project_id.eq(project.0))
                .filter(trackers::name.eq(&tracker.name)),
        ))
        .get_result(conn)?;
        if name_taken {
            bail!("Project already has a tracker named '{}'", tracker.name);
        }
        if tracker.is_default {
            diesel::update(trackers::table.filter(trackers::project_id.eq(project.0)))
                .set(trackers::is_default.eq(false))
                .execute(conn)?;
        }
        diesel::insert_into(trackers::table)
            .values((
                trackers::project_id.eq(project.0),
                trackers::name.eq(&tracker.name),
                trackers::url_template.eq(&tracker.url_template),
                trackers::id_regex.eq(&tracker.id_regex),
                trackers::display_template.eq(&tracker.display_template),
                trackers::is_default.eq(tracker.is_default),
            ))
            .execute(conn)?;
        Ok(())
    })
}

/// Changes to apply to a tracker. `None` leaves a field unchanged
#[derive(Debug, Default)]
pub struct TrackerChanges {
    pub name: Option<String>,
    pub url_template: Option<String>,
    /// `Some(None)` retires the tracker
    pub id_regex: Option<Option<String>>,
    pub display_template: Option<String>,
    pub make_default: bool,
}

#[derive(Debug)]
pub struct EditOutcome {
    /// Stored issue IDs on the tracker that a newly set regex no longer matches
    pub unmatched_ids: usize,
    /// The tracker was the default and was retired
    pub default_cleared: bool,
}

/// Finds a tracker of a project by name
fn find(
    conn: &mut SqliteConnection,
    project: ProjectId,
    name: &str,
) -> Result<(TrackerId, Tracker)> {
    let tracker = trackers::table
        .filter(trackers::project_id.eq(project.0))
        .filter(trackers::name.eq(name))
        .select(DbTracker::as_select())
        .first(conn)
        .optional()?;
    match tracker {
        Some(tracker) => Ok(tracker.into_parts()),
        None => bail!("Project has no tracker named '{name}'"),
    }
}

/// Edits a tracker of a project. Tasks are never changed.
///
/// Becoming the default replaces the previous default, and retiring the default leaves the
/// project without one
pub fn edit(
    conn: &mut SqliteConnection,
    project: ProjectId,
    name: &str,
    changes: TrackerChanges,
) -> Result<EditOutcome> {
    conn.immediate_transaction(|conn| {
        let (id, old) = find(conn, project, name)?;
        let regex_set = matches!(changes.id_regex, Some(Some(_)));
        let id_regex = changes.id_regex.unwrap_or_else(|| old.id_regex.clone());
        // Retiring the default clears it, but asking for a retired default fails validation
        let is_default = changes.make_default || (old.is_default && id_regex.is_some());
        let new = Tracker {
            name: changes.name.unwrap_or_else(|| old.name.clone()),
            url_template: changes
                .url_template
                .unwrap_or_else(|| old.url_template.clone()),
            id_regex,
            display_template: changes
                .display_template
                .unwrap_or_else(|| old.display_template.clone()),
            is_default,
        };
        issue_resolver::validate(&new)?;

        if new.name != old.name {
            let name_taken = diesel::select(diesel::dsl::exists(
                trackers::table
                    .filter(trackers::project_id.eq(project.0))
                    .filter(trackers::name.eq(&new.name)),
            ))
            .get_result(conn)?;
            if name_taken {
                bail!("Project already has a tracker named '{}'", new.name);
            }
        }
        if new.is_default && !old.is_default {
            diesel::update(trackers::table.filter(trackers::project_id.eq(project.0)))
                .set(trackers::is_default.eq(false))
                .execute(conn)?;
        }
        diesel::update(trackers::table.find(id))
            .set((
                trackers::name.eq(&new.name),
                trackers::url_template.eq(&new.url_template),
                trackers::id_regex.eq(&new.id_regex),
                trackers::display_template.eq(&new.display_template),
                trackers::is_default.eq(new.is_default),
            ))
            .execute(conn)?;

        let unmatched_ids = if regex_set {
            let ids: Vec<Option<String>> = tasks::table
                .filter(tasks::tracker_id.eq(id))
                .select(tasks::issue)
                .distinct()
                .load(conn)?;
            ids.iter()
                .flatten()
                .filter(|stored| !issue_resolver::matches_stored_id(&new, stored))
                .count()
        } else {
            0
        };
        Ok(EditOutcome {
            unmatched_ids,
            default_cleared: old.is_default && !new.is_default,
        })
    })
}

/// Removes a tracker that no task links to. Returns whether it was the default
pub fn remove(conn: &mut SqliteConnection, project: ProjectId, name: &str) -> Result<bool> {
    conn.immediate_transaction(|conn| {
        let (id, tracker) = find(conn, project, name)?;
        let linked: i64 = tasks::table
            .filter(tasks::tracker_id.eq(id))
            .count()
            .get_result(conn)?;
        if linked > 0 {
            bail!("Tracker '{name}' can't be removed: {linked} task(s) link to it");
        }
        diesel::delete(trackers::table.find(id)).execute(conn)?;
        Ok(tracker.is_default)
    })
}

/// Prints all trackers of a project
pub fn list(conn: &mut SqliteConnection, project: ProjectId) -> Result<()> {
    let trackers = ProjectTrackers::load(conn, project)?;
    let mut table = comfy_table::Table::new();
    table.load_preset(crate::utils::TABLE_STYLE);
    table.set_header(vec![" ", "Name", "URL template", "ID regex", "Display"]);
    for tracker in trackers.trackers() {
        table.add_row(vec![
            if tracker.is_default { "*" } else { " " },
            &tracker.name,
            &tracker.url_template,
            tracker.id_regex.as_deref().unwrap_or("<retired>"),
            &tracker.display_template,
        ]);
    }
    println!("{table}");
    Ok(())
}

/// URL templates of the default trackers, by project
pub fn default_url_templates(conn: &mut SqliteConnection) -> Result<Vec<(i32, String)>> {
    trackers::table
        .filter(trackers::is_default.eq(true))
        .select((trackers::project_id, trackers::url_template))
        .load(conn)
        .map_err(Into::into)
}

impl FromSql<diesel::sql_types::Integer, Sqlite> for TrackerId {
    fn from_sql(
        bytes: <Sqlite as diesel::backend::Backend>::RawValue<'_>,
    ) -> diesel::deserialize::Result<Self> {
        <i32 as FromSql<diesel::sql_types::Integer, Sqlite>>::from_sql(bytes).map(TrackerId)
    }
}

impl ToSql<diesel::sql_types::Integer, Sqlite> for TrackerId {
    fn to_sql<'b>(
        &'b self,
        out: &mut diesel::serialize::Output<'b, '_, Sqlite>,
    ) -> diesel::serialize::Result {
        <i32 as ToSql<diesel::sql_types::Integer, Sqlite>>::to_sql(&self.0, out)
    }
}
