use std::{
    cmp::{Ordering, Reverse},
    collections::BinaryHeap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering as AtomicOrdering},
    },
};

const MAX_DIM: usize = 4_096;
const MAX_LIMIT: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Partition {
    profile: u64,
    model: u64,
    version: u64,
    dim: usize,
}

#[derive(Clone, Copy)]
struct Row {
    id: u64,
    verified_content: Option<u64>,
}

struct Snapshot {
    partition: Partition,
    rows: Vec<Row>,
    vectors: Vec<f32>,
}

#[derive(Clone, Copy, Debug)]
struct Hit {
    id: u64,
    cosine: f64,
}

impl Ord for Hit {
    fn cmp(&self, other: &Self) -> Ordering {
        self.cosine
            .total_cmp(&other.cosine)
            .then_with(|| other.id.cmp(&self.id))
    }
}

impl PartialOrd for Hit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Hit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Hit {}

fn decode(dim: usize, blob: &[u8]) -> Option<Vec<f32>> {
    if !(1..=MAX_DIM).contains(&dim) || blob.len() != dim * size_of::<f32>() {
        return None;
    }
    let input: Vec<_> = blob
        .as_chunks::<4>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
        .collect();
    if input.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let norm = input
        .iter()
        .map(|&value| f64::from(value).powi(2))
        .sum::<f64>()
        .sqrt();
    (norm > 0.0).then(|| {
        input
            .into_iter()
            .map(|value| (f64::from(value) / norm) as f32)
            .collect()
    })
}

impl Snapshot {
    fn new(partition: Partition) -> Option<Self> {
        if !(1..=MAX_DIM).contains(&partition.dim) || partition.version == 0 {
            return None;
        }
        Some(Self {
            partition,
            rows: Vec::new(),
            vectors: Vec::new(),
        })
    }

    fn append(&mut self, partition: Partition, row: Row, blob: &[u8]) -> bool {
        if self.partition != partition || self.rows.last().is_some_and(|last| last.id >= row.id) {
            return false;
        }
        let Some(vector) = decode(partition.dim, blob) else {
            return false;
        };
        self.rows.push(row);
        self.vectors.extend(vector);
        true
    }

    fn nearest(
        &self,
        partition: Partition,
        seed: u64,
        limit: usize,
        stop: &AtomicBool,
    ) -> Option<Vec<Hit>> {
        if self.partition != partition || !(1..=MAX_LIMIT).contains(&limit) {
            return None;
        }
        let index = self.rows.binary_search_by_key(&seed, |row| row.id).ok()?;
        let content = self.rows[index].verified_content;
        let query = &self.vectors[index * partition.dim..(index + 1) * partition.dim];
        let mut best = BinaryHeap::with_capacity(limit);
        for (row, candidate) in self
            .rows
            .iter()
            .zip(self.vectors.chunks_exact(partition.dim))
        {
            if stop.load(AtomicOrdering::Relaxed) {
                return None;
            }
            if row.id == seed || (content.is_some() && row.verified_content == content) {
                continue;
            }
            let cosine = query
                .iter()
                .zip(candidate)
                .map(|(&left, &right)| f64::from(left) * f64::from(right))
                .sum::<f64>()
                .clamp(-1.0, 1.0);
            let hit = Reverse(Hit { id: row.id, cosine });
            if best.len() < limit {
                best.push(hit);
            } else if let Some(mut worst) = best.peek_mut()
                && hit < *worst
            {
                *worst = hit;
            }
        }
        (!stop.load(AtomicOrdering::Relaxed)).then(|| {
            best.into_sorted_vec()
                .into_iter()
                .map(|Reverse(hit)| hit)
                .collect()
        })
    }
}

fn blob(vector: &[f32]) -> Vec<u8> {
    vector
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

#[test]
fn partitions_and_exact_copy_evidence_are_independent_of_cosine() {
    let partition = Partition {
        profile: 1,
        model: 4,
        version: 3,
        dim: 2,
    };
    let mut snapshot = Snapshot::new(partition).unwrap();
    let seed = Row {
        id: 1,
        verified_content: Some(12),
    };
    let bytes = blob(&[1.0, 0.0]);
    for different in [
        Partition {
            profile: 2,
            ..partition
        },
        Partition {
            model: 9,
            ..partition
        },
        Partition {
            version: 4,
            ..partition
        },
        Partition {
            dim: 3,
            ..partition
        },
    ] {
        assert!(!snapshot.append(different, seed, &bytes));
        assert!(
            snapshot
                .nearest(different, 1, 3, &AtomicBool::new(false))
                .is_none()
        );
    }
    for invalid in [
        &[][..],
        &bytes[..7],
        &blob(&[0.0, 0.0]),
        &blob(&[f32::NAN, 1.0]),
        &blob(&[f32::INFINITY, 0.0]),
    ] {
        assert!(!snapshot.append(partition, seed, invalid));
    }
    assert!(snapshot.append(partition, seed, &bytes));
    assert!(!snapshot.append(partition, seed, &bytes));
    for (id, verified_content, vector) in [
        (2, Some(12), [1.0, 0.0]),
        (3, None, [2.0, 0.0]),
        (4, Some(13), [3.0, 0.0]),
        (5, None, [0.0, 1.0]),
        (6, None, [-1.0, 0.0]),
    ] {
        assert!(snapshot.append(
            partition,
            Row {
                id,
                verified_content
            },
            &blob(&vector)
        ));
    }
    let live = AtomicBool::new(false);
    let top = |snapshot: &Snapshot, seed, limit| {
        snapshot
            .nearest(partition, seed, limit, &live)
            .unwrap()
            .iter()
            .map(|hit| hit.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(top(&snapshot, 1, 3), [3, 4, 5]);
    assert_eq!(top(&snapshot, 1, 1), [3]);
    assert_eq!(top(&snapshot, 3, 4), [1, 2, 4, 5]);
    assert!(snapshot.nearest(partition, 1, 0, &live).is_none());
    assert!(snapshot.nearest(partition, 99, 3, &live).is_none());
    assert!(
        snapshot
            .nearest(partition, 1, 3, &AtomicBool::new(true))
            .is_none()
    );

    let mut active = Arc::new(snapshot);
    let previous_reader = Arc::clone(&active);
    let mut rebuilt = Snapshot::new(partition).unwrap();
    assert!(rebuilt.append(partition, seed, &bytes));
    assert!(rebuilt.append(
        partition,
        Row {
            id: 5,
            verified_content: None
        },
        &bytes
    ));
    active = Arc::new(rebuilt);
    assert_eq!(top(&active, 1, 3), [5]);
    assert_eq!(top(&previous_reader, 1, 3), [3, 4, 5]);
}

#[test]
#[ignore = "bounded synthetic benchmark, no target performance assertion"]
fn synthetic_10k_50k_flat_top20() {
    use std::{hint::black_box, time::Instant};

    const WARM_QUERIES: u64 = 10;
    const TIMED_QUERIES: u64 = 100;
    let partition = Partition {
        profile: 1,
        model: 4,
        version: 3,
        dim: 64,
    };
    let active = AtomicBool::new(false);
    for (round, sizes) in [[10_000_u64, 50_000], [50_000, 10_000]]
        .into_iter()
        .enumerate()
    {
        for rows in sizes {
            let start_build = Instant::now();
            let mut snapshot = Snapshot::new(partition).unwrap();
            let mut value = 17_u64;
            for id in 0..rows {
                let vector: Vec<_> = (0..partition.dim)
                    .map(|_| {
                        value = value
                            .wrapping_mul(6_364_136_223_846_793_005)
                            .wrapping_add(1);
                        ((value >> 40) as i32 - (1 << 23)) as f32
                    })
                    .collect();
                assert!(snapshot.append(
                    partition,
                    Row {
                        id,
                        verified_content: None
                    },
                    &blob(&vector)
                ));
            }
            let build_us = start_build.elapsed().as_micros();
            for seed in 0..WARM_QUERIES {
                black_box(snapshot.nearest(partition, seed, 20, &active).unwrap());
            }
            let mut samples_ns = Vec::with_capacity(TIMED_QUERIES as usize);
            for seed in WARM_QUERIES..WARM_QUERIES + TIMED_QUERIES {
                let start = Instant::now();
                let hits = black_box(snapshot.nearest(partition, seed, 20, &active).unwrap());
                samples_ns.push(start.elapsed().as_nanos());
                assert_eq!(hits.len(), 20);
            }
            let mut ranked = samples_ns.clone();
            ranked.sort_unstable();
            let quantile = |percent: usize| ranked[(ranked.len() * percent).div_ceil(100) - 1];
            println!(
                "round={} rows={} dim={} n={} p50_ns={} p95_ns={} p99_ns={} build_us={} vectors_bytes={} row_bytes={} reserved_bytes={}",
                round + 1,
                rows,
                partition.dim,
                samples_ns.len(),
                quantile(50),
                quantile(95),
                quantile(99),
                build_us,
                snapshot.vectors.len() * size_of::<f32>(),
                snapshot.rows.len() * size_of::<Row>(),
                snapshot.rows.capacity() * size_of::<Row>()
                    + snapshot.vectors.capacity() * size_of::<f32>(),
            );
            println!("raw_ns round={} rows={}: {samples_ns:?}", round + 1, rows);
        }
    }
}
