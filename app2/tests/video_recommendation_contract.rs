use mediadeka::video::MIGRATION;
use rusqlite::{Connection, Result, params};

fn recommendations(
    connection: &Connection,
    opted_in: bool,
    scope: (&str, &str),
    limit: usize,
) -> Result<Vec<(String, String)>> {
    if !opted_in || scope.0.is_empty() != scope.1.is_empty() {
        return Ok(Vec::new());
    }
    let mut statement = connection.prepare(
        "WITH local_titles AS (
            SELECT DISTINCT i.title_id
            FROM video_item i JOIN video_source s ON s.id = i.source_id
            WHERE i.availability = 'available' AND s.enabled = 1
              AND s.kind IN ('local-folder', 'local-file')
        ), watched AS (
            SELECT COALESCE(i.title_id, w.title_id) AS title_id, i.source_id,
                   w.completed, w.started_at_ms, w.id
            FROM video_watch_event w LEFT JOIN video_item i ON i.id = w.video_id
            WHERE w.provider = ?1 AND w.profile_id = ?2
        ), seed AS (
            SELECT t.id, t.year
            FROM watched w JOIN video_title t ON t.id = w.title_id
            JOIN video_source s ON s.id = w.source_id
            WHERE w.completed = 1 AND t.kind = 'movie' AND t.year IS NOT NULL
              AND s.enabled = 1 AND s.kind IN ('local-folder', 'local-file')
            ORDER BY w.started_at_ms DESC, w.id DESC
            LIMIT 1
        )
        SELECT t.id, seed.id
        FROM local_titles a JOIN video_title t ON t.id = a.title_id
        CROSS JOIN seed
        WHERE t.kind = 'movie' AND ABS(t.year - seed.year) <= 5
          AND NOT EXISTS (SELECT 1 FROM watched w WHERE w.title_id = t.id)
          AND NOT EXISTS (
              SELECT 1 FROM video_playback_state p
              JOIN video_item i ON i.id = p.video_id
              WHERE i.title_id = t.id AND p.provider = ?1 AND p.profile_id = ?2
                AND (p.completed = 1 OR p.position_ms > 0)
          )
        ORDER BY ABS(t.year - seed.year), t.id
        LIMIT ?3",
    )?;
    statement
        .query_map(params![scope.0, scope.1, limit.min(6) as i64], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect()
}

fn key(c: char) -> String {
    c.to_string().repeat(32)
}

fn source(connection: &Connection, id: char, kind: &str, enabled: bool) {
    let locator = format!("/synthetic/{id}");
    let binding = (kind == "jellyfin").then_some(("jellyfin", "a"));
    connection
        .execute(
            "INSERT INTO video_source(id, kind, provider, profile_id, dedup_key, location, name, enabled)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?5, ?6)",
            params![
                key(id),
                kind,
                binding.map(|value| value.0),
                binding.map(|value| value.1),
                locator,
                enabled
            ],
        )
        .unwrap();
}

fn movie(connection: &Connection, id: char, year: Option<u16>) {
    connection
        .execute(
            "INSERT INTO video_title(id, kind, name, year) VALUES (?1, 'movie', ?1, ?2)",
            params![key(id), year],
        )
        .unwrap();
}

fn variant(connection: &Connection, id: char, title: char, source: char, availability: &str) {
    connection
        .execute(
            "INSERT INTO video_item(id, title_id, source_id, locator, resume_key, probe, availability)
             VALUES (?1, ?2, ?3, ?1, ?4, 'pending', ?5)",
            params![key(id), key(title), key(source), [0_u8; 32], availability],
        )
        .unwrap();
}

fn watch(
    connection: &Connection,
    scope: (&str, &str),
    title: char,
    video: char,
    started_at: i64,
    completed: bool,
) {
    connection
        .execute(
            "INSERT INTO video_watch_event(
                 provider, profile_id, title_id, video_id, started_at_ms, ended_at_ms,
                 position_ms, duration_ms, completed
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1000, 1000, ?7)",
            params![
                scope.0,
                scope.1,
                key(title),
                key(video),
                started_at,
                started_at + 1000,
                completed,
            ],
        )
        .unwrap();
}

#[test]
fn offline_prototype_uses_only_admitted_local_films_and_scoped_history() {
    let connection = Connection::open_in_memory().unwrap();
    let owner = ("jellyfin", "a");
    let other = ("jellyfin", "b");
    let guest = ("", "");
    assert!(
        recommendations(&connection, false, owner, 6)
            .unwrap()
            .is_empty()
    );
    assert!(
        recommendations(&connection, true, ("", "b"), 6)
            .unwrap()
            .is_empty()
    );

    connection
        .pragma_update(None, "foreign_keys", true)
        .unwrap();
    connection.execute_batch(MIGRATION).unwrap();
    source(&connection, 'a', "local-folder", true);
    source(&connection, 'b', "jellyfin", true);
    source(&connection, 'c', "local-folder", false);
    for (id, year) in [
        ('a', Some(2000)),
        ('b', Some(2000)),
        ('c', Some(2001)),
        ('d', Some(2002)),
        ('e', Some(2003)),
        ('f', Some(2001)),
        ('4', Some(2024)),
        ('0', Some(2000)),
        ('1', None),
        ('2', Some(2000)),
    ] {
        movie(&connection, id, year);
        let source = if id == 'f' {
            'b'
        } else if id == '2' {
            'c'
        } else {
            'a'
        };
        let availability = if id == 'e' {
            "unreachable"
        } else if id == '0' {
            "missing"
        } else {
            "available"
        };
        variant(&connection, id, id, source, availability);
    }
    variant(&connection, '3', 'b', 'a', "available");
    assert!(
        recommendations(&connection, true, owner, 6)
            .unwrap()
            .is_empty()
    );

    watch(&connection, owner, 'a', 'a', 100, true);
    watch(&connection, owner, 'd', 'd', 200, false);
    watch(&connection, owner, 'f', 'f', 300, true);
    watch(&connection, other, 'c', 'c', 400, true);
    let list = |scope| recommendations(&connection, true, scope, 6).unwrap();
    assert_eq!(
        list(owner),
        vec![(key('b'), key('a')), (key('c'), key('a'))]
    );
    assert!(list(guest).is_empty());
    assert_eq!(
        list(other),
        vec![
            (key('a'), key('c')),
            (key('b'), key('c')),
            (key('d'), key('c'))
        ]
    );
    assert_eq!(
        recommendations(&connection, true, owner, 1).unwrap(),
        vec![(key('b'), key('a'))]
    );

    connection
        .execute(
            "INSERT INTO video_playback_state(video_id, provider, profile_id, title_id,
             position_ms, duration_ms, completed, updated_at_ms)
         VALUES (?1, ?2, ?3, ?4, 20000, 60000, 0, 500)",
            params![key('3'), owner.0, owner.1, key('b')],
        )
        .unwrap();
    assert_eq!(list(owner), vec![(key('c'), key('a'))]);
    assert!(
        recommendations(&connection, false, owner, 6)
            .unwrap()
            .is_empty()
    );
}
