CREATE TABLE native_catalog_entity(
    url TEXT PRIMARY KEY NOT NULL,
    namespace TEXT NOT NULL CHECK(namespace IN ('artist','release-group','release','recording')),
    mbid TEXT NOT NULL,
    CHECK(url='https://musicbrainz.org/' || namespace || '/' || mbid),
    UNIQUE(namespace,mbid)
) STRICT;
CREATE TABLE native_catalog_generation(
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    parent_url TEXT NOT NULL REFERENCES native_catalog_entity(url),
    appearances INTEGER NOT NULL DEFAULT 0 CHECK(appearances IN(0,1)),
    parent_json TEXT NOT NULL,
    fetched_ms INTEGER NOT NULL,
    total INTEGER NOT NULL CHECK(total BETWEEN 0 AND 16384),
    received INTEGER NOT NULL CHECK(received BETWEEN 0 AND total),
    failed INTEGER NOT NULL DEFAULT 0 CHECK(failed IN (0,1)),
    complete INTEGER NOT NULL CHECK(complete IN (0,1))
) STRICT;
CREATE UNIQUE INDEX native_catalog_stage ON native_catalog_generation(parent_url,appearances,complete);
CREATE TABLE native_catalog_edge(
    generation INTEGER NOT NULL REFERENCES native_catalog_generation(id) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL,
    relation TEXT NOT NULL CHECK(relation IN ('credited_group','appearance','unverified_group','edition','parent_group','slot','artist')),
    child_url TEXT NOT NULL REFERENCES native_catalog_entity(url),
    disc INTEGER NOT NULL,
    position INTEGER NOT NULL,
    release_track TEXT,
    payload TEXT NOT NULL,
    PRIMARY KEY (generation,ordinal),
    UNIQUE (generation,relation,child_url,disc,position),
    UNIQUE (generation,release_track),
    CHECK ((relation='slot' AND disc>0 AND position>0) OR (relation<>'slot' AND disc=0 AND position=0))
) STRICT;
CREATE UNIQUE INDEX native_catalog_position ON native_catalog_edge(generation,disc,position) WHERE relation='slot';
CREATE INDEX native_catalog_edge_reverse ON native_catalog_edge(child_url,generation);
CREATE TRIGGER native_catalog_orphan AFTER DELETE ON native_catalog_edge BEGIN
 DELETE FROM native_catalog_entity WHERE url=old.child_url
 AND NOT EXISTS(SELECT 1 FROM native_catalog_generation WHERE parent_url=old.child_url)
 AND NOT EXISTS(SELECT 1 FROM native_catalog_edge WHERE child_url=old.child_url);
END;
CREATE TABLE native_catalog_index(
    id INTEGER PRIMARY KEY,
    url TEXT NOT NULL UNIQUE,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    artists TEXT NOT NULL,
    fetched_ms INTEGER NOT NULL,
    payload TEXT NOT NULL
) STRICT;
CREATE INDEX native_catalog_index_age ON native_catalog_index(fetched_ms,id);
CREATE VIRTUAL TABLE native_catalog_fts USING fts5(title,artists,content='native_catalog_index',content_rowid='id',prefix='2 3');
CREATE TRIGGER native_catalog_index_insert AFTER INSERT ON native_catalog_index BEGIN
 INSERT INTO native_catalog_fts(rowid,title,artists) VALUES(new.id,new.title,new.artists);
END;
CREATE TRIGGER native_catalog_index_delete AFTER DELETE ON native_catalog_index BEGIN
 INSERT INTO native_catalog_fts(native_catalog_fts,rowid,title,artists) VALUES('delete',old.id,old.title,old.artists);
END;
CREATE TRIGGER native_catalog_index_update AFTER UPDATE OF title,artists ON native_catalog_index
 WHEN old.title<>new.title OR old.artists<>new.artists BEGIN
 INSERT INTO native_catalog_fts(native_catalog_fts,rowid,title,artists) VALUES('delete',old.id,old.title,old.artists);
 INSERT INTO native_catalog_fts(rowid,title,artists) VALUES(new.id,new.title,new.artists);
END;
