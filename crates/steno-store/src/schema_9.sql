-- Some of the sound couldn't become text, and the next start tries it again.
ALTER TABLE calls ADD COLUMN misses_words INTEGER NOT NULL DEFAULT 0;
