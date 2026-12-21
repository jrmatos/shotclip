// Exposes BUILD_ID (CI passes the short git sha; local builds are "dev") and BUILD_TARGET,
// which toolkit::tool! uses to match this binary against GitHub release assets.
fn main() {
    println!("cargo:rerun-if-env-changed=BUILD_ID");
    let id = std::env::var("BUILD_ID").unwrap_or_else(|_| "dev".into());
    println!("cargo:rustc-env=BUILD_ID={id}");
    println!(
        "cargo:rustc-env=BUILD_TARGET={}",
        std::env::var("TARGET").unwrap()
    );
}
