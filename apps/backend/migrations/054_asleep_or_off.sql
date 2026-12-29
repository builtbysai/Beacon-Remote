-- The boot service's last word before Windows sleeps or shuts down, so that a computer that left is told apart from one
-- that was lost.
ALTER TABLE boot_agents DROP CONSTRAINT IF EXISTS boot_agents_state_check;
ALTER TABLE boot_agents ADD CONSTRAINT boot_agents_state_check CHECK (state IN ('signed-out','locked','starting','asleep','off'));
