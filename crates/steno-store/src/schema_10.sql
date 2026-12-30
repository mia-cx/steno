-- The Notes still have to be made, because their model was not there. A Call from before this looks once.
ALTER TABLE calls ADD COLUMN wants_notes INTEGER NOT NULL DEFAULT 1;
