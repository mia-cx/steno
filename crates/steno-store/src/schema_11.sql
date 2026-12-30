-- The whiteboards that are files in the owner's folder. `known` is what was in the file when Steno last read or wrote it, and
-- `next` is what Steno is about to write. So a change by somebody else is always seen, also after a crash in between.
CREATE TABLE board_files (
    call INTEGER NOT NULL REFERENCES calls ON DELETE CASCADE,
    name TEXT NOT NULL,
    file TEXT NOT NULL,
    known TEXT NOT NULL,
    next TEXT,
    PRIMARY KEY (call, name)
) STRICT;
