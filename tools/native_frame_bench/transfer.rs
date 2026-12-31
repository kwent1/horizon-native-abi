//! Isolate reply formatting, stack traffic and the ID gather from game traversal.
//! The live runs separately time real DLL dispatch, the client query and the full hook.
use std::hint::black_box;
use std::time::Instant;

type Ids = [u32; 64];

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Row {
    epoch: u64,
    id: u32,
    reserved: u32,
}

#[inline(never)]
fn rows(ids: &Ids, n: usize, epoch: u64) -> [u32; 32] {
    let mut buffer = [Row::default(); 64];
    let dst = black_box(&mut buffer);
    for (r, &id) in dst.iter_mut().zip(&ids[..n]) {
        *r = Row {
            epoch,
            id,
            reserved: 0,
        };
    }
    let src = black_box(&buffer);
    let mut out = [0; 32];
    for (slot, r) in out.iter_mut().zip(&src[..n]) {
        *slot = r.id;
    }
    out
}

#[inline(never)]
fn compact(ids: &Ids, n: usize, _: u64) -> [u32; 32] {
    let mut buffer = [0; 64];
    black_box(&mut buffer)[..n].copy_from_slice(&ids[..n]);
    let mut out = [0; 32];
    out.copy_from_slice(&black_box(&buffer)[..n]);
    out
}

#[inline(never)]
fn direct(ids: &Ids, n: usize, _: u64) -> [u32; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(&ids[..n]);
    out
}

fn main() {
    let cases: [(&str, fn(&Ids, usize, u64) -> [u32; 32]); 3] =
        [("direct", direct), ("rows", rows), ("compact", compact)];
    let ids = std::array::from_fn(|i| 101 + i as u32);
    let expected: [u32; 32] = std::array::from_fn(|i| 101 + i as u32);
    println!("round,case,calls,ns,checksum");
    let count = 500_000;
    for round in 0..=18 {
        for pos in 0..3 {
            let (name, copy) = cases[(round + pos) % 3];
            assert_eq!(copy(&ids, 32, 17), expected);
            let mut checksum = 0u64;
            let start = Instant::now();
            for i in 0..count {
                let out = black_box(copy(black_box(&ids), black_box(32), black_box(17)));
                checksum += u64::from(out[i % 32]);
            }
            let ns = start.elapsed().as_nanos();
            assert_eq!(checksum, (101 + 132) * (count as u64 / 2));
            if round != 0 {
                println!("{round},{name},{count},{ns},{checksum}");
            }
        }
    }
}
