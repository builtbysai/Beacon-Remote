-- The owner's own notes about a computer. They are shown to the owner only and change nobody's access.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS tags text[] NOT NULL DEFAULT '{}' CHECK (cardinality(tags)<=10);
ALTER TABLE machines ADD COLUMN IF NOT EXISTS note text CHECK (char_length(note)<=1000);
ALTER TABLE machines ADD COLUMN IF NOT EXISTS favourite boolean NOT NULL DEFAULT false;
