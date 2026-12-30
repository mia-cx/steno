-- What agents know the private details of a Call by. It never changes its meaning, because they can still have it somewhere.
CREATE TABLE stand_ins (
    call INTEGER NOT NULL REFERENCES calls ON DELETE CASCADE,
    stand_in TEXT NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY (call, stand_in)
) STRICT, WITHOUT ROWID;
