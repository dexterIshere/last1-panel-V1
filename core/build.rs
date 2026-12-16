// release notes (tools/release-notes.sh) baked into the binaries.
// release builds drop release-notes.tsv at the repo root, local builds get an empty one
use std::path::Path;

fn main() {
    let notes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../release-notes.tsv");
    println!("cargo:rerun-if-changed={}", notes.display());

    let text = std::fs::read_to_string(&notes).unwrap_or_default();
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("release-notes.tsv");
    std::fs::write(out, text).expect("write release notes");
}
