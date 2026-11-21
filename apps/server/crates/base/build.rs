//! Embeds the catalog migrations (`apps/server/migrations/NNNN_name.sql`) in the binary: the
//! server migrates its catalog without any file beside it (`CATALOG_MIGRATIONS_DIR` overrides).

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let dir = manifest.join("..").join("..").join("migrations");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .expect("apps/server/migrations")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|f| f.ends_with(".sql") || f == "sealed.json")
        .collect();
    files.sort();
    let mut out = String::from("/// The migrations of `apps/server/migrations`, sorted by name: `(file, text)`.\npub static EMBEDDED: &[(&str, &str)] = &[\n");
    for f in files.iter().filter(|f| f.ends_with(".sql")) {
        out.push_str(&format!("    ({f:?}, include_str!({:?})),\n", dir.join(f).display().to_string()));
    }
    out.push_str("];\n");
    out.push_str(&format!("/// `sealed.json`.\npub static SEALED: &str = include_str!({:?});\n", dir.join("sealed.json").display().to_string()));
    let target = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("migrations.rs");
    std::fs::write(target, out).unwrap();
}
