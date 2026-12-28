//! Issue trackers as stored in the database

use crate::issue_resolver::Tracker;
use crate::projects::ProjectId;
use crate::schema::trackers;
use diesel::deserialize::{FromSql, FromSqlRow};
use diesel::expression::AsExpression;
use diesel::prelude::*;
use diesel::serialize::ToSql;
use diesel::sqlite::Sqlite;
use eyre::Result;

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
