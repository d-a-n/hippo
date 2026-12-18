//! Small, dependency-free clustering helpers for the merge phase.

use std::collections::BTreeMap;

/// Cosine similarity in `[-1, 1]`; returns 0.0 for empty / zero / mismatched vectors.
pub fn cosine_sim(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na <= f32::EPSILON || nb <= f32::EPSILON {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// DBSCAN over cosine *distance* (`1 - cosine_sim`).
///
/// * `eps` – max cosine distance for two points to be neighbours.
/// * `min_pts` – min neighbourhood size (including the point itself) for a core point.
///
/// Returns clusters as sorted index lists (noise points are omitted), ordered by
/// their smallest member index so results are deterministic.
pub fn dbscan_cosine(vectors: &[Vec<f32>], eps: f32, min_pts: usize) -> Vec<Vec<usize>> {
    let n = vectors.len();
    let min_pts = min_pts.max(1);
    let neighbours = |i: usize| -> Vec<usize> {
        (0..n)
            .filter(|&j| 1.0 - cosine_sim(&vectors[i], &vectors[j]) <= eps)
            .collect()
    };

    const UNVISITED: i64 = -2;
    const NOISE: i64 = -1;
    let mut label = vec![UNVISITED; n];
    let mut next_cluster = 0i64;

    for i in 0..n {
        if label[i] != UNVISITED {
            continue;
        }
        let nb = neighbours(i);
        if nb.len() < min_pts {
            label[i] = NOISE;
            continue;
        }
        let cid = next_cluster;
        next_cluster += 1;
        label[i] = cid;
        let mut queue: Vec<usize> = nb;
        let mut qi = 0;
        while qi < queue.len() {
            let j = queue[qi];
            qi += 1;
            if label[j] == NOISE {
                label[j] = cid; // border point
            }
            if label[j] != UNVISITED {
                continue;
            }
            label[j] = cid;
            let nbj = neighbours(j);
            if nbj.len() >= min_pts {
                queue.extend(nbj);
            }
        }
    }

    let mut out: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, l) in label.iter().enumerate() {
        if *l >= 0 {
            out.entry(*l).or_default().push(i);
        }
    }
    out.into_values().collect()
}

/// Group indices by identical non-empty key; only groups with >= 2 members are returned.
pub fn group_by_key(keys: &[Option<String>]) -> Vec<Vec<usize>> {
    let mut map: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, k) in keys.iter().enumerate() {
        if let Some(k) = k.as_deref().filter(|k| !k.trim().is_empty()) {
            map.entry(k).or_default().push(i);
        }
    }
    let mut groups: Vec<Vec<usize>> = map.into_values().filter(|g| g.len() >= 2).collect();
    groups.sort_by_key(|g| g[0]);
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_basics() {
        assert!((cosine_sim(&[1.0, 0.0], &[1.0, 0.0]) - 1.0).abs() < 1e-6);
        assert!(cosine_sim(&[1.0, 0.0], &[0.0, 1.0]).abs() < 1e-6);
        assert_eq!(cosine_sim(&[0.0, 0.0], &[1.0, 0.0]), 0.0);
        assert_eq!(cosine_sim(&[1.0], &[1.0, 2.0]), 0.0);
    }

    #[test]
    fn dbscan_finds_two_clusters_and_noise() {
        let v = vec![
            vec![1.0, 0.0],
            vec![0.99, 0.05],
            vec![0.98, 0.1],
            vec![0.0, 1.0],
            vec![0.05, 0.99],
            vec![-1.0, -1.0], // noise
        ];
        let c = dbscan_cosine(&v, 0.05, 2);
        assert_eq!(c, vec![vec![0, 1, 2], vec![3, 4]]);
    }

    #[test]
    fn group_by_key_skips_singletons_and_empty() {
        let keys = vec![
            Some("a".to_string()),
            Some("b".into()),
            Some("a".into()),
            None,
            Some("".into()),
            Some("".into()),
        ];
        assert_eq!(group_by_key(&keys), vec![vec![0, 2]]);
    }
}
