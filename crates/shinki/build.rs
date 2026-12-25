use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?).canonicalize()?;
    let mut licenses = Vec::new();
    for (source, dest) in [
        ("LICENSE", "licenses/GPL-3.0.txt"),
        ("../../LICENSE", "licenses/sgre-rs.txt"),
    ] {
        let source = root.join(source).canonicalize()?;
        println!("cargo:rerun-if-changed={}", source.display());
        licenses.push(serde_json::json!({
            "source": source.to_string_lossy(),
            "dest": dest,
        }));
    }
    let manifest = serde_json::json!({
        "plugin_id": "sgre-rs",
        "target": env::var("TARGET")?,
        "artifact_kind": "rust-cdylib",
        "native_library": null,
        "resources": [],
        "licenses": licenses,
    });
    let out = PathBuf::from(env::var("OUT_DIR")?);
    fs::create_dir_all(&out)?;
    fs::write(
        out.join("core-build.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(())
}
