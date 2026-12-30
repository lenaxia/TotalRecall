
CREATE TABLE IF NOT EXISTS entity_external_refs (
  entity_id  TEXT NOT NULL,
  source     TEXT NOT NULL,
  ext_id     TEXT NOT NULL,
  url        TEXT,
  as_of      TEXT,
  fetched_at TEXT NOT NULL,
  name       TEXT,
  snapshot   TEXT,
  PRIMARY KEY (entity_id, source, ext_id)
);
