-- The images of whiteboards, each once, by the name that its content gives it. A whiteboard only names them, so that a change of
-- one letter doesn't write them again.
CREATE TABLE images (
    id INTEGER PRIMARY KEY,
    call INTEGER NOT NULL REFERENCES calls ON DELETE CASCADE,
    name TEXT NOT NULL,
    content TEXT NOT NULL, -- JSON, as an Excalidraw file has it
    UNIQUE (call, name)
) STRICT;

-- The owner was writing in it, and that has to be ended after a crash.
ALTER TABLE artifacts ADD COLUMN is_written_in INTEGER NOT NULL DEFAULT 0;
