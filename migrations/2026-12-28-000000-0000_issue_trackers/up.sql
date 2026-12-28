-- Forward-only: there's no down migration, because non-numeric issue IDs can't be
-- converted back to integers without losing data

CREATE TABLE trackers (
    id INTEGER PRIMARY KEY NOT NULL,
    project_id INTEGER NOT NULL
        REFERENCES projects ON DELETE CASCADE,
    name TEXT NOT NULL,
    url_template TEXT NOT NULL,
    -- NULL means the tracker is retired
    id_regex TEXT,
    display_template TEXT NOT NULL DEFAULT '{id}',
    is_default BOOLEAN NOT NULL DEFAULT FALSE,
    UNIQUE (project_id, name)
);

-- At most one default tracker per project
CREATE UNIQUE INDEX trackers_one_default_per_project
    ON trackers (project_id) WHERE is_default;

INSERT INTO trackers (project_id, name, url_template, id_regex, display_template, is_default)
SELECT id, 'github', url || '/issues/{id}', '#?(\d+)', '[#{id}]', TRUE
FROM projects;

ALTER TABLE tasks
    ADD COLUMN tracker_id INTEGER REFERENCES trackers;

UPDATE tasks
SET tracker_id = (
    SELECT trackers.id
    FROM trackers
    WHERE trackers.project_id = tasks.project_id AND trackers.name = 'github'
)
WHERE issue IS NOT NULL;

-- Issue IDs become text without rebuilding the table
ALTER TABLE tasks
    ADD COLUMN issue_text TEXT;

UPDATE tasks
SET issue_text = CAST(issue AS TEXT)
WHERE issue IS NOT NULL;

ALTER TABLE tasks
    DROP COLUMN issue;

ALTER TABLE tasks
    RENAME COLUMN issue_text TO issue;

ALTER TABLE projects
    DROP COLUMN url;
