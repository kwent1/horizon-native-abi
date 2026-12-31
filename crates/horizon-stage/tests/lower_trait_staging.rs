//! The SDK's source-staging command for replacement methods below the game crate.
use horizon_mod_api_gen::functions::FunctionIndex;
use horizon_mod_api_gen::patch::{self, Extras};
use mod_surface::build_data::{self, Build};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn put(root: &Path, path: &str, text: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn fixture(goals: &str) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    put(
        root,
        "crates/horizon-client/Cargo.toml",
        "[package]\nname = 'horizon-client'\n[dependencies]\nhorizon-engine-slots = { path = '../horizon-engine-slots' }\n",
    );
    put(
        root,
        "crates/horizon-client/src/lib.rs",
        "mod game; mod entry;",
    );
    put(root, "crates/horizon-client/src/game.rs", "");
    put(root, "crates/horizon-client/src/entry.rs", "");
    put(
        root,
        "crates/horizon-engine-slots/Cargo.toml",
        "[package]\nname = 'horizon-engine-slots'\n",
    );
    put(
        root,
        "Cargo.lock",
        "version = 4\n\n[[package]]\nname = 'horizon-client'\nversion = '0.1.0'\n",
    );
    put(root, "crates/horizon-mod-api-gen/internals.txt", "");
    put(
        root,
        "crates/lower/Cargo.toml",
        "[package]\nname = 'lower'\n",
    );
    put(root, "crates/lower/src/lib.rs", "mod goals;\n");
    put(root, "crates/lower/src/goals.rs", goals);
    temp
}

fn stage(root: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_horizon-stage"));
    command
        .arg(root)
        .arg(root.join("points.json"))
        .arg(root.join("internals.json"))
        .arg("c".repeat(40));
    command
}

fn succeeds(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn staged_index(root: &Path) -> FunctionIndex {
    succeeds(&mut stage(root));
    let json = fs::read_to_string(root.join("functions.json")).unwrap();
    let (_, index): (Build, FunctionIndex) = build_data::read("functions.json", &json).unwrap();
    index
}

fn compile_lower(root: &Path) -> PathBuf {
    // The marker itself is a no-op procedural attribute. Omit it for this direct
    // rustc fixture, which compiles the staged source without a Cargo workspace.
    let file = root.join("crates/lower/src/goals.rs");
    let staged = fs::read_to_string(&file).unwrap();
    fs::write(
        &file,
        staged.replace("#[horizon_mod_api_macros::replaceable]", ""),
    )
    .unwrap();
    let library = root.join("liblower.rlib");
    succeeds(
        Command::new("rustc")
            .args([
                "--edition=2024",
                "--crate-name=lower",
                "--crate-type=rlib",
                "-Dwarnings",
            ])
            .arg(root.join("crates/lower/src/lib.rs"))
            .arg("-o")
            .arg(&library),
    );
    library
}

#[test]
#[ignore = "daily"]
fn lower_trait_methods_stage_with_independent_slots() {
    let goals = r#"
struct Tempt {
    cooldown: u32,
}

trait Goal {
    fn can_use(&self) -> u32;
}

trait OtherGoal {
    fn can_use(&self) -> u32;
}

fn offset() -> u32 { 1 }

impl Goal for Tempt {
    #[horizon_mod_api_macros::replaceable]
    fn can_use(&self) -> u32 { self.cooldown + offset() }
}

impl crate::goals::OtherGoal for Tempt {
    #[horizon_mod_api_macros::replaceable]
    fn can_use(&self) -> u32 { self.cooldown * 2 }
}

impl Tempt {
    fn can_use(&self) -> u32 { 3 }
}
"#;
    let temp = fixture(goals);
    let root = temp.path();
    let index = staged_index(root);
    let target = &index.functions["lower::goals::<Tempt as Goal>::can_use"];
    let [start, end] = target.span;
    assert!(goals[start..end].contains("self.cooldown + offset()"));
    assert!(
        index
            .functions
            .contains_key("lower::goals::<Tempt as OtherGoal>::can_use")
    );
    assert!(!index.functions.contains_key("lower::goals::Tempt::can_use"));

    let library = compile_lower(root);

    // A consumer uses the widened type and its fields and installs the replacements.
    put(
        root,
        "consumer.rs",
        r#"
use lower::goals::{Goal, OtherGoal, Tempt, offset};

fn main() {
    let tempt = Tempt { cooldown: 8 };
    assert_eq!(Goal::can_use(&tempt), 9);
    assert_eq!(OtherGoal::can_use(&tempt), 16);
    assert!(Tempt::__fnr_as_Goal_can_use(|goal| goal.cooldown + offset() + 100));
    assert_eq!(Goal::can_use(&tempt), 109);
    assert_eq!(OtherGoal::can_use(&tempt), 16);
    assert!(Tempt::__fnr_as_OtherGoal_can_use(|goal| goal.cooldown + 200));
    assert_eq!(OtherGoal::can_use(&tempt), 208);
    assert_eq!(Goal::can_use(&tempt), 109);
    assert_eq!(tempt.can_use(), 3);
}
"#,
    );
    let program = root.join(format!("consumer{}", std::env::consts::EXE_SUFFIX));
    succeeds(
        Command::new("rustc")
            .args(["--edition=2024", "-Dwarnings", "--extern"])
            .arg(format!("lower={}", library.display()))
            .arg(root.join("consumer.rs"))
            .arg("-o")
            .arg(&program),
    );
    succeeds(&mut Command::new(program));
}

#[test]
#[ignore = "daily"]
fn copies_can_read_private_owner_fields_from_a_parent_or_sibling_module() {
    let declarations = r#"
pub(crate) struct Tempt { cooldown: u32 }
pub(crate) trait Goal { fn can_use(&self) -> u32; }
#[allow(dead_code)]
fn unrelated() {}
"#;
    for (owner_module, import) in [
        ("lower", "use super::{Goal, Tempt};"),
        ("lower::model", "use super::model::{Goal, Tempt};"),
    ] {
        let goals = format!(
            "{import}\nimpl Goal for Tempt {{\n    #[horizon_mod_api_macros::replaceable]\n    fn can_use(&self) -> u32 {{ self.cooldown + 1 }}\n}}\n"
        );
        let pristine = fixture(&goals);
        let staged = fixture(&goals);
        for root in [pristine.path(), staged.path()] {
            if owner_module == "lower" {
                put(
                    root,
                    "crates/lower/src/lib.rs",
                    &format!("mod goals;\n{declarations}"),
                );
            } else {
                put(root, "crates/lower/src/lib.rs", "mod goals;\nmod model;\n");
                put(root, "crates/lower/src/model.rs", declarations);
            }
        }
        let index = staged_index(staged.path());
        assert!(
            index
                .staged_exports
                .contains(&format!("{owner_module}::Tempt"))
        );
        assert!(
            index
                .staged_exports
                .contains(&format!("{owner_module}::Goal"))
        );
        let patch = patch::generate(
            pristine.path(),
            "fixture_patch",
            &["lower::goals::<Tempt as Goal>::can_use".into()],
            &Extras::default(),
            &index,
        )
        .unwrap();
        let [(crate_name, source)] = patch.libs.as_slice() else {
            panic!("expected one patch crate, got {:?}", patch.libs);
        };
        assert!(!source.contains("unrelated"));
        let root = staged.path();
        let library = compile_lower(root);
        put(root, "patch.rs", source);
        succeeds(
            Command::new("rustc")
                .args([
                    "--edition=2024",
                    "--crate-type=rlib",
                    "-Dwarnings",
                    "--crate-name",
                ])
                .arg(crate_name)
                .arg("--extern")
                .arg(format!("lower={}", library.display()))
                .arg(root.join("patch.rs"))
                .arg("--out-dir")
                .arg(root),
        );
    }
}

#[test]
#[ignore = "daily"]
fn a_marker_reports_when_distinct_traits_share_its_target_key() {
    let goals = r#"
struct Tempt;
mod one {
    pub trait Goal { fn can_use(&self); }
}
mod two {
    pub trait Goal { fn can_use(&self); }
}

impl one::Goal for Tempt {
    #[horizon_mod_api_macros::replaceable]
    fn can_use(&self) {}
}

impl two::Goal for Tempt {
    fn can_use(&self) {}
}
"#;
    let temp = fixture(goals);
    let output = stage(temp.path()).output().unwrap();
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("on lower::goals::<Tempt as Goal>::can_use: several implementations share this replacement target"),
        "{stderr}"
    );
    assert_eq!(
        fs::read_to_string(temp.path().join("crates/lower/src/goals.rs")).unwrap(),
        goals
    );
}

#[test]
#[ignore = "daily"]
fn changes_compiled_apart_run_in_line_around_one_body() {
    let goals = r#"
pub struct Tempt<'a> { total: &'a mut u32 }
pub trait Goal { fn name(&self) -> &str; }
impl Tempt<'_> {
    #[horizon_mod_api_macros::replaceable]
    pub fn grow(&mut self, mut by: u32) -> u32 {
        by += 1;
        *self.total += by;
        *self.total
    }
}
impl Goal for Tempt<'_> {
    #[horizon_mod_api_macros::replaceable]
    fn name(&self) -> &str { "game" }
}
#[horizon_mod_api_macros::replaceable]
pub fn half(of: u32) -> u32 { of / 2 }
"#;
    let grow = "lower::goals::Tempt<'_>::grow";
    let name = "lower::goals::<Tempt<'_> as Goal>::name";
    let half = "lower::goals::half";
    let pristine = fixture(goals);
    let staged = fixture(goals);
    for root in [pristine.path(), staged.path()] {
        put(root, "crates/lower/src/lib.rs", "pub mod goals;\n");
    }
    let root = staged.path();
    let index = staged_index(root);

    let row = |target: &str, result, bindings: &[&str]| patch::LinkRow {
        target: target.into(),
        result,
        bindings: bindings.iter().map(|b| b.to_string()).collect(),
    };
    let rows = [
        (row(grow, false, &["&mut *self", "by"]), true),
        (row(grow, true, &["$value", "&*self"]), true),
        (row(name, true, &["$value"]), true),
        // The result may borrow from what the helper asks for.
        (row(name, true, &["$value", "&*self"]), false),
        // Only the function's body has it.
        (row(grow, true, &["$value", "$local:by:0"]), false),
    ];
    let (rows, expected): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
    assert_eq!(patch::links(pristine.path(), &index, &[], &rows), expected);

    let library = compile_lower(root);
    // Each mod's crate, with what horizon-mixins would do to its copies done by hand.
    let make = |krate: &str, targets: &[&str], links: &[&str], edits: &[(&str, &str)]| {
        let extras = Extras {
            links: links.iter().map(|t| t.to_string()).collect(),
            lined: targets.iter().map(|t| t.to_string()).collect(),
            ..Extras::default()
        };
        let targets: Vec<String> = targets.iter().map(|t| t.to_string()).collect();
        let made = patch::generate(pristine.path(), krate, &targets, &extras, &index).unwrap();
        let [(crate_name, source)] = made.libs.as_slice() else {
            panic!("expected one patch crate, got {:?}", made.libs);
        };
        let mut source = source.clone();
        for (from, to) in edits {
            assert_eq!(source.matches(from).count(), 1, "{from}\n{source}");
            source = source.replace(from, to);
        }
        put(root, &format!("{krate}.rs"), &source);
        succeeds(
            Command::new("rustc")
                .args([
                    "--edition=2024",
                    "--crate-type=rlib",
                    "-Dwarnings",
                    "--crate-name",
                ])
                .arg(crate_name)
                .arg("--extern")
                .arg(format!("lower={}", library.display()))
                .arg(root.join(format!("{krate}.rs")))
                .arg("--out-dir")
                .arg(root),
        );
        let last: Vec<String> = made.patched.into_iter().map(|p| p.parts.unwrap()).collect();
        let links: Vec<String> = made.linked.into_iter().map(|l| l.parts).collect();
        (crate_name.clone(), last, links)
    };
    let (a, _, a_links) = make(
        "a",
        &[],
        &[grow, grow, half],
        &[
            (
                "let __fnr_value = self.__fnr_next_0_grow(by)",
                "by *= 2; let __fnr_value = self.__fnr_next_0_grow(by)",
            ),
            // As horizon-mixins does with a helper that also borrows what the function was given.
            (
                "let __fnr_value = self.__fnr_next_1_grow(by);\n            __fnr_value",
                "let __fnr_value = self.__fnr_next_1_grow(by);\n            \
                 (|_: &mut Self, value: u32| value * 10)(&mut *self, __fnr_value)",
            ),
            ("= __fnr_next_2_half(of)", "= 100 + __fnr_next_2_half(of)"),
        ],
    );
    let (b, _, b_links) = make(
        "b",
        &[],
        &[grow, grow, name],
        &[
            (
                "self.__fnr_next_0_grow(by)",
                "self.__fnr_next_0_grow(by + 3)",
            ),
            (
                "self.__fnr_next_1_grow(by)",
                "self.__fnr_next_1_grow(by) + 1",
            ),
            ("self.__fnr_next_2_name()", "&self.__fnr_next_2_name()[1..]"),
        ],
    );
    let (c, c_last, _) = make("c", &[grow], &[], &[("by += 1;", "by += 5;")]);

    let line_up = Path::new(env!("CARGO_MANIFEST_DIR")).join("../horizon-mod-vocab/src/line_up.rs");
    fs::copy(line_up, root.join("line_up.rs")).unwrap();
    let link = |target: &str, id: &str, result: bool, priority: i32, parts: &str| {
        format!(
            "assert!(line_up::link({target:?}, {result}, \
             line_up::Place {{ mod_id: {id:?}, row: \"row\", priority: {priority}, before: &[] }}, \
             {parts}));\n"
        )
    };
    let links = [
        link(grow, "b", false, 100, &b_links[0]),
        link(grow, "b", true, 200, &b_links[1]),
        link(name, "b", true, 100, &b_links[2]),
        link(grow, "a", false, 200, &a_links[0]),
        link(grow, "a", true, 100, &a_links[1]),
        link(half, "a", true, 100, &a_links[2]),
    ]
    .concat();
    put(
        root,
        "consumer.rs",
        &format!(
            r#"
#[allow(dead_code)]
mod line_up;
use lower::goals::{{Goal, Tempt, half}};

fn main() {{
    let mut total = 0;
    assert_eq!(Tempt {{ total: &mut total }}.grow(1), 2);
    assert!(line_up::last({grow:?}, &["c"], {}));
    {links}
    assert!(line_up::finish().iter().all(|(_, _, installed)| *installed));
    total = 0;
    // Twice as much, then 3 more, the changed body's 5 more, then 1 more and ten times that.
    assert_eq!(Tempt {{ total: &mut total }}.grow(1), ((1 * 2 + 3 + 5) + 1) * 10);
    assert_eq!(total, 10);
    // The lines without a changed body end in the game's own.
    assert_eq!(Goal::name(&Tempt {{ total: &mut total }}), "ame");
    assert_eq!(half(8), 104);
}}
"#,
            c_last[0]
        ),
    );
    let program = root.join(format!("consumer{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new("rustc");
    command.args(["--edition=2024", "-L"]).arg(root);
    command
        .arg("--extern")
        .arg(format!("lower={}", library.display()));
    for krate in [a, b, c] {
        let file = root.join(format!("lib{krate}.rlib"));
        command
            .arg("--extern")
            .arg(format!("{krate}={}", file.display()));
    }
    command
        .arg(root.join("consumer.rs"))
        .arg("-o")
        .arg(&program);
    succeeds(&mut command);
    succeeds(&mut Command::new(program));
}
