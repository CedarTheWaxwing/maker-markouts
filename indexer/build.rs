// sqlx::migrate! embeds the SQL files at compile time; tell cargo to rebuild
// when they change, or a binary could carry stale migration checksums.
fn main() {
    println!("cargo:rerun-if-changed=migrations");
}
