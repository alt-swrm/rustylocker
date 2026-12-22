fn main() {
    // sqlx::migrate! embeds these files; rebuild when one is added.
    println!("cargo:rerun-if-changed=migrations");
}
