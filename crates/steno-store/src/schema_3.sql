-- A Memo is a dictation from the iPhone. Only those have an id, a destination and a delivery.
ALTER TABLE dictations ADD COLUMN memo_id TEXT;
ALTER TABLE dictations ADD COLUMN destination INTEGER; -- 0 new note, 1 daily note, 2 cursor, 3 another app
ALTER TABLE dictations ADD COLUMN delivery INTEGER; -- 0 waiting, 1 sent, 2 delivered
ALTER TABLE dictations ADD COLUMN is_finished INTEGER NOT NULL DEFAULT 0;
CREATE UNIQUE INDEX memos ON dictations (memo_id);
