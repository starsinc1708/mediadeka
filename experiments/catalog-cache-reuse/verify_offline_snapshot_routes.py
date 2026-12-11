import json
from pathlib import Path
import platform
import re
import sqlite3
import subprocess
import sys
import tempfile
from time import perf_counter_ns


ROOT = Path(__file__).resolve().parents[2]
STORE = (ROOT / 'app2/src/storage/music.rs').read_text()
BUDGET = (ROOT / 'app2/src/storage/music/budget.rs').read_text()
SCHEMA = (ROOT / 'app2/src/storage.rs').read_text()
KEY_A = ('jellyfin', 'same-profile', 'ZZ', 'binding-a')
KEY_B = ('jellyfin', 'next-profile', 'ZZ', 'binding-b')
KEY_C = ('opensubsonic', 'same-profile', 'ZZ', 'binding-c')
REGION_OTHER = ('jellyfin', 'same-profile', 'XY', 'binding-a')
RECORDS = 100
PAGE_CACHE = (ROOT / 'app2/src/music/page_cache.rs').read_text()
PAGE_LIMIT = int(re.search(r'MAX_RESIDENT_PAGES: usize = (\d+);', PAGE_CACHE)[1])


def sql(text, prefix):
    start = text.index('"' + prefix) + 1
    return text[start:text.index('"', start)]


def string_constant(source, name):
    start = re.search(rf'\b{name}: &str =\s*"', source).end()
    return source[start:source.index('"', start)]


def read(db, owner, slot, known=(None, None)):
    provider, profile, region, binding = owner
    return db.execute(READ, (provider, profile, region, slot, binding, *known)).fetchone()


def publish(db, owner, slot, value, captured_generation):
    provider, profile, region, binding = owner
    db.execute('BEGIN IMMEDIATE')
    try:
        if db.execute(GENERATION).fetchone()[0] != captured_generation:
            return 'cache-cleared'
        if profile and not db.execute(CURRENT, (provider, profile, binding)).fetchone()[0]:
            return 'binding-changed'
        out = db.execute(SAVE, (provider, profile, region, slot, value, len(value.encode()))).fetchone()
        assert out is not None
        return 'stored'
    finally:
        db.execute('COMMIT')


def clear(db):
    db.execute('BEGIN IMMEDIATE')
    try:
        generation = db.execute(BUMP).fetchone()[0]
        count = db.execute(CLEAR).rowcount
    except BaseException:
        db.execute('ROLLBACK')
        raise
    db.execute('COMMIT')
    return generation, count


def walk(db, routes, known, phase, log):
    began = perf_counter_ns()
    statuses = {'changed': 0, 'unchanged': 0, 'missing': 0}
    received = 0
    for slot in routes:
        before = perf_counter_ns()
        row = read(db, KEY_A, slot, known.get(slot, (None, None)))
        elapsed = perf_counter_ns() - before
        if row is None:
            status, length = 'missing', 0
        else:
            timestamp, payload, generation = row
            status = 'unchanged' if payload is None else 'changed'
            length = len(payload.encode()) if payload is not None else 0
            known[slot] = (timestamp, generation)
        statuses[status] += 1
        received += length
        log.append({'phase': phase, 'slot': slot, 'status': status, 'payload_bytes': length, 'sql_ns': elapsed})
    return {**statuses, 'sql_ns': perf_counter_ns() - began,
            'payload_bytes': received, 'events': log}


def fixture(index):
    return json.dumps({'title': f'Album {index:03d}', 'tracks': [
        {'id': f'{index:03d}-{j:03d}', 'title': f'Синтетический трек {j:03d}', 'duration': 180}
        for j in range(100)
    ]}, ensure_ascii=False, separators=(',', ':'))


def wire_profile(db):
    db.execute('PRAGMA foreign_keys=ON')
    db.executescript(sql(SCHEMA, 'CREATE TABLE account ('))
    db.executescript(sql(SCHEMA, 'CREATE TABLE account_source ('))
    for migration in ('MIGRATION', 'REVOCATION_MIGRATION', 'SNAPSHOT_TIMESTAMP_MIGRATION',
                      'CATALOG_GENERATION_MIGRATION'):
        db.executescript(string_constant(STORE, migration))
    for provider, profile, _, binding in (KEY_A, KEY_B, KEY_C):
        db.execute('INSERT INTO account VALUES (?,?,?,?,?)', (provider, profile, 'Fixture', '{}', binding))
    for provider, profile, _, _ in (KEY_A, KEY_C):
        db.execute('INSERT INTO account_source VALUES (?,?)', (provider, profile))


def run(path):
    db = sqlite3.connect(path, isolation_level=None)
    db.execute('PRAGMA journal_mode=WAL')
    wire_profile(db)
    routes = [f'album:{i:03d}' for i in range(RECORDS)]
    assert all(publish(db, KEY_A, slot, fixture(i), 0) == 'stored'
               for i, slot in enumerate(routes))
    sample = routes[0]
    for owner, title in ((KEY_C, 'Другой сервер'), (REGION_OTHER, 'Другой регион')):
        assert publish(db, owner, sample, json.dumps({'title': title}, ensure_ascii=False), 0) == 'stored'
    assert publish(db, KEY_A, 'liked', '[]', 0) == 'stored'
    assert publish(db, KEY_A, 'catalog-identity:album:000:equivalent:123', '{}', 0) == 'stored'
    assert db.execute('SELECT count(*) FROM music_snapshot').fetchone()[0] == 104
    db.close()

    db = sqlite3.connect(path, isolation_level=None)
    db.execute('PRAGMA foreign_keys=ON')
    known = {}
    result = {'cold_after_reopen': walk(db, routes, known, 'cold', [])}
    result['warm_reverse'] = walk(db, list(reversed(routes)), known, 'warm', [])
    bounded = dict(list(known.items())[-PAGE_LIMIT:])
    result['warm_reverse_last64'] = walk(db, list(reversed(routes)), bounded, 'last64', [])
    assert result['warm_reverse_last64']['unchanged'] == PAGE_LIMIT
    assert result['warm_reverse_last64']['changed'] == RECORDS - PAGE_LIMIT
    assert result['warm_reverse_last64']['payload_bytes'] == sum(len(fixture(i).encode()) for i in range(RECORDS - PAGE_LIMIT))
    assert result['cold_after_reopen']['changed'] == RECORDS
    assert result['warm_reverse']['unchanged'] == RECORDS and result['warm_reverse']['payload_bytes'] == 0
    assert result['cold_after_reopen']['payload_bytes'] == sum(len(fixture(i).encode()) for i in range(RECORDS))
    assert read(db, KEY_A, sample, known[sample])[1] is None
    assert json.loads(read(db, KEY_C, sample)[1]) == {'title': 'Другой сервер'}
    assert json.loads(read(db, REGION_OTHER, sample)[1]) == {'title': 'Другой регион'}
    assert read(db, KEY_B, sample) is None
    assert publish(db, KEY_B, sample, '{}', 0) == 'binding-changed'

    prior = known[sample]
    changed = fixture(0).replace('Album 000', 'Album New', 1)
    assert publish(db, KEY_A, sample, changed, 0) == 'stored'
    refresh = read(db, KEY_A, sample, prior)
    assert refresh[1:] == (changed, 0) and refresh[0] > prior[0]
    known[sample] = (refresh[0], refresh[2])
    result['single_revision'] = {'returned_bytes': len(refresh[1].encode()), 'new_receipt': True}

    db.execute('UPDATE account_source SET profile_id=? WHERE provider=?', (KEY_B[1], KEY_A[0]))
    assert read(db, KEY_A, sample, known[sample]) is None
    assert publish(db, KEY_A, sample, '{}', 0) == 'binding-changed'
    assert publish(db, KEY_B, sample, '{"title":"Synthetic profile B"}', 0) == 'stored'
    assert json.loads(read(db, KEY_B, sample)[1])['title'] == 'Synthetic profile B'
    db.execute('UPDATE account_source SET profile_id=? WHERE provider=?', (KEY_A[1], KEY_A[0]))
    db.execute('UPDATE account SET credential_ref=? WHERE provider=? AND profile_id=?',
               ('binding-a-v2', KEY_A[0], KEY_A[1]))
    rotated = (*KEY_A[:3], 'binding-a-v2')
    assert read(db, KEY_A, sample, known[sample]) is None
    assert publish(db, KEY_A, sample, '{}', 0) == 'binding-changed'
    assert read(db, rotated, sample, known[sample])[1] is None
    db.execute(REVOKE, (rotated[0], rotated[1], rotated[3]))
    db.execute(DELETE_ACCOUNT, rotated[:2])
    assert read(db, rotated, sample, known[sample]) is None
    assert read(db, KEY_C, sample) is not None
    result['profile_and_binding'] = {'same_profile_different_provider': True, 'region_isolation': True,
                                     'old_account_hidden': True, 'old_binding_hidden': True,
                                     'revocation_preserves_peer': True}

    generation, deleted = clear(db)
    assert generation == 1 and deleted == 2
    assert publish(db, KEY_C, sample, '{}', 0) == 'cache-cleared'
    assert read(db, KEY_C, sample) is None
    other = '_different'
    assert publish(db, KEY_C, 'liked', '[]', 1) == 'stored'
    assert publish(db, KEY_C, 'catalog-identity:album:000:equivalent:123', '{}', 1) == 'stored'
    assert publish(db, KEY_C, 'playlist:' + other, '{}', 1) == 'stored'
    assert clear(db) == (2, 1)
    assert read(db, KEY_C, 'liked') is not None
    assert read(db, KEY_C, 'catalog-identity:album:000:equivalent:123') is not None
    assert read(db, KEY_C, 'playlist:' + other) is None
    db.close()

    result['clear'] = {'generation': 2, 'old_publication_rejected': True,
                       'collection_and_association_preserved': True}
    result['scope'] = {'albums': RECORDS, 'synthetic_track_entries': RECORDS * 100,
                       'resident_page_limit_model': PAGE_LIMIT,
                       'network_calls': 0, 'uses_real_sql': True, 'rust_guard_model': True,
                       'full_run_is_sql_only_control': True, 'live_application': False}
    return result


READ = sql(STORE, 'SELECT saved_at_ms, CASE')
SAVE = sql(STORE, 'INSERT INTO music_snapshot (\n                provider, profile_id')
CURRENT = sql(STORE, 'SELECT EXISTS (SELECT 1 FROM account_source JOIN')
GENERATION = sql(STORE, 'SELECT generation FROM catalog_cache_generation')
BUMP = sql(STORE, 'UPDATE catalog_cache_generation SET generation=generation+1')
REVOKE = sql(STORE, 'INSERT INTO music_revoked (provider, profile_id, credential_ref)')
DELETE_ACCOUNT = sql(STORE.split('fn delete_account_snapshots(', 1)[1],
                     'DELETE FROM music_snapshot WHERE provider=?1 AND profile_id=?2')
CLEAR = re.sub(r'\{(CATALOG_[A-Z_]+)\}', lambda m: string_constant(BUDGET, m[1]),
               sql(STORE, 'DELETE FROM music_snapshot WHERE {CATALOG_DETAIL_SLOTS}'))

with tempfile.TemporaryDirectory(prefix='md141-') as tmp:
    report = run(Path(tmp) / 'fixture.sqlite3')
report['runtime'] = {'git_sha': subprocess.check_output(['git', '-C', str(ROOT), 'rev-parse', 'HEAD'],
                                                        text=True).strip(),
                     'sqlite': sqlite3.sqlite_version, 'python': platform.python_version(),
                     'machine': platform.machine()}
json.dump(report, sys.stdout, ensure_ascii=False, indent=2)
print()
