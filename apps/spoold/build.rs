//! Embeds Spool's logo as icon resource 1 of the executable: Explorer and
//! the Task Manager show it, and the tray loads it. Shared by spool-cli.

use std::error::Error;
use std::path::{Path, PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let ico = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/logo/spool.ico");
    println!("cargo:rerun-if-changed={}", ico.display());
    let rc =
        PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?).join("icon.rc");
    // The resource compiler reads `\` as an escape in strings.
    let ico = ico.display().to_string().replace('\\', "/");
    std::fs::write(&rc, format!("1 ICON \"{ico}\"\n"))?;
    embed_resource::compile(&rc, embed_resource::NONE).manifest_optional()?;
    Ok(())
}
