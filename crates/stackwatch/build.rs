use std::{env, fs, io::Write, path::PathBuf};

use flate2::{Compression, write::GzEncoder};
use sha2::{Digest, Sha256};

fn main() {
    // Rebuild the embedded SQLx migrator when files are added or removed.
    println!("cargo:rerun-if-changed=../../migrations");
    println!("cargo:rerun-if-changed=assets/stackwatch.css");

    println!("cargo:rerun-if-changed=assets/experience.js");
    let script = fs::read("assets/experience.js").expect("read the StackWatch interaction script");
    let prefix = digest_prefix(&script);
    println!("cargo:rustc-env=STACKWATCH_EXPERIENCE_FILE=experience-{prefix:016x}.js");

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

    let prefix = digest_prefix(stylesheet.as_bytes());
    println!("cargo:rustc-env=STACKWATCH_STYLESHEET_FILE=stackwatch-{prefix:016x}.css");

    println!("cargo:rerun-if-changed=assets/agent-chat.js");
    let chat = fs::read("assets/agent-chat.js").expect("read the StackWatch chat script");

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    for (name, bytes) in [
        ("stackwatch.css.gz", stylesheet.as_bytes()),
        ("experience.js.gz", &script),
        ("agent-chat.js.gz", &chat),
    ] {
        fs::write(out_dir.join(name), gzip(bytes)).expect("write the compressed asset");
    }
    fs::write(out_dir.join("stackwatch.css"), stylesheet).expect("write the generated stylesheet");
}

fn digest_prefix(bytes: &[u8]) -> u64 {
    let digest = Sha256::digest(bytes);
    u64::from_be_bytes(digest[..8].try_into().expect("SHA-256 has 32 bytes"))
}

fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
    encoder.write_all(bytes).expect("compress in memory");
    encoder.finish().expect("compress in memory")
}
