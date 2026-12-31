//! Runtime coverage contract for the differential fixture runner. Nothing in this
//! module is part of the shared native ABI.
use std::collections::{BTreeMap, BTreeSet};

/// Supported directional method keys and the shapes each can legitimately exercise,
/// regenerated from the current API catalog when the host is built.
pub fn conformance_shapes() -> &'static [(&'static str, &'static [&'static str])] {
    crate::boundary::CONFORMANCE_SHAPES
}

/// Each assertion that ran successfully supplies a concrete method AND the shape it
/// verified. Never take credit for every shape of a method simply because it ran:
/// that would let a changed signature silently count a newly added, untested shape.
/// Unknown/unsupported methods and incorrect shape claims are errors too.
pub fn missing_conformance_shapes<'a>(
    exercised: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> Result<Vec<&'static str>, String> {
    let methods: BTreeMap<_, _> = conformance_shapes().iter().copied().collect();
    let mut required: BTreeSet<_> = methods
        .values()
        .flat_map(|shapes| shapes.iter().copied())
        .collect();
    for (method, shape) in exercised {
        let Some(shapes) = methods.get(method) else {
            return Err(format!(
                "unknown or unsupported conformance method {method}"
            ));
        };
        if !shapes.contains(&shape) {
            return Err(format!(
                "conformance method {method} does not exercise {shape}"
            ));
        }
        required.remove(shape);
    }
    Ok(required.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_shape_and_wrong_claims_fail_coverage() {
        let required = missing_conformance_shapes([]).unwrap();
        assert!(!required.is_empty());
        let omitted = required[0];
        let supported = conformance_shapes()
            .iter()
            .flat_map(|(method, shapes)| shapes.iter().map(|shape| (*method, *shape)))
            .collect::<Vec<_>>();
        assert!(
            missing_conformance_shapes(supported.iter().copied())
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            missing_conformance_shapes(
                supported
                    .iter()
                    .copied()
                    .filter(|(_, shape)| *shape != omitted)
            )
            .unwrap(),
            vec![omitted]
        );
        let method = supported[0].0;
        assert!(missing_conformance_shapes([(method, "not-a-shape")]).is_err());
        assert!(missing_conformance_shapes([("not-a-method", omitted)]).is_err());
    }
}
