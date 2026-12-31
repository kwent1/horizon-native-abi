//! Admission for a player who permits ready-made native libraries but not compilation.
//!
//! This deliberately retains whether the package actually brings source: a ready build
//! of a source-bearing package is not valid with a newly added optional code dependency.
//! It never models a refused package as one that is going to compile.
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Image<'a> {
    pub link: &'a str,
    pub links: &'a BTreeMap<String, String>,
    /// The functions whose bodies this image replaces (not HEAD/RETURN links).
    pub patches: &'a [String],
}

pub(super) struct Input<'a> {
    pub id: &'a str,
    pub source: bool,
    /// The code dependencies present for this play set, including optional ones.
    pub links: &'a [String],
    pub image: Option<Image<'a>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Refused<'a> {
    Missing {
        id: &'a str,
    },
    Linked {
        id: &'a str,
        dependency: &'a str,
    },
    Added {
        id: &'a str,
        dependency: &'a str,
    },
    Body {
        id: &'a str,
        other: &'a str,
        function: &'a str,
    },
}

/// Checks the entire ready-only set, in its given load order. A refusal names the
/// package that can be left out by the caller's ordinary dependency/world guards;
/// the caller must then resolve the remainder anew, not compile the refused one.
pub(super) fn validate<'a>(
    inputs: &[Input<'a>],
    key: impl Fn(&str) -> String,
) -> Result<(), Refused<'a>> {
    // Prefer the cause of a missing dependency over refusing its ready dependents.
    for input in inputs {
        if input.image.is_none() {
            return Err(Refused::Missing { id: input.id });
        }
    }
    let images: BTreeMap<_, _> = inputs
        .iter()
        .map(|input| (input.id, input.image.as_ref().expect("checked above")))
        .collect();
    // When two ready-made bodies overlap, the later one has to give way.
    for (at, input) in inputs.iter().enumerate().rev() {
        let image = images[input.id];
        let linked: BTreeSet<&str> = input.links.iter().map(String::as_str).collect();
        for (dependency, made_with) in image.links {
            if !linked.contains(dependency.as_str())
                || images
                    .get(dependency.as_str())
                    .is_none_or(|used| used.link != made_with)
            {
                return Err(Refused::Linked {
                    id: input.id,
                    dependency,
                });
            }
        }
        let added = input.source.then(|| {
            input
                .links
                .iter()
                .find(|dependency| !image.links.contains_key(*dependency))
        });
        if let Some(dependency) = added.flatten() {
            return Err(Refused::Added {
                id: input.id,
                dependency,
            });
        }
        for (other_at, other) in inputs.iter().enumerate() {
            if at == other_at {
                continue;
            }
            let theirs: BTreeSet<_> = images[other.id]
                .patches
                .iter()
                .map(|function| key(function))
                .collect();
            if let Some(function) = image
                .patches
                .iter()
                .find(|function| theirs.contains(&key(function)))
            {
                return Err(Refused::Body {
                    id: input.id,
                    other: other.id,
                    function,
                });
            }
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Route {
    Ready,
    Compile,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CannotInstall {
    NoneReady,
    NeedsCompilation,
}

/// The last gate before any compiler or linker lookup. There must be at least
/// one ready native mod in a ready-only build: an isolation retry with every mod
/// excluded must not enter the legacy stock-game compilation path.
pub(super) fn route(
    prebuilt_only: bool,
    ready: usize,
    compiling: usize,
) -> Result<Route, CannotInstall> {
    if ready != 0 && compiling == 0 {
        return Ok(Route::Ready);
    }
    if prebuilt_only {
        return Err(if compiling != 0 {
            CannotInstall::NeedsCompilation
        } else {
            CannotInstall::NoneReady
        });
    }
    Ok(Route::Compile)
}

/// The mixins tool selected for this installation. In strict mode the caller
/// has already selected only ready images. No source tool is used, so their
/// historical tool pins need not be resolvable in today's signed source list.
/// The executable and library identities, SDK digest and package files are
/// still checked by the ready path, and the final route gate forbids compilation.
pub(super) fn mixins_identity(
    prebuilt_only: bool,
    resolve: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    if prebuilt_only {
        Ok("prebuilt-only".into())
    } else {
        resolve()
    }
}

/// A distinct key for the ready-only installation. The caller adds this to the
/// normal version hash *after* reading the actual compiled game's SDK digest,
/// not just the signed index or the commit. Include the admitted set as two
/// instances may have different exclusions/dependencies from the same files.
pub(super) fn version_key<'a>(
    base: Option<&str>,
    compiled_sdk: &str,
    selected: impl IntoIterator<Item = &'a str>,
) -> String {
    let mut key = String::from("prebuilt-only-v1");
    let mut add = |part: &str| {
        key.push_str(&format!(":{}:{part}", part.len()));
    };
    add(base.unwrap_or_default());
    add(compiled_sdk);
    let selected: BTreeSet<_> = selected.into_iter().collect();
    for id in selected {
        add(id);
    }
    key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_keeps_matching_linked_images_with_and_without_source() {
        let empty = BTreeMap::new();
        let links = BTreeMap::from([("dependency".to_owned(), "dep-key".to_owned())]);
        let present = vec!["dependency".to_owned()];
        for source in [false, true] {
            let inputs = [
                Input {
                    id: "dependency",
                    source,
                    links: &[],
                    image: Some(Image {
                        link: "dep-key",
                        links: &empty,
                        patches: &[],
                    }),
                },
                Input {
                    id: "user",
                    source,
                    links: &present,
                    image: Some(Image {
                        link: "user-key",
                        links: &links,
                        patches: &[],
                    }),
                },
            ];
            assert_eq!(validate(&inputs, str::to_owned), Ok(()));
        }
    }

    #[test]
    fn a_source_bearing_mod_with_no_ready_image_is_still_refused() {
        let empty = BTreeMap::new();
        let links = vec!["missing".to_owned()];
        let linked = BTreeMap::from([("missing".to_owned(), "old-key".to_owned())]);
        let inputs = [
            Input {
                id: "missing",
                source: true,
                links: &[],
                image: None,
            },
            Input {
                id: "dependent",
                source: true,
                links: &links,
                image: Some(Image {
                    link: "new-key",
                    links: &linked,
                    patches: &[],
                }),
            },
            Input {
                id: "independent",
                source: false,
                links: &[],
                image: Some(Image {
                    link: "key",
                    links: &empty,
                    patches: &[],
                }),
            },
        ];
        assert_eq!(
            validate(&inputs, str::to_owned),
            Err(Refused::Missing { id: "missing" })
        );
        // The normal isolation retry removes the refused dependency and its
        // dependent. Unlike a compilation simulation, the independent mod stays.
        assert_eq!(validate(&inputs[2..], str::to_owned), Ok(()));
    }

    #[test]
    fn incompatible_linked_library_is_refused_even_if_both_have_source() {
        let empty = BTreeMap::new();
        let links = BTreeMap::from([("dependency".to_owned(), "old-key".to_owned())]);
        let present = vec!["dependency".to_owned()];
        let dependency = Input {
            id: "dependency",
            source: true,
            links: &[],
            image: Some(Image {
                link: "new-key",
                links: &empty,
                patches: &[],
            }),
        };
        let user = Input {
            id: "user",
            source: true,
            links: &present,
            image: Some(Image {
                link: "user-key",
                links: &links,
                patches: &[],
            }),
        };
        assert_eq!(
            validate(&[dependency, user], str::to_owned),
            Err(Refused::Linked {
                id: "user",
                dependency: "dependency",
            })
        );
    }

    #[test]
    fn a_new_optional_code_dependency_checks_real_source_presence() {
        let empty = BTreeMap::new();
        let present = vec!["optional".to_owned()];
        for source in [false, true] {
            let inputs = [
                Input {
                    id: "optional",
                    source: false,
                    links: &[],
                    image: Some(Image {
                        link: "dep",
                        links: &empty,
                        patches: &[],
                    }),
                },
                Input {
                    id: "user",
                    source,
                    links: &present,
                    image: Some(Image {
                        link: "user",
                        links: &empty,
                        patches: &[],
                    }),
                },
            ];
            let expected = if source {
                Err(Refused::Added {
                    id: "user",
                    dependency: "optional",
                })
            } else {
                Ok(())
            };
            assert_eq!(validate(&inputs, str::to_owned), expected);
        }
    }

    #[test]
    fn body_collision_refuses_the_later_image_not_the_whole_mod_set() {
        let empty = BTreeMap::new();
        let first = vec!["game::body".to_owned()];
        let second = vec!["game :: body".to_owned()];
        let make = |id, patches| Input {
            id,
            source: true,
            links: &[],
            image: Some(Image {
                link: id,
                links: &empty,
                patches,
            }),
        };
        let inputs = [
            make("first", &first),
            make("later", &second),
            make("around", &[]),
        ];
        let key = |name: &str| name.replace(' ', "");
        assert_eq!(
            validate(&inputs, key),
            Err(Refused::Body {
                id: "later",
                other: "first",
                function: &second[0],
            })
        );
        let survivors = [make("first", &first), make("around", &[])];
        assert_eq!(validate(&survivors, key), Ok(()));
    }

    #[test]
    fn last_route_gate_never_compiles_or_links_on_strict_empty_or_mixed_sets() {
        assert_eq!(route(true, 2, 0), Ok(Route::Ready));
        assert_eq!(route(true, 0, 0), Err(CannotInstall::NoneReady));
        assert_eq!(route(true, 0, 1), Err(CannotInstall::NeedsCompilation));
        assert_eq!(route(true, 2, 1), Err(CannotInstall::NeedsCompilation));
        // Legacy developer builds and old isolation retries are unchanged.
        assert_eq!(route(false, 2, 1), Ok(Route::Compile));
        assert_eq!(route(false, 0, 0), Ok(Route::Compile));
        assert_eq!(route(false, 2, 0), Ok(Route::Ready));
    }

    #[test]
    fn ready_only_uses_no_source_tool_but_legacy_still_requires_its_resolution() {
        let empty = BTreeMap::new();
        let ready = ["first", "second"].map(|id| Input {
            id,
            source: false,
            links: &[],
            image: Some(Image {
                link: id,
                links: &empty,
                patches: &[],
            }),
        });
        assert_eq!(validate(&ready, str::to_owned), Ok(()));
        let calls = std::cell::Cell::new(0);
        let unavailable = || {
            calls.set(calls.get() + 1);
            Err("unresolvable obsolete source-tool pins".into())
        };
        assert_eq!(
            mixins_identity(true, unavailable),
            Ok("prebuilt-only".into())
        );
        assert_eq!(calls.get(), 0);
        assert_eq!(
            mixins_identity(false, unavailable),
            Err("unresolvable obsolete source-tool pins".into())
        );
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn prebuilt_version_identity_tracks_actual_sdk_and_selected_mods() {
        let one = version_key(Some("platform"), "sdk-a", ["a", "b"]);
        assert_eq!(one, version_key(Some("platform"), "sdk-a", ["b", "a"]));
        assert_ne!(one, version_key(Some("platform"), "sdk-b", ["a", "b"]));
        assert_ne!(one, version_key(Some("platform"), "sdk-a", ["a"]));
        assert_ne!(one, version_key(None, "sdk-a", ["a", "b"]));
        assert_ne!(
            version_key(Some("ab"), "c", ["d"]),
            version_key(Some("a"), "bc", ["d"])
        );
    }
}
