-- Notes and drafts have a state that only the crate which makes them understands.
ALTER TABLE calls DROP COLUMN notes;
ALTER TABLE calls ADD COLUMN notes_state TEXT; -- JSON
ALTER TABLE calls ADD COLUMN notes_text TEXT; -- JSON: what they say, for search and the Markdown file
ALTER TABLE artifacts ADD COLUMN state TEXT; -- JSON, only for drafts

CREATE VIRTUAL TABLE note_words USING fts5(text, tokenize = "unicode61 remove_diacritics 2");
INSERT INTO note_words (note_words, rank) VALUES ('secure-delete', 1);

-- The odd character between the lines counts as a word, and nobody can search for it. Without it, a Chinese phrase could
-- begin in one line and end in the next.
CREATE TRIGGER notes_changed AFTER UPDATE OF notes_text ON calls WHEN new.notes_text IS NOT old.notes_text BEGIN
    DELETE FROM note_words WHERE rowid = old.id;
    INSERT INTO note_words (rowid, text)
        SELECT new.id, searchable(group_concat(atom, ' ' || char(0xE000) || ' '))
            FROM json_tree(new.notes_text) WHERE type = 'text';
END;
CREATE TRIGGER notes_deleted AFTER DELETE ON calls BEGIN
    DELETE FROM note_words WHERE rowid = old.id;
END;
