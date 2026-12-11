use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    let out_path = env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("dist/openapi/buh-v1.json"));

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).expect("create OpenAPI output directory");
    }

    let spec = api::openapi_spec();
    let json = serde_json::to_string_pretty(&spec).expect("serialize OpenAPI spec");

    fs::write(&out_path, format!("{json}\n")).expect("write OpenAPI spec");
    println!("Wrote {}", out_path.display());
}
