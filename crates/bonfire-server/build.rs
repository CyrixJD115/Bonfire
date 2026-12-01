//! Re-embed the UI whenever `ui/build` changes (`npm run build` in `ui/`).
fn main() {
    println!("cargo:rerun-if-changed=../../ui/build");
}
