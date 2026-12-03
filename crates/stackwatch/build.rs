use std::{env, fs, path::PathBuf};

use sha2::{Digest, Sha256};

fn main() {
    // Rebuild the embedded SQLx migrator when files are added or removed.
    println!("cargo:rerun-if-changed=../../migrations");
    println!("cargo:rerun-if-changed=assets/stackwatch.css");

    let mut stylesheet = fs::read_to_string("assets/stackwatch.css")
        .expect("read the StackWatch stylesheet")
        .replace("\r\n", "\n");
    let (_, latte) = stylesheet
        .split_once("[data-theme=\"latte\"] {\n")
        .expect("find the Latte token block");
    let (tokens, _) = latte.split_once("\n}").expect("end the Latte token block");
    let device_light = format!(
        "\n@media (prefers-color-scheme: light) {{\n  :root:not([data-theme]) {{\n{tokens}\n  }}\n}}\n"
    );
    stylesheet.push_str(&device_light);

    let digest = Sha256::digest(stylesheet.as_bytes());
    let prefix = u64::from_be_bytes(digest[..8].try_into().expect("SHA-256 has 32 bytes"));
    println!("cargo:rustc-env=STACKWATCH_STYLESHEET_FILE=stackwatch-{prefix:016x}.css");

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    fs::write(out_dir.join("stackwatch.css"), stylesheet).expect("write the generated stylesheet");
}
