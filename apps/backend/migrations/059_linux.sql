-- A Linux computer (ADR 0115): it always asks there, so nothing else is offered for it.
ALTER TABLE machines ADD COLUMN IF NOT EXISTS linux boolean NOT NULL DEFAULT false;
