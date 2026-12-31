//! Several mods' changes to one game function, made in libraries that don't know each other
//! (`docs/ready-made-native-mods.md`): each `HEAD` and `RETURN` mixin is a link that calls the
//! next one, and the host puts them in the mods' order before any mod code runs.
//!
//! The order is horizon-mixins' own for the same rows compiled together: every `RETURN` is around
//! every `HEAD`, and in each of the two the highest priority runs first, then the mod's id and the
//! row's decide. Beside that, a mod runs before those its `load_before` names.
use std::sync::Mutex;
use std::sync::atomic::{AtomicPtr, Ordering};

/// Puts a function's address where the game calls it; false when one is there already.
// no wire: an address in this process, passed between generated code and the host.
pub type Install = fn(*mut ()) -> bool;

/// One mixin's place in a line.
// exhaustive: the launcher writes every field, for the game build it compiles against.
// no wire: generated code hands it to the host in the same process.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place<'a> {
    pub mod_id: &'a str,
    /// The mixin's `id`.
    pub row: &'a str,
    pub priority: i32,
    /// The mods whose changes run after this mod's: its `load_before`.
    pub before: &'a [&'a str],
}

/// The indexes of `places` in the order they run.
pub fn order(places: &[Place<'_>]) -> Vec<usize> {
    let mut left: Vec<usize> = (0..places.len()).collect();
    left.sort_by(|a, b| {
        let (a, b) = (&places[*a], &places[*b]);
        (b.priority.cmp(&a.priority))
            .then(a.mod_id.cmp(b.mod_id))
            .then(a.row.cmp(b.row))
    });
    // Whether a mod asked to run before another, itself or through the mods between them.
    let asked = |from: &str, to: &str| {
        let mut seen = vec![from];
        let mut at = 0;
        while let Some(id) = seen.get(at).copied() {
            for place in places.iter().filter(|place| place.mod_id == id) {
                if place.before.contains(&to) {
                    return true;
                }
                let new: Vec<_> = (place.before.iter().copied())
                    .filter(|id| !seen.contains(id))
                    .collect();
                seen.extend(new);
            }
            at += 1;
        }
        false
    };
    // Mods that each ask to be before the other keep the order of their numbers.
    let first = |a: usize, b: usize| {
        let (a, b) = (places[a].mod_id, places[b].mod_id);
        asked(a, b) && !asked(b, a)
    };
    let mut out = Vec::with_capacity(left.len());
    while !left.is_empty() {
        // The next by its number, or the first that has asked to run before it, or before that one.
        let mut next = 0;
        while let Some(at) = left.iter().position(|one| first(*one, left[next])) {
            next = at;
        }
        out.push(left.remove(next));
    }
    out
}

/// A link's three parts: the address of its copy of the function, where that finds the next one's
/// (null: the game's own body), and how the first of the line gets into the game.
// no wire: addresses in this process, passed between generated code and the host.
pub type Parts = (*mut (), &'static AtomicPtr<()>, Install);

struct Waiting {
    target: &'static str,
    /// The mods whose changes a body's copy has.
    mods: &'static [&'static str],
    result: bool,
    place: Place<'static>,
    enter: AtomicPtr<()>,
    next: Option<&'static AtomicPtr<()>>,
    install: Install,
}

static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());

fn waiting() -> std::sync::MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// Adds a `HEAD` or `RETURN` mixin's copy of `target`, which runs the helper and calls the next
/// one, to the function's line. One that changes the `result` (`RETURN`) runs around every `HEAD`.
/// Always true: links never exclude each other.
pub fn link(
    target: &'static str,
    result: bool,
    place: Place<'static>,
    (enter, next, install): Parts,
) -> bool {
    waiting().push(Waiting {
        target,
        mods: &[],
        result,
        place,
        enter: AtomicPtr::new(enter),
        next: Some(next),
        install,
    });
    true
}

/// Adds the copy of `target` at the end of the line, which has the changes inside the function's
/// body, `mods`'. There can be one: false when another library brought its own.
pub fn last(
    target: &'static str,
    mods: &'static [&'static str],
    (enter, install): (*mut (), Install),
) -> bool {
    let mut waiting = waiting();
    if (waiting.iter()).any(|other| other.next.is_none() && other.target == target) {
        return false;
    }
    waiting.push(Waiting {
        target,
        mods,
        result: false,
        place: Place::default(),
        enter: AtomicPtr::new(enter),
        next: None,
        install,
    });
    true
}

/// Joins every line and puts its first link into the game: a row for each function, with its mods
/// and whether the game took it.
pub fn finish() -> Vec<(&'static str, &'static [&'static str], bool)> {
    let mut lines: std::collections::BTreeMap<&'static str, Vec<Waiting>> = Default::default();
    for one in std::mem::take(&mut *waiting()) {
        lines.entry(one.target).or_default().push(one);
    }
    lines
        .into_iter()
        .map(|(target, line)| {
            let (links, last): (Vec<_>, Vec<_>) =
                line.into_iter().partition(|one| one.next.is_some());
            let (results, heads): (Vec<_>, Vec<_>) = links.into_iter().partition(|one| one.result);
            let sorted = |links: Vec<Waiting>| {
                let places: Vec<Place<'static>> = links.iter().map(|one| one.place).collect();
                let mut links: Vec<Option<Waiting>> = links.into_iter().map(Some).collect();
                (order(&places).into_iter())
                    .filter_map(|index| links[index].take())
                    .collect::<Vec<_>>()
            };
            // The first to change the result is the closest to the function.
            let line: Vec<Waiting> = (sorted(results).into_iter().rev())
                .chain(sorted(heads))
                .chain(last)
                .collect();
            for pair in line.windows(2) {
                if let Some(next) = pair[0].next {
                    next.store(pair[1].enter.load(Ordering::Relaxed), Ordering::Release);
                }
            }
            let links = line.iter().filter(|one| one.next.is_some());
            let mut mods: Vec<&'static str> = (links.map(|one| one.place.mod_id))
                .chain(line.iter().flat_map(|one| one.mods.iter().copied()))
                .collect();
            mods.sort_unstable();
            mods.dedup();
            let first = &line[0];
            let installed = (first.install)(first.enter.load(Ordering::Relaxed));
            (target, &*mods.leak(), installed)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn place(
        mod_id: &'static str,
        priority: i32,
        before: &'static [&'static str],
    ) -> Place<'static> {
        Place {
            mod_id,
            row: "row",
            priority,
            before,
        }
    }

    fn ordered(places: &[Place<'static>]) -> Vec<&'static str> {
        order(places)
            .into_iter()
            .map(|index| places[index].mod_id)
            .collect()
    }

    #[test]
    fn a_higher_number_runs_first_and_equal_ones_go_by_id() {
        let places = [
            place("c", 100, &[]),
            place("b", 200, &[]),
            place("a", 100, &[]),
        ];
        assert_eq!(ordered(&places), ["b", "a", "c"]);
    }

    #[test]
    fn asking_to_be_before_a_mod_beats_the_numbers() {
        let places = [
            place("a", 500, &[]),
            place("b", 300, &[]),
            place("c", 1, &["a"]),
        ];
        // It comes right before that one, and the others stay where they are.
        assert_eq!(ordered(&places), ["c", "a", "b"]);
        // Two that each want to be first keep their numbers' order.
        let places = [place("a", 1, &["b"]), place("b", 2, &["a"])];
        assert_eq!(ordered(&places), ["b", "a"]);
        // A third that asks to be before one of them still is.
        let places = [
            place("a", 1, &["b"]),
            place("b", 2, &["a"]),
            place("c", 0, &["a"]),
        ];
        assert_eq!(ordered(&places), ["c", "b", "a"]);
    }

    static ROOT: AtomicUsize = AtomicUsize::new(0);

    fn put(enter: *mut ()) -> bool {
        let empty = |held| (held == 0).then_some(enter as usize);
        ROOT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, empty)
            .is_ok()
    }

    #[test]
    fn a_line_runs_results_around_heads_around_the_changed_body() {
        let at = |n: usize| std::ptr::without_provenance_mut::<()>(n);
        let cell = || &*Box::leak(Box::new(AtomicPtr::new(std::ptr::null_mut())));
        let add = |id, priority, result, enter| {
            let next = cell();
            assert!(link(
                "game::f",
                result,
                place(id, priority, &[]),
                (at(enter), next, put)
            ));
            next
        };
        assert!(last("game::f", &["core"], (at(9), put)));
        assert!(
            !last("game::f", &["other"], (at(8), put)),
            "one body per function"
        );
        let head_low = add("a", 100, false, 1);
        let head_high = add("b", 200, false, 2);
        let result_low = add("a", 100, true, 3);
        let result_high = add("b", 200, true, 4);
        assert_eq!(finish(), [("game::f", &["a", "b", "core"][..], true)]);
        let next = |cell: &AtomicPtr<()>| cell.load(Ordering::SeqCst) as usize;
        assert_eq!(ROOT.load(Ordering::SeqCst), 3);
        assert_eq!(next(result_low), 4);
        assert_eq!(next(result_high), 2);
        assert_eq!(next(head_high), 1);
        assert_eq!(next(head_low), 9);
        // A function that something else already changed is reported.
        add("a", 100, false, 5);
        assert_eq!(finish(), [("game::f", &["a"][..], false)]);
    }
}
