-- A Canadian listing's SEDAR+ filings are the list TMX Money publishes under the
-- listing's TMX form (2026-12-07): SEDAR+ answers an automated reader with a
-- challenge only a browser running its script passes. Such a filer is settled by
-- that form, `tmx-form`. The rows SEDAR+ settled by name (`sedar-name`) stand until
-- each listing's next read settles it again; nothing else changes.
CREATE TABLE listing_filers_next (
    listing TEXT NOT NULL,
    source TEXT NOT NULL,
    filer TEXT NOT NULL,
    settled_by TEXT NOT NULL CHECK (settled_by IN ('sec-ticker', 'sedar-name', 'interlisted', 'tmx-form')),
    checked_at TEXT NOT NULL,
    PRIMARY KEY (listing, source, filer)
);
INSERT INTO listing_filers_next (listing, source, filer, settled_by, checked_at)
    SELECT listing, source, filer, settled_by, checked_at FROM listing_filers;
DROP TABLE listing_filers;
ALTER TABLE listing_filers_next RENAME TO listing_filers;
