use std::{env, fs, path::PathBuf};
fn main() {
    let web =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../src/freehand/web");
    println!("cargo:rerun-if-changed={}", web.display());
    let mut files: Vec<_> = fs::read_dir(&web)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let mut code = String::from("pub static ASSETS: &[(&str, &[u8], &str)] = &[\n");
    for file in files {
        let kind = match file.extension().and_then(|s| s.to_str()) {
            Some("html") => "text/html; charset=utf-8",
            Some("js") => "text/javascript; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("svg") => "image/svg+xml",
            _ => continue,
        };
        let name = file.file_name().unwrap().to_str().unwrap();
        let route = if name == "index.html" {
            "/".to_owned()
        } else {
            format!("/{name}")
        };
        code.push_str(&format!(
            "({route:?}, include_bytes!({:?}), {kind:?}),\n",
            file.canonicalize().unwrap()
        ));
    }
    code.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("assets.rs"),
        code,
    )
    .unwrap();
}
