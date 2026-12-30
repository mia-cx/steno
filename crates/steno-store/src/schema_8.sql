-- When it was written, in milliseconds since 1970, so that it can go after some time.
ALTER TABLE learned ADD COLUMN at INTEGER NOT NULL DEFAULT 0;
UPDATE learned SET at = unixepoch() * 1000;
CREATE INDEX learned_by_time ON learned (at);
