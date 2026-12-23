use std::path::Path;

fn main() {
    let manifest = std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo supplies the manifest directory");
    let locales = Path::new(&manifest).join("locales");
    println!("cargo:rerun-if-changed={}", locales.display());
    let mut paths: Vec<_> = std::fs::read_dir(&locales)
        .expect("bundled locales directory")
        .map(|entry| entry.expect("bundled locale entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "ftl"))
        .collect();
    paths.sort();
    // A static, not a const: a const is materialized in every codegen unit
    // that reads it, which put each catalogue in the binary 2 times in dev
    // and 4 times in release (about 47 MiB) before this.
    // The text itself, not include_str! of its file: that path is absolute,
    // so each checkout generated its own locales.rs and a compiler cache
    // shared between checkouts built this crate and its dependents again.
    let mut source = String::from("pub static SOURCES: &[(&str, &str)] = &[\n");
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        let language = path.file_stem().and_then(|name| name.to_str()).expect("UTF-8 locale name");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
        source.push_str(&format!("({language:?}, {text:?}),\n"));
    }
    source.push_str("];\n");
    let output = std::env::var_os("OUT_DIR").expect("Cargo supplies OUT_DIR");
    std::fs::write(Path::new(&output).join("locales.rs"), source).expect("write bundled locale index");
}
