//! Owned client query. The guest retains its inline rows, never the host Vec.
use super::{Client, Host};

pub const TOO_MANY: i32 = -5;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct EntityRow {
    pub epoch: u64,
    pub id: u32,
    pub reserved: u32,
}

/// The guest supplies room for capacity initialized rows. The host writes
/// exactly the returned count and retains neither pointer. Negative = failure.
pub type Query = unsafe extern "C" fn(u64, *const Bounds, *mut EntityRow, u32) -> i32;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct EntityHost {
    pub base: Host,
    pub query: Option<Query>,
}

pub struct EntityBatch {
    rows: [EntityRow; 64],
    len: usize,
}

impl EntityBatch {
    pub fn rows(&self) -> &[EntityRow] {
        &self.rows[..self.len]
    }
}

impl Client {
    pub(super) fn query(&self, min: [f64; 3], max: [f64; 3]) -> Option<EntityBatch> {
        let query = self.entities?;
        let mut batch = EntityBatch {
            rows: [EntityRow::default(); 64],
            len: 0,
        };
        let bounds = Bounds { min, max };
        // SAFETY: the callback is scoped and receives a live input and a disjoint, writable output.
        let n = unsafe {
            query(
                self.handle,
                &bounds,
                batch.rows.as_mut_ptr(),
                batch.rows.len() as u32,
            )
        };
        batch.len = usize::try_from(n).ok()?;
        (batch.len <= batch.rows.len()).then_some(batch)
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<Bounds>() == 48);
    assert!(size_of::<EntityRow>() == 16);
    assert!(std::mem::offset_of!(EntityHost, query) == 48);
    assert!(size_of::<EntityHost>() == 56);
};
