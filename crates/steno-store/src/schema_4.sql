-- Whether the text was seen in the field that it was for. A Memo has its delivery instead.
ALTER TABLE dictations ADD COLUMN is_inserted INTEGER NOT NULL DEFAULT 0;
