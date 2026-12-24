//! Boils the theme files down to the colours the phone draws with. Shipping the files
//! themselves there would cost twenty times the bytes and a JSON parse at launch.

use std::fmt::Write as _;
use std::path::Path;

/// In the order of the fields of `themes::Raw`.
const KEYS: [&str; 18] = [
    "background",
    "foreground",
    "border",
    "primary.background",
    "primary.foreground",
    "secondary.background",
    "secondary.foreground",
    "muted.background",
    "muted.foreground",
    "accent.background",
    "accent.foreground",
    "list.active.background",
    "popover.background",
    "popover.foreground",
    "title_bar.background",
    "danger.background",
    "base.red",
    "link.foreground",
];

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("themes folder")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    let mut out = String::from("&[\n");
    for file in files {
        println!("cargo:rerun-if-changed={}", file.display());
        let text = std::fs::read_to_string(&file).expect("theme file");
        let json: serde_json::Value = serde_json::from_str(&text).expect("theme JSON");
        for theme in json["themes"].as_array().expect("themes") {
            let name = theme["name"].as_str().expect("theme name");
            let dark = theme["mode"] == "dark";
            write!(out, "Raw {{ name: {name:?}, dark: {dark}, colors: [").unwrap();
            for key in KEYS {
                match theme["colors"][key].as_str() {
                    Some(color) => write!(out, "Some({color:?}), ").unwrap(),
                    None => out.push_str("None, "),
                }
            }
            out.push_str("] },\n");
        }
    }
    out.push(']');
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("themes.rs");
    std::fs::write(target, out).unwrap();
}
