-- The folder with files that the owner lets the drafts of this Call read: its path. NULL without one.
ALTER TABLE calls ADD COLUMN project TEXT;
