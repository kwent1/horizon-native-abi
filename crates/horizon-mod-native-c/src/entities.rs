//! Owned client query. The guest retains its inline rows, never the host Vec.
use super::{Client, Host, Item};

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

/// Optional suffix. The original row function remains at its existing offset.
pub type QueryIds = unsafe extern "C" fn(u64, *const Bounds, *mut u32, u32) -> i32;

#[repr(C)]
pub struct IdHost {
    pub rows: EntityHost,
    pub call: Item,
    pub query_ids: Option<QueryIds>,
}

/// A network ID is scoped to the current world. This result owns its storage.
pub struct EntityIds {
    ids: [u32; 64],
    len: usize,
}

impl EntityIds {
    pub fn ids(&self) -> &[u32] {
        &self.ids[..self.len]
    }
}

impl From<EntityBatch> for EntityIds {
    fn from(batch: EntityBatch) -> Self {
        let mut ids = [0; 64];
        for (slot, row) in ids.iter_mut().zip(batch.rows()) {
            *slot = row.id;
        }
        Self {
            ids,
            len: batch.len,
        }
    }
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
    pub(super) fn query_ids(&self, min: [f64; 3], max: [f64; 3]) -> Option<EntityIds> {
        let Some(query) = self.ids else {
            return self.query(min, max).map(EntityIds::from);
        };
        let mut ids = [0; 64];
        let bounds = Bounds { min, max };
        // SAFETY: the synchronous call may fill at most the supplied disjoint ID buffer.
        let n = unsafe { query(self.handle, &bounds, ids.as_mut_ptr(), ids.len() as u32) };
        let len = usize::try_from(n).ok()?;
        (len <= ids.len()).then_some(EntityIds { ids, len })
    }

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
    assert!(std::mem::offset_of!(IdHost, call) == 56);
    assert!(std::mem::offset_of!(IdHost, query_ids) == 72);
    assert!(size_of::<IdHost>() == 80);
};
