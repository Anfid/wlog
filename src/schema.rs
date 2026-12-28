// @generated automatically by Diesel CLI.

diesel::table! {
    comments (id) {
        id -> Integer,
        project_id -> Integer,
        date -> Date,
        duration_minutes -> Nullable<Integer>,
        text -> Text,
    }
}

diesel::table! {
    default_project (id) {
        id -> Integer,
        project_id -> Integer,
    }
}

diesel::table! {
    log_entries (date, task_id) {
        date -> Date,
        task_id -> Integer,
        duration_minutes -> Integer,
    }
}

diesel::table! {
    projects (id) {
        id -> Integer,
        name -> Nullable<Text>,
    }
}

diesel::table! {
    schedule_logs (project_id, month) {
        project_id -> Integer,
        month -> Integer,
        bitmap -> Integer,
    }
}

diesel::table! {
    schedule_settings (project_id) {
        project_id -> Integer,
        weekdays -> Nullable<Integer>,
        workday_minutes -> Nullable<Integer>,
    }
}

diesel::table! {
    tasks (id) {
        id -> Integer,
        project_id -> Integer,
        name -> Text,
        tracker_id -> Nullable<Integer>,
        issue -> Nullable<Text>,
    }
}

diesel::table! {
    trackers (id) {
        id -> Integer,
        project_id -> Integer,
        name -> Text,
        url_template -> Text,
        id_regex -> Nullable<Text>,
        display_template -> Text,
        is_default -> Bool,
    }
}

diesel::joinable!(comments -> projects (project_id));
diesel::joinable!(default_project -> projects (project_id));
diesel::joinable!(log_entries -> tasks (task_id));
diesel::joinable!(schedule_logs -> projects (project_id));
diesel::joinable!(schedule_settings -> projects (project_id));
diesel::joinable!(tasks -> projects (project_id));
diesel::joinable!(tasks -> trackers (tracker_id));
diesel::joinable!(trackers -> projects (project_id));

diesel::allow_tables_to_appear_in_same_query!(
    comments,
    default_project,
    log_entries,
    projects,
    schedule_logs,
    schedule_settings,
    tasks,
    trackers,
);
