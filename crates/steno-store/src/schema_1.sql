-- Times are milliseconds since 1970. Moments in a recording are samples at 16 kHz.

CREATE TABLE settings (
    name TEXT PRIMARY KEY,
    value TEXT NOT NULL -- JSON
) STRICT, WITHOUT ROWID;

CREATE TABLE dictations (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    app TEXT NOT NULL,
    at INTEGER NOT NULL,
    raw TEXT NOT NULL DEFAULT '',
    cleaned TEXT NOT NULL DEFAULT ''
) STRICT;

-- What Tab learned from.
CREATE TABLE learned (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    value TEXT NOT NULL -- JSON
) STRICT;

CREATE TABLE calls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    started_at INTEGER NOT NULL,
    mark BLOB NOT NULL, -- Random, to recognise the Markdown file. Numbers are the same in every store.
    utc_offset INTEGER NOT NULL, -- Seconds, where the Call was. Without it, travelling would change the Markdown file.
    stopped_at INTEGER, -- Stays empty until the owner stops the Call, so after a crash it is still empty.
    is_complete INTEGER NOT NULL DEFAULT 0, -- Whether the transcript has caught up with the recording.
    notes TEXT NOT NULL DEFAULT '[]', -- JSON
    markdown_file TEXT
) STRICT;

CREATE TABLE sources (
    call INTEGER NOT NULL REFERENCES calls ON DELETE CASCADE,
    number INTEGER NOT NULL,
    name TEXT NOT NULL,
    resume_from INTEGER NOT NULL DEFAULT 0,
    resume_words INTEGER NOT NULL DEFAULT 0, -- How many words since then are in a turn already.
    PRIMARY KEY (call, number)
) STRICT, WITHOUT ROWID;

-- What the owner says about Speakers stays beside the turns. A Call can only go on after a crash when the turns still have
-- the Speaker numbers that they were made with.
CREATE TABLE names (
    call INTEGER NOT NULL,
    source INTEGER NOT NULL,
    number INTEGER NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (call, source, number),
    FOREIGN KEY (call, source) REFERENCES sources ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE same_people (
    call INTEGER NOT NULL,
    source INTEGER NOT NULL,
    number INTEGER NOT NULL,
    person_source INTEGER NOT NULL,
    person_number INTEGER NOT NULL,
    PRIMARY KEY (call, source, number),
    FOREIGN KEY (call, source) REFERENCES sources ON DELETE CASCADE
) STRICT, WITHOUT ROWID;

CREATE TABLE turns (
    id INTEGER PRIMARY KEY,
    call INTEGER NOT NULL,
    source INTEGER NOT NULL,
    number INTEGER NOT NULL,
    speaker INTEGER NOT NULL,
    start INTEGER NOT NULL,
    stop INTEGER NOT NULL,
    raw TEXT NOT NULL,
    cleaned TEXT,
    is_finished INTEGER NOT NULL DEFAULT 0,
    UNIQUE (call, source, number),
    FOREIGN KEY (call, source) REFERENCES sources ON DELETE CASCADE
) STRICT;

CREATE TABLE artifacts (
    call INTEGER NOT NULL REFERENCES calls ON DELETE CASCADE,
    name TEXT NOT NULL,
    content BLOB NOT NULL,
    PRIMARY KEY (call, name)
) STRICT;

-- No cascade here: a row may only go after its file, or the file would stay behind with nothing pointing to it.
CREATE TABLE recordings (
    id BLOB PRIMARY KEY,
    pieces INTEGER NOT NULL DEFAULT 0, -- How many are surely on the disk.
    saved_until INTEGER NOT NULL DEFAULT 0, -- The moment where those end.
    dictation INTEGER UNIQUE REFERENCES dictations,
    call INTEGER,
    source INTEGER,
    UNIQUE (call, source),
    FOREIGN KEY (call, source) REFERENCES sources
) STRICT, WITHOUT ROWID;

-- Files outside the folder of the store that are being written. The next start removes the abandoned ones.
CREATE TABLE unfinished_files (path TEXT PRIMARY KEY) STRICT, WITHOUT ROWID;

-- Search. The triggers keep it equal to the tables, and 'secure-delete' takes words out at once instead of hiding them.
CREATE VIRTUAL TABLE dictation_words USING fts5(raw, cleaned, tokenize = "unicode61 remove_diacritics 2");
INSERT INTO dictation_words (dictation_words, rank) VALUES ('secure-delete', 1);
CREATE VIRTUAL TABLE turn_words USING fts5(raw, cleaned, tokenize = "unicode61 remove_diacritics 2");
INSERT INTO turn_words (turn_words, rank) VALUES ('secure-delete', 1);

CREATE TRIGGER dictation_changed AFTER UPDATE OF raw, cleaned ON dictations BEGIN
    DELETE FROM dictation_words WHERE rowid = old.id;
    INSERT INTO dictation_words (rowid, raw, cleaned) VALUES (new.id, searchable(new.raw), searchable(new.cleaned));
END;
CREATE TRIGGER dictation_deleted AFTER DELETE ON dictations BEGIN
    DELETE FROM dictation_words WHERE rowid = old.id;
END;

-- A turn that still grows isn't in here, because every word would then index hours of text again.
CREATE TRIGGER turn_changed AFTER UPDATE OF is_finished, cleaned ON turns WHEN new.is_finished BEGIN
    DELETE FROM turn_words WHERE rowid = old.id;
    INSERT INTO turn_words (rowid, raw, cleaned) VALUES (new.id, searchable(new.raw), searchable(new.cleaned));
END;
CREATE TRIGGER turn_deleted AFTER DELETE ON turns BEGIN
    DELETE FROM turn_words WHERE rowid = old.id;
END;
