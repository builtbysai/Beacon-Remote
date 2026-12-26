-- After how many minutes without use the owner's connection ends. NULL means it stays open.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS idle_minutes smallint CHECK (idle_minutes IN (5,15,30,60));
-- Whether the computer said it can end an unused connection. One that cannot is never given the setting.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS idle_end boolean NOT NULL DEFAULT false;
