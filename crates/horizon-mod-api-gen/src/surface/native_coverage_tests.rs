use super::*;

const INVENTORY: &str = "method\tstatus\treason\n\
    ClientHost::zoom\tgenerated\ttyped call\n\
    Host::level\tgenerated\ttyped call\n\
    Hooks::tick\texcluded\tno shared encoding\n";

fn surface(extra_methods: &[&str]) -> Surface {
    let method = |id: &str| serde_json::json!({"id": format!("method:{id}"), "hash": "", "signature": "fn()", "required": true, "wasm": true});
    let mut client = vec![method("prelude::ViewClientHost::zoom")];
    client.extend(extra_methods.iter().map(|id| method(id)));
    serde_json::from_value(serde_json::json!({
        "schema": SCHEMA, "hash": "",
        "hooks": [{"id": "hook:tick", "hash": "", "version": 1, "side": "client", "contract": "listen", "arguments": []}],
        "traits": [
            {"id": "trait:prelude::ViewClientHost", "hash": "", "role": "call", "side": "client", "methods": client},
            {"id": "trait:Goal", "hash": "", "role": "none", "side": "both", "methods": [method("Goal::tick")]},
        ],
        "handles": [
            {"id": "handle:item::LevelRef::name", "hash": "", "signature": "fn()", "wasm": true},
            {"id": "handle:LevelRef::height", "hash": "", "signature": "fn()", "wasm": true},
        ],
    }))
    .unwrap()
}

const GOAL: &str =
    "[[declaration]]\nids = [\"trait:Goal\"]\nclass = \"missing\"\nwhy = \"not bound\"\n";

fn report(surface: &Surface, source: &str, rules: &str) -> Report {
    let wrappers = BTreeMap::from([("LevelRef::name".to_owned(), vec!["Host::level".to_owned()])]);
    let mut read = Source::default();
    read.file("a.rs", source).unwrap();
    classify(surface, INVENTORY, &wrappers, &read, rules).unwrap()
}

#[test]
fn every_declaration_gets_the_class_it_runs_in() {
    let report = report(&surface(&[]), "", GOAL);
    assert_eq!(report.problems, Vec::<String>::new());
    let rows: Vec<_> = (report.rows.iter())
        .map(|row| (row.id.as_str(), row.class, row.detail.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("handle:LevelRef::height", Class::Local, ""),
            ("handle:item::LevelRef::name", Class::Wrapper, "Host::level"),
            ("hook:tick", Class::Catalog, "excluded"),
            ("method:Goal::tick", Class::Missing, "not bound"),
            (
                "method:prelude::ViewClientHost::zoom",
                Class::Catalog,
                "generated"
            ),
        ]
    );
}

/// The problems of `report`, by the id each starts with.
fn flagged(report: &Report) -> Vec<&str> {
    (report.problems.iter())
        .map(|problem| {
            problem
                .split([' ', ','])
                .next()
                .unwrap()
                .trim_end_matches(':')
        })
        .collect()
}

#[test]
fn a_new_declaration_that_does_not_cross_is_flagged() {
    // `level` is the catalog's under `Host`, not under `ClientHost`.
    let grown = surface(&["prelude::ViewClientHost::level"]);
    assert_eq!(
        flagged(&report(&grown, "", GOAL)),
        ["method:prelude::ViewClientHost::level"]
    );
    assert_eq!(
        flagged(&report(&surface(&[]), "", "declaration = []")),
        ["method:Goal::tick"]
    );
    let hidden = "pub trait ViewClientHost { #[doc(hidden)] fn raw(&self); \
                  #[doc(hidden)] #[access(WorldOnly)] fn call(&self); }";
    assert_eq!(
        flagged(&report(&surface(&[]), hidden, GOAL)),
        ["skipped:ViewClientHost::raw"]
    );
    let branch = "macro_rules! keys { () => {\n#[cfg(target_arch=\"wasm32\")]\n{ 1 }\n} }";
    assert_eq!(
        flagged(&report(&surface(&[]), branch, GOAL)),
        ["guest:a.rs"]
    );
}

#[test]
fn a_line_the_catalog_took_over_or_nothing_matches_is_flagged() {
    let stale = format!(
        "{GOAL}[[declaration]]\nids = [\"hook:tick\", \"trait:Gone\"]\nclass = \"local\"\nwhy = \"was so\"\n"
    );
    assert_eq!(
        flagged(&report(&surface(&[]), "", &stale)),
        ["hook:tick", "trait:Gone"]
    );
}

/// The gate itself: a declaration added to the API either crosses or says why not.
#[test]
fn the_whole_mod_api_is_classified() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let report = audit(&root).unwrap();
    assert!(report.problems.is_empty(), "{}", report.problems.join("\n"));
}
