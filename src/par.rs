//! Runs a per-item job on a few threads and keeps the item order.
//!
//! Rule for every reader that uses this: per-file work must not touch shared state (take the old per-file
//! state in, give the new state out). Work across files runs after the merge, on one thread.

/// Threads for a first read: the available cores, at most 8 (the gain stops near the performance cores).
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get()).min(8)
}

/// `f` over `items` on up to `threads` scoped threads, in contiguous chunks; results come back in input order.
/// Below 8 items (or with one thread) it runs on this thread: a thread start costs more than a small parse.
pub fn par_map<T: Send, R: Send>(items: Vec<T>, threads: usize, f: impl Fn(T) -> R + Sync) -> Vec<R> {
    let n = threads.min(items.len() / 4).max(1);
    if n == 1 {
        return items.into_iter().map(f).collect();
    }
    let size = items.len().div_ceil(n);
    let mut chunks: Vec<Vec<T>> = Vec::with_capacity(n);
    let mut it = items.into_iter();
    loop {
        let c: Vec<T> = it.by_ref().take(size).collect();
        if c.is_empty() {
            break;
        }
        chunks.push(c);
    }
    let f = &f;
    std::thread::scope(|s| {
        let hs: Vec<_> =
            chunks.into_iter().map(|c| s.spawn(move || c.into_iter().map(f).collect::<Vec<R>>())).collect();
        hs.into_iter().flat_map(|h| h.join().expect("parse thread panicked")).collect()
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn keeps_order() {
        let v: Vec<u32> = (0..1000).collect();
        for t in [1, 3, 8] {
            assert_eq!(super::par_map(v.clone(), t, |x| x * 2), v.iter().map(|x| x * 2).collect::<Vec<_>>());
        }
    }
}
