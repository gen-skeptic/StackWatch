fn main() {
    // Rebuild the embedded SQLx migrator when files are added or removed.
    println!("cargo:rerun-if-changed=../../migrations");
}
