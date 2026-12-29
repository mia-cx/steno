-- An export marks the recordings that it had to leave out in its own copy of the database, so that an import knows.
ALTER TABLE recordings ADD COLUMN is_left_out INTEGER NOT NULL DEFAULT 0;
