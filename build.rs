fn main() {
    // Ensure `sqlx::migrate!("./migrations")` always re-runs when migrations are added or edited.
    println!("cargo:rerun-if-changed=migrations");
}
