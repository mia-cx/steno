-- People can join while a Call runs, and come back, also after a crash.
ALTER TABLE sources ADD COLUMN key TEXT NOT NULL DEFAULT '';
ALTER TABLE sources ADD COLUMN is_owner INTEGER NOT NULL DEFAULT 0;
ALTER TABLE sources ADD COLUMN is_steady INTEGER NOT NULL DEFAULT 1;
-- Until now, the first Source was the microphone.
UPDATE sources SET key = number, is_owner = number = 0;
CREATE UNIQUE INDEX source_keys ON sources (call, key);

ALTER TABLE calls ADD COLUMN muted_by INTEGER; -- 1 the app, 2 Steno

-- Where nothing was recorded, and not because of a mute.
CREATE TABLE gaps (
    id INTEGER PRIMARY KEY,
    call INTEGER NOT NULL REFERENCES calls ON DELETE CASCADE,
    source INTEGER, -- Empty when the whole Call has the gap.
    start INTEGER NOT NULL,
    stop INTEGER NOT NULL
) STRICT;
CREATE INDEX gaps_of_call ON gaps (call);
