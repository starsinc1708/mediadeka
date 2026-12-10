import array, math, statistics, subprocess, sys, tempfile, time, wave
from pathlib import Path

RATE = 22050
STEP = RATE // 2
MIN_OVERLAP = 80


def run(*args):
    return subprocess.check_output(['ffmpeg', '-nostdin', '-v', 'error', *map(str, args)])


def sample(path, seed, *, tail=None, seconds=28, silent=False):
    out = array.array('h')
    for i in range(RATE * seconds):
        block, offset = divmod(i, STEP)
        t = i / RATE
        s = tail if tail is not None and block >= 40 else seed
        chord = (0, 3, 5, 7, 10, 12, 14, 17)
        notes = [chord[(s * (v + 1) + block * (v + 3) + block // (v + 2)) % 8]
                 for v in range(3)]
        envelope = min(offset / 700, 1, (STEP - offset) / 700)
        value = sum(math.sin(2 * math.pi * 140 * (2 ** ((note + 4 * v) / 12)) * t)
                    / (v + 2) for v, note in enumerate(notes))
        out.append(0 if silent else int(11000 * envelope * value))
    if sys.byteorder != 'little':
        out.byteswap()
    with wave.open(str(path), 'wb') as f:
        f.setparams((1, 2, RATE, 0, 'NONE', 'not compressed'))
        f.writeframes(out.tobytes())


def fp(path, *args):
    raw = run('-protocol_whitelist', 'file,pipe', '-i', path, *args,
              '-algorithm', 1, '-f', 'chromaprint', '-fp_format', 'raw', 'pipe:1')
    assert len(raw) % 4 == 0
    return tuple(int.from_bytes(raw[i:i + 4], 'little') for i in range(0, len(raw), 4))


def compare(reference, query):
    hits = []
    for shift in range(-48, 73):
        start = max(0, shift)
        qstart = max(0, -shift)
        count = min(len(reference) - start, len(query) - qstart)
        if count < MIN_OVERLAP:
            continue
        delta = [a ^ b for a, b in zip(reference[start:start + count], query[qstart:qstart + count])]
        exact = sum(x == 0 for x in delta) / count
        bits = 1 - sum(x.bit_count() for x in delta) / (32 * count)
        hits.append((bits, exact, count, -abs(shift), shift))
    return max(hits, default=None)


with tempfile.TemporaryDirectory(prefix='md147-local-') as tmp:
    p = Path(tmp)
    files = {key: p / f'{key}.wav' for key in ('A', 'B', 'ALT', 'UNKNOWN', 'SILENCE', 'SHORT')}
    for key, seed, tail, seconds, silent in [('A', 1, None, 28, False),
        ('B', 7, None, 28, False), ('ALT', 1, 4, 28, False),
        ('UNKNOWN', 5, None, 28, False), ('SILENCE', 1, None, 28, True),
        ('SHORT', 1, None, 1, False)]:
        sample(files[key], seed, tail=tail, seconds=seconds, silent=silent)
    for key, ext, params in [('FLAC', 'flac', ('-c:a', 'flac')),
                              ('MP3', 'mp3', ('-c:a', 'libmp3lame', '-b:a', '128k')),
                              ('TRIM', 'wav', ('-ss', '4', '-t', '16'))]:
        files[key] = p / f'{key}.{ext}'
        run('-protocol_whitelist', 'file,pipe', '-i', files['A'], *params, files[key])
    fingerprints = {key: fp(path) for key, path in files.items()}
    by_ms = []
    for _ in range(7):
        start = time.perf_counter()
        assert fp(files['FLAC']) == fingerprints['A']
        by_ms.append((time.perf_counter() - start) * 1000)
    print('FLAC extraction median_ms', round(statistics.median(by_ms), 1))
    print('frames', {k: len(v) for k, v in fingerprints.items()})
    print('distinct_frames', {k: len(set(v)) for k, v in fingerprints.items()})
    for key in ('FLAC', 'MP3', 'TRIM', 'ALT', 'B', 'UNKNOWN', 'SILENCE', 'SHORT'):
        scores = {ref: compare(fingerprints[ref], fingerprints[key]) for ref in ('A', 'B', 'ALT')}
        print(key, {ref: None if hit is None else
                    (round(hit[0], 4), round(hit[1], 4), hit[2], hit[4])
                    for ref, hit in scores.items()})
    prefix_a = fp(files['A'], '-t', '18')
    prefix_alt = fp(files['ALT'], '-t', '18')
    assert fingerprints['A'] == fingerprints['FLAC'] == fingerprints['MP3']
    assert fingerprints['A'] != fingerprints['ALT']
    assert prefix_a and prefix_a == prefix_alt
    assert not fingerprints['SHORT']
    assert len(set(fingerprints['SILENCE'])) == 1
    assert compare(fingerprints['A'], fingerprints['FLAC'])[0] == 1
    trim_a = compare(fingerprints['A'], fingerprints['TRIM'])
    trim_alt = compare(fingerprints['ALT'], fingerprints['TRIM'])
    assert trim_a == trim_alt and trim_a[4] == 32
    assert max(compare(fingerprints[ref], fingerprints['UNKNOWN'])[0]
               for ref in ('A', 'B', 'ALT')) < 0.80
    print('equal_prefix_frames', len(prefix_a), 'bytes', 4 * len(prefix_a),
          'full_lengths', len(fingerprints['A']), len(fingerprints['ALT']))
