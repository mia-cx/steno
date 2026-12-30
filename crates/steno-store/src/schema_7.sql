-- The owner threw it away. Its sound goes a moment later, and it never comes back when the app stops before that.
ALTER TABLE dictations ADD COLUMN is_discarded INTEGER NOT NULL DEFAULT 0;
