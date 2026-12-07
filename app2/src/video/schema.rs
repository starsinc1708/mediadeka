pub const MIGRATION: &str = "
CREATE TABLE video_source (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN
        ('local-folder','local-file','jellyfin','torrserver','direct-url')),
    provider TEXT,
    profile_id TEXT,
    dedup_key TEXT NOT NULL UNIQUE,
    location TEXT NOT NULL,
    name TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
    indexed_at_ms INTEGER CHECK (indexed_at_ms IS NULL OR indexed_at_ms >= 0),
    created_at_ms INTEGER NOT NULL DEFAULT 0,
    CHECK (trim(location) <> '' AND trim(name) <> '' AND trim(dedup_key) <> ''),
    CHECK ((kind = 'jellyfin' AND provider = 'jellyfin'
                AND profile_id IS NOT NULL AND profile_id <> '')
        OR (kind <> 'jellyfin' AND provider IS NULL AND profile_id IS NULL)),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*')
) STRICT;

CREATE TABLE video_title (
    id TEXT PRIMARY KEY NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('movie','series')),
    name TEXT NOT NULL,
    original_name TEXT,
    year INTEGER CHECK (year IS NULL OR year BETWEEN 1870 AND 2200),
    overview TEXT,
    poster_uri TEXT,
    poster_width INTEGER CHECK (poster_width IS NULL OR poster_width > 0),
    poster_height INTEGER CHECK (poster_height IS NULL OR poster_height > 0),
    backdrop_uri TEXT,
    backdrop_width INTEGER CHECK (backdrop_width IS NULL OR backdrop_width > 0),
    backdrop_height INTEGER CHECK (backdrop_height IS NULL OR backdrop_height > 0),
    added_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(name) <> ''),
    CHECK (updated_at_ms >= added_at_ms),
    UNIQUE (id, kind)
) STRICT;

CREATE TABLE video_external_id (
    title_id TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('movie','series')),
    scheme TEXT NOT NULL CHECK (scheme IN ('tmdb','tvdb','imdb')),
    value TEXT NOT NULL,
    PRIMARY KEY (title_id, scheme, value),
    UNIQUE (scheme, kind, value),
    CHECK ((scheme = 'imdb' AND length(value) BETWEEN 9 AND 12
                AND substr(value, 1, 2) = 'tt'
                AND substr(value, 3) NOT GLOB '*[^0-9]*')
        OR (scheme IN ('tmdb','tvdb') AND length(value) BETWEEN 1 AND 12
                AND value NOT GLOB '*[^0-9]*')),
    FOREIGN KEY (title_id, kind) REFERENCES video_title(id, kind) ON DELETE CASCADE
) STRICT;

CREATE TABLE video_season (
    id TEXT PRIMARY KEY NOT NULL,
    series_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    number INTEGER NOT NULL CHECK (number >= 0),
    name TEXT,
    overview TEXT,
    poster_uri TEXT,
    poster_width INTEGER CHECK (poster_width IS NULL OR poster_width > 0),
    poster_height INTEGER CHECK (poster_height IS NULL OR poster_height > 0),
    UNIQUE (series_id, number),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*')
) STRICT;

CREATE TABLE video_episode (
    id TEXT PRIMARY KEY NOT NULL,
    series_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    season_id TEXT NOT NULL REFERENCES video_season(id) ON DELETE CASCADE,
    number INTEGER NOT NULL CHECK (number >= 0),
    name TEXT NOT NULL,
    overview TEXT,
    runtime_ms INTEGER CHECK (runtime_ms IS NULL OR runtime_ms > 0),
    air_date TEXT,
    still_uri TEXT,
    still_width INTEGER CHECK (still_width IS NULL OR still_width > 0),
    still_height INTEGER CHECK (still_height IS NULL OR still_height > 0),
    UNIQUE (series_id, season_id, number),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(name) <> '')
) STRICT;

CREATE TABLE video_item (
    id TEXT PRIMARY KEY NOT NULL,
    source_id TEXT NOT NULL REFERENCES video_source(id) ON DELETE CASCADE,
    title_id TEXT REFERENCES video_title(id) ON DELETE SET NULL,
    season_id TEXT REFERENCES video_season(id) ON DELETE SET NULL,
    episode_id TEXT REFERENCES video_episode(id) ON DELETE SET NULL,
    locator TEXT NOT NULL,
    resume_key BLOB NOT NULL CHECK (length(resume_key) = 32),
    size_bytes INTEGER CHECK (size_bytes IS NULL OR size_bytes >= 0),
    modified_at_ms INTEGER CHECK (modified_at_ms IS NULL OR modified_at_ms >= 0),
    duration_ms INTEGER CHECK (duration_ms IS NULL OR duration_ms > 0),
    width INTEGER CHECK (width IS NULL OR width > 0),
    height INTEGER CHECK (height IS NULL OR height > 0),
    video_codec TEXT,
    audio_codec TEXT,
    container TEXT,
    probe TEXT NOT NULL CHECK (probe IN ('pending','complete','failed')),
    availability TEXT NOT NULL CHECK (availability IN
        ('available','missing','unreachable')),
    added_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    UNIQUE (source_id, locator),
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(locator) <> ''),
    CHECK (title_id IS NOT NULL OR (season_id IS NULL AND episode_id IS NULL)),
    CHECK ((season_id IS NULL) = (episode_id IS NULL))
) STRICT;

CREATE INDEX video_item_title ON video_item (title_id);
CREATE INDEX video_item_episode ON video_item (episode_id);

CREATE TABLE video_match (
    video_id TEXT NOT NULL REFERENCES video_item(id) ON DELETE CASCADE,
    candidate_title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK (state IN
        ('suggested','confirmed','rejected','conflict','ambiguous')),
    evidence TEXT NOT NULL,
    confidence INTEGER NOT NULL CHECK (confidence BETWEEN 0 AND 100),
    observed_at_ms INTEGER NOT NULL,
    PRIMARY KEY (video_id, candidate_title_id)
) STRICT;

CREATE TABLE video_merge (
    merge_id INTEGER PRIMARY KEY AUTOINCREMENT,
    from_title_id TEXT NOT NULL,
    into_title_id TEXT NOT NULL,
    evidence TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL,
    reverted_at_ms INTEGER,
    CHECK (from_title_id <> into_title_id),
    CHECK (reverted_at_ms IS NULL OR reverted_at_ms >= created_at_ms)
) STRICT;

CREATE TABLE video_playback_state (
    video_id TEXT NOT NULL REFERENCES video_item(id) ON DELETE CASCADE,
    provider TEXT NOT NULL DEFAULT '',
    profile_id TEXT NOT NULL DEFAULT '',
    title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    episode_id TEXT,
    audio_track TEXT CHECK (audio_track IS NULL OR length(audio_track) BETWEEN 1 AND 64),
    subtitle_track TEXT CHECK (subtitle_track IS NULL OR length(subtitle_track) BETWEEN 1 AND 64),
    position_ms INTEGER NOT NULL CHECK (position_ms >= 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    completed INTEGER NOT NULL CHECK (completed IN (0,1)),
    updated_at_ms INTEGER NOT NULL,
    PRIMARY KEY (video_id, provider, profile_id),
    CHECK ((provider = '' AND profile_id = '')
        OR (provider <> '' AND profile_id <> '')),
    CHECK (duration_ms = 0 OR position_ms <= duration_ms)
) STRICT;

CREATE INDEX video_playback_recent
    ON video_playback_state (provider, profile_id, updated_at_ms DESC);
CREATE INDEX video_playback_episode
    ON video_playback_state (provider, profile_id, title_id, episode_id);

CREATE TABLE video_watch_event (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    provider TEXT NOT NULL DEFAULT '',
    profile_id TEXT NOT NULL DEFAULT '',
    video_id TEXT NOT NULL,
    title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    episode_id TEXT,
    started_at_ms INTEGER NOT NULL,
    ended_at_ms INTEGER NOT NULL,
    position_ms INTEGER NOT NULL CHECK (position_ms >= 0),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    completed INTEGER NOT NULL CHECK (completed IN (0,1)),
    CHECK ((provider = '' AND profile_id = '')
        OR (provider <> '' AND profile_id <> '')),
    CHECK (ended_at_ms >= started_at_ms),
    CHECK (duration_ms = 0 OR position_ms <= duration_ms)
) STRICT;

CREATE INDEX video_watch_event_recent
    ON video_watch_event (provider, profile_id, started_at_ms DESC);
CREATE INDEX video_watch_event_title
    ON video_watch_event (provider, profile_id, title_id, started_at_ms DESC);

CREATE TABLE video_collection (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('manual','smart')),
    created_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    CHECK (length(id) = 32 AND id NOT GLOB '*[^0-9a-f]*'),
    CHECK (trim(name) <> ''),
    CHECK (updated_at_ms >= created_at_ms)
) STRICT;

CREATE TABLE video_collection_item (
    collection_id TEXT NOT NULL REFERENCES video_collection(id) ON DELETE CASCADE,
    title_id TEXT NOT NULL REFERENCES video_title(id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    added_at_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (collection_id, title_id),
    UNIQUE (collection_id, position)
) STRICT;
";
