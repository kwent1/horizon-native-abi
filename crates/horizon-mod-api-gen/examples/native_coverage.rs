//! `cargo run -p horizon-mod-api-gen --example native_coverage [OUT]`: how every public mod API
//! declaration reaches a separately built native library, as a table. Exits 1 when a declaration
//! is not classified.
use horizon_mod_api_gen::surface::native_coverage;

fn main() {
    horizon_mod_api_gen::generated_on_stdout();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout");
    let report = native_coverage::audit(&root).expect("reading the mod API");
    if let Some(out) = std::env::args_os().nth(1) {
        std::fs::write(out, report.table()).expect("writing the table");
    }
    for (class, count) in report.counts() {
        println!("{class:?}\t{count}");
    }
    for problem in &report.problems {
        eprintln!("{problem}");
    }
    std::process::exit(i32::from(!report.problems.is_empty()));
}
