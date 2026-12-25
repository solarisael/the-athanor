use std::{env, path::Path};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let out = env::var("OUT_DIR")?;
    // Cargo puts build output under <target>/<profile>/build/<package>/out.
    let target = Path::new(&out)
        .ancestors()
        .nth(4)
        .ok_or("unknown cargo target layout")?;
    println!(
        "cargo:rustc-env=ATHANOR_BUILD_TARGET_DIR={}",
        target.display()
    );
    println!("cargo:rerun-if-changed=build.rs");
    Ok(())
}
