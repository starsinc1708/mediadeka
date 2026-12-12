import argparse
import hashlib
import json
import os
import platform
import tempfile
import time
from collections import Counter
from pathlib import Path

for variable in ("OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS", "OMP_NUM_THREADS"):
    os.environ[variable] = "1"

import numpy as np
import onnxruntime as ort
import psutil
import scipy
from scipy.io import wavfile
from scipy.signal import resample_poly

MODELS = {
    "msd-musicnn-1": (187, 200, "49668ffec47e52e94b96f45930bb46a28a1368d4bdfb5c05378fa834aca616e1"),
    "discogs-effnet-bsdynamic-1": (128, 1280, "a280825b334797cf677939db8cd5762c0392aedd0ca6415dbc1cd083f045e43c"),
}
RATE = 16000
WINDOWS = 8


def digest(data):
    return hashlib.sha256(data).hexdigest()


def mel_filters():
    step = np.log(6.4) / 27
    mel = np.linspace(0, 15 + np.log(8) / step, 98)
    hz = np.where(mel < 15, mel * 200 / 3, 1000 * np.exp((mel - 15) * step))
    bins = np.fft.rfftfreq(512, 1 / RATE)[:, None]
    rising = (bins - hz[:-2]) / (hz[1:-1] - hz[:-2])
    falling = (hz[2:] - bins) / (hz[2:] - hz[1:-1])
    return np.maximum(0, np.minimum(rising, falling)) * 2 / (hz[2:] - hz[:-2])


FILTERS = mel_filters()


def patches(samples, length):
    frames = np.lib.stride_tricks.sliding_window_view(samples, 512)[::256]
    if len(frames) < length * WINDOWS:
        raise ValueError("short recording")
    starts = np.linspace(0, len(frames) - length, WINDOWS, dtype=int)
    selected = np.stack([frames[i:i + length] for i in starts])
    if not np.all(np.isfinite(selected)) or np.any(~selected.any(axis=(1, 2))):
        raise ValueError("silent or invalid window")
    power = np.abs(np.fft.rfft(selected * np.hanning(512))) ** 2
    return np.log10(1 + 10000 * (power @ FILTERS)).astype(np.float32)


def unit(x):
    norm = np.linalg.norm(x, axis=-1, keepdims=True)
    if np.any(norm == 0) or not np.isfinite(norm).all():
        raise ValueError("invalid embedding")
    return x / norm


def pool(values, normalize_first):
    normalized = unit(values)
    windows = normalized if normalize_first else values
    return unit(windows.mean(axis=1, dtype=np.float64)).astype("<f4")


def evaluate(embeddings, labels, triples):
    scores = embeddings.astype(np.float64) @ embeddings.astype(np.float64).T
    np.fill_diagonal(scores, -np.inf)
    if labels is None:
        margins = [(scores[a, p] - scores[a, n], scores[p, a] - scores[p, n]) for a, p, n in triples]
        wins = np.asarray(margins) > 0
        return dict(triplets=len(triples), correct_pairs=int(wins.all(axis=1).sum()),
                    correct_directions=int(wins.sum()), mean_margin=float(np.mean(margins)))
    nearest = np.argsort(-scores, axis=1, kind="stable")[:, :4]
    hits = labels[nearest] == labels[:, None]
    result = dict(genre_top1=int(hits[:, 0].sum()), genre_precision4=float(hits.mean()))
    if triples:
        margins = [scores[a, p] - scores[a, n] for a, p, n in triples]
        result.update(triples=len(triples), correct=sum(int(m > 0) for m in margins),
                      mean_margin=float(np.mean(margins)))
    return result


def probe(bpm, transpose):
    time_axis = np.arange(30 * RATE) / RATE
    beat = time_axis * bpm / 60
    chord = np.array([0, 4, 7, 12])[beat.astype(int) % 4]
    frequency = 220 * 2 ** ((chord + transpose) / 12)
    return 0.6 * np.sin(np.cumsum(frequency) * 2 * np.pi / RATE) * (1 - beat % 1)


def listener_triples(records):
    if not records or len(records) % 3:
        raise ValueError("expected complete triplets")
    triples = []
    for i in range(0, len(records), 3):
        votes = [r["votes"] for r in records[i:i + 3]]
        if any(type(v) is not int or v < 0 for v in votes) or sum(votes) < 5 or 4 * max(votes) < 3 * sum(votes):
            raise ValueError("insufficient agreement on outlier")
        n = i + votes.index(max(votes))
        a, p = (j for j in range(i, i + 3) if j != n)
        triples.append((a, p, n))
    return triples


def corpus(manifest):
    records = json.loads(manifest.read_text(encoding="utf-8"))
    if len({r["sha256"] for r in records}) != len(records):
        raise ValueError("duplicate recording")
    for record in records:
        name = record["file"]
        if Path(name).name != name or not name.endswith(".wav"):
            raise ValueError("invalid local file name")
        path = manifest.parent / name
        if digest(path.read_bytes()) != record["sha256"]:
            raise ValueError("corpus mismatch")
    return records


def read_track(path):
    rate, pcm = wavfile.read(path)
    if rate != 22050 or pcm.ndim != 1 or pcm.dtype != np.int16:
        raise ValueError("expected mono 22050 Hz signed PCM16")
    return resample_poly(pcm.astype(np.float64) / 32768, 320, 441)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("model", choices=MODELS)
    parser.add_argument("--directml", action="store_true")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--triples", type=Path)
    mode.add_argument("--odd-one-out", type=Path)
    args = parser.parse_args()
    root = args.directory
    manifest = args.odd_one_out or root / "corpus.json"
    records = corpus(manifest)
    if args.odd_one_out:
        labels = None
        triples = listener_triples(records)
    else:
        labels = np.array([r["genre"] for r in records])
        if len(records) != 50 or len(set(labels)) != 10 or any((labels == k).sum() != 5 for k in set(labels)):
            raise ValueError("expected five tracks per genre")
        triples = json.loads(args.triples.read_text(encoding="utf-8")) if args.triples else []
        if any(len(t) != 3 or len(set(t)) != 3 or any(type(i) is not int or not 0 <= i < 50 for i in t)
               for t in triples):
            raise ValueError("expected distinct anchor, positive, negative indices")
    length, dim, sha = MODELS[args.model]
    model = root / (args.model + ".onnx")
    if digest(model.read_bytes()) != sha:
        raise ValueError("model digest mismatch")
    options = ort.SessionOptions()
    options.intra_op_num_threads = options.inter_op_num_threads = 1
    options.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    provider = "DmlExecutionProvider" if args.directml else "CPUExecutionProvider"
    if provider not in ort.get_available_providers():
        raise RuntimeError(f"unavailable provider: {provider}")
    if args.directml:
        if args.model == "msd-musicnn-1":
            options.graph_optimization_level = ort.GraphOptimizationLevel.ORT_DISABLE_ALL
        options.enable_mem_pattern = False
        options.enable_profiling = True
        options.profile_file_prefix = str(Path(tempfile.gettempdir()) / f"md133-{os.getpid()}")
    session = ort.InferenceSession(str(model), options, providers=[provider])
    session.disable_fallback()

    def infer(batch):
        values, = session.run(["embeddings"], {"melspectrogram": batch})
        if values.shape != (WINDOWS, dim):
            raise ValueError("unexpected embedding shape")
        return values

    controls = np.stack([infer(patches(probe(*p), length)) for p in [(120, 0), (150, 0), (120, 2)]])
    nodes = Counter()
    if args.directml:
        profile = Path(session.end_profiling())
        try:
            events = json.loads(profile.read_text(encoding="utf-8"))
            nodes.update(event["args"]["provider"] for event in events
                         if event.get("cat") == "Node" and event.get("args", {}).get("provider"))
        finally:
            profile.unlink()
        if not nodes[provider]:
            raise RuntimeError("no DirectML execution in control probes")
    process = psutil.Process()
    results = []
    for _ in range(3):
        wall, cpu, vectors = [], [], []
        for record in records:
            batch = patches(read_track(manifest.parent / record["file"]), length)
            start = time.perf_counter_ns()
            before = time.process_time_ns()
            vectors.append(infer(batch))
            cpu.append(time.process_time_ns() - before)
            wall.append(time.perf_counter_ns() - start)
        memory = process.memory_info()
        result = dict(wall_ns=wall, cpu_ns=cpu, rss_bytes=memory.rss,
                      peak_rss_bytes=getattr(memory, "peak_wset", None))
        for mode, normalize in [("mean_l2", False), ("l2_mean_l2", True)]:
            pooled = pool(np.stack(vectors), normalize)
            base, tempo, key = pool(controls, normalize)
            result[mode] = dict(sha256=digest(pooled.tobytes()), tempo_cos=float(base @ tempo),
                                key_cos=float(base @ key), **evaluate(pooled, labels, triples))
        results.append(result)
    for mode in ("mean_l2", "l2_mean_l2"):
        if len({run[mode]["sha256"] for run in results}) != 1:
            raise RuntimeError("non-deterministic embeddings")
    print(json.dumps(dict(model=args.model, model_sha256=sha, model_bytes=model.stat().st_size,
                          dimension=dim, windows=WINDOWS, frames=length, platform=platform.platform(),
                          python=platform.python_version(), numpy=np.__version__, scipy=scipy.__version__,
                          runtime=ort.__version__, providers=session.get_providers(), control_nodes=nodes,
                          manifest_sha256=digest(manifest.read_bytes()),
                          triples_sha256=digest(args.triples.read_bytes()) if args.triples else None,
                          results=results), allow_nan=False, indent=2))


if __name__ == "__main__":
    main()
