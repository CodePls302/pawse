//! Every string of every language is a pointer the loader has to fill in. Packed, the list of
//! those is a tenth of the size; Android has understood that form since version 6.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "android") {
        println!("cargo::rustc-link-arg-cdylib=-Wl,--pack-dyn-relocs=android");
    }
}
