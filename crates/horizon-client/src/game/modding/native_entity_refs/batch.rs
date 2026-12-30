//! Bounded, owned answers with scratch space private to the calling thread.
use std::cell::Cell;

thread_local! {
    static SCRATCH: Cell<Vec<u32>> = const { Cell::new(Vec::new()) };
}

pub(crate) fn collect(
    query: impl FnOnce(Vec<u32>) -> Option<Vec<u32>>,
) -> Option<(u32, [u32; 64])> {
    // Taking ownership keeps a nested query from borrowing an active buffer.
    let mut ids = query(SCRATCH.take())?;
    let mut out = [0; 64];
    let n = out.len().min(ids.len());
    out[..n].copy_from_slice(&ids[..n]);
    let count = u32::try_from(ids.len()).unwrap_or(u32::MAX);
    if ids.capacity() <= 4096 {
        ids.clear();
        SCRATCH.set(ids);
    }
    Some((count, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuses_capacity_without_leaking_old_ids_or_aliasing_the_answer() {
        let mut ptr = std::ptr::null();
        let first = collect(|mut ids| {
            ids.extend(1..=64);
            ptr = ids.as_ptr();
            Some(ids)
        })
        .unwrap();
        let next = collect(|mut ids| {
            assert_eq!(ids.as_ptr(), ptr);
            assert!(ids.is_empty());
            ids.push(u32::MAX);
            Some(ids)
        })
        .unwrap();
        assert_eq!(first, (64, std::array::from_fn(|i| i as u32 + 1)));
        assert_eq!(next.0, 1);
        assert_eq!(next.1[0], u32::MAX);
        assert_eq!(next.1[1..], [0; 63]);
        assert_eq!(collect(Some), Some((0, [0; 64])));
    }

    #[test]
    fn overflow_reports_the_full_count_and_nested_queries_are_independent() {
        let (count, found) = collect(|mut outer| {
            outer.extend(1..=65);
            let (_, inner) = collect(|mut ids| {
                ids.push(77);
                Some(ids)
            })
            .unwrap();
            assert_eq!(inner[0], 77);
            Some(outer)
        })
        .unwrap();
        assert_eq!(count, 65);
        assert_eq!(found, std::array::from_fn(|i| i as u32 + 1));
    }

    #[test]
    fn transient_large_results_and_invalid_queries_leave_no_residue() {
        assert_eq!(collect(|_| None), None);
        let (n, _) = collect(|mut v| {
            v.resize(4097, 7);
            Some(v)
        })
        .unwrap();
        assert_eq!(n, 4097);
        assert_eq!(SCRATCH.take().capacity(), 0);
    }
}
