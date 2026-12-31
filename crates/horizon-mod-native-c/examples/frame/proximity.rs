//! Proximity watch. Retain network IDs after each owned query result is dropped.
use mod_api::Flow;
use std::sync::OnceLock;

pub(super) fn watch(
    mut visit: impl FnMut([f64; 3], [f64; 3], &mut dyn FnMut(u32)) -> bool,
) -> Flow {
    static WIDTH: OnceLock<u32> = OnceLock::new();
    let width = *WIDTH.get_or_init(|| match std::env::var("HORIZON_ENTITY_BATCH").as_deref() {
        Ok("1") => 1,
        Ok("8") | Err(_) => 8,
        _ => panic!("expected 1 or 8 columns"),
    });
    let mut ids = [0u32; 32];
    let mut n = 0;
    for col in (0..8).step_by(width as usize) {
        let x = 113.0 + f64::from(col) * 3.0;
        let ok = visit(
            [x, 83.5, 53.0],
            [x + 3.0 * f64::from(width), 86.0, 65.0],
            &mut |id| {
                if let Some(slot) = ids.get_mut(n) {
                    *slot = id;
                }
                n += 1;
            },
        );
        if !ok {
            return Flow::Cancel;
        }
    }
    // A missing or duplicated resident invalidates the frame.
    if n != 32
        || ids
            .iter()
            .enumerate()
            .any(|(i, &id)| id == 0 || ids[..i].contains(&id))
    {
        return Flow::Cancel;
    }
    Flow::Continue
}
