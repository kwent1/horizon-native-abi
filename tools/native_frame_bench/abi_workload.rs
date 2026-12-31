//! One bounded query on the active client level, matching the nonlegacy WAT fixture.
use mod_api::{ClientHost, Flow};

pub(super) fn run(host: &dyn ClientHost) -> Flow {
    let Some(level) = host.client_session().client_level() else {
        return Flow::Cancel;
    };
    let Some((n, ids)) = host.client_entity_batch(level, (113.0, 83.5, 53.0), (137.0, 86.0, 65.0))
    else {
        return Flow::Cancel;
    };
    if n != 32
        || ids[..32]
            .iter()
            .enumerate()
            .any(|(i, &id)| id == 0 || ids[..i].contains(&id))
    {
        return Flow::Cancel;
    }
    Flow::Continue
}
