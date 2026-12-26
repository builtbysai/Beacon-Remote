-- Several people on one computer (ADR 0076): one desktop, everyone connected sees it, one person drives.
-- A computer says how many it can serve. One that says nothing (a phone, an older installation) keeps to one.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS viewer_limit integer NOT NULL DEFAULT 1
  CHECK (viewer_limit BETWEEN 1 AND 8);
ALTER TABLE view_sessions ADD COLUMN IF NOT EXISTS driving boolean NOT NULL DEFAULT false;
DROP INDEX IF EXISTS view_sessions_one_live_machine;
CREATE INDEX IF NOT EXISTS view_sessions_live_machine
  ON view_sessions(machine_id) WHERE status IN ('requested','connecting','active');
-- The database itself refuses a second driver.
CREATE UNIQUE INDEX IF NOT EXISTS view_sessions_one_driver
  ON view_sessions(machine_id) WHERE driving AND status IN ('requested','connecting','active');
-- When someone who may control asked for it; cleared when control moves to them.
ALTER TABLE view_sessions ADD COLUMN IF NOT EXISTS control_asked_at timestamptz;
