use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

const TIERS: &[&str] = &["12", "16", "28", "32"];

struct IconEntry {
    variant: String,
    view_box: String,
    elements: Vec<SvgElement>,
}

struct SvgElement {
    tag: String,
    attrs: Vec<(String, String)>,
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let icons_root = manifest_dir.join("icons");

    println!("cargo:rerun-if-changed={}", icons_root.display());

    let entries = collect_icons(&icons_root);
    let generated = generate_rust(&entries);

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let out_file = out_dir.join("icons_generated.rs");

    fs::write(&out_file, generated).expect("write icons_generated.rs");
}

fn collect_icons(icons_root: &Path) -> Vec<IconEntry> {
    let mut entries = Vec::new();

    for tier in TIERS {
        let dir = icons_root.join(tier);

        if !dir.exists() {
            continue;
        }

        println!("cargo:rerun-if-changed={}", dir.display());

        let mut files: Vec<PathBuf> = fs::read_dir(&dir)
            .expect("read icon tier directory")
            .filter_map(|entry| {
                let path = entry.expect("dir entry").path();
                (path.extension().and_then(|s| s.to_str()) == Some("svg")).then_some(path)
            })
            .collect();

        files.sort();

        for path in files {
            println!("cargo:rerun-if-changed={}", path.display());

            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .expect("utf-8 icon filename");
            let raw = fs::read_to_string(&path).expect("read svg icon");
            let expected_vb = format!("0 0 {tier} {tier}");

            validate_svg(&path, &raw, &expected_vb);

            let elements = parse_elements(&path, &raw);

            entries.push(IconEntry {
                variant: to_pascal_case(stem),
                view_box: expected_vb,
                elements,
            });
        }
    }

    assert!(!entries.is_empty(), "no SVG icons found under icons/");
    entries
}

fn validate_svg(path: &Path, raw: &str, expected_vb: &str) {
    let vb_attr = format!("viewBox=\"{expected_vb}\"");
    assert!(
        raw.contains(&vb_attr),
        "{}: missing required `{vb_attr}`",
        path.display()
    );

    let lower = raw.to_ascii_lowercase();
    for forbidden in ["#", "rgb(", "hsl(", "<style", "style="] {
        assert!(
            !lower.contains(forbidden),
            "{}: contains forbidden token `{forbidden}` (icons must use currentColor only)",
            path.display()
        );
    }
}

fn parse_elements(path: &Path, raw: &str) -> Vec<SvgElement> {
    let mut elements = Vec::new();
    let mut rest = raw;

    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];

        let Some(end) = rest.find('>') else {
            panic!("{}: unclosed XML tag", path.display());
        };

        let tag_body = rest[..end].trim();
        rest = &rest[end + 1..];

        if tag_body.starts_with('/') || tag_body.starts_with('!') || tag_body.starts_with('?') {
            continue;
        }

        let tag_body = tag_body.trim_end_matches('/').trim();
        let (tag, attr_src) = match tag_body.find(char::is_whitespace) {
            Some(idx) => (&tag_body[..idx], tag_body[idx..].trim()),
            None => (tag_body, ""),
        };

        if tag == "svg" {
            continue;
        }

        assert!(
            matches!(tag, "path" | "rect" | "circle"),
            "{}: unsupported SVG element `<{tag}>`",
            path.display()
        );

        let attrs = parse_attrs(path, attr_src);

        elements.push(SvgElement {
            tag: tag.to_owned(),
            attrs,
        });
    }

    assert!(
        !elements.is_empty(),
        "{}: SVG contains no drawable elements",
        path.display()
    );

    elements
}

fn parse_attrs(path: &Path, mut src: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();

    while !src.is_empty() {
        src = src.trim_start();
        if src.is_empty() {
            break;
        }

        let Some(eq) = src.find('=') else {
            panic!("{}: malformed attribute in `{src}`", path.display());
        };

        let key = src[..eq].trim();
        src = src[eq + 1..].trim_start();

        let Some(after_open) = src.strip_prefix('"') else {
            panic!(
                "{}: expected double-quoted value for `{key}`",
                path.display()
            );
        };

        let Some(close) = after_open.find('"') else {
            panic!("{}: unterminated quote for `{key}`", path.display());
        };

        let val = &after_open[..close];
        src = &after_open[close + 1..];

        attrs.push((map_attr_name(path, key).to_owned(), val.to_owned()));
    }

    attrs
}

fn map_attr_name(path: &Path, key: &str) -> &'static str {
    match key {
        "d" => "d",
        "x" => "x",
        "y" => "y",
        "width" => "width",
        "height" => "height",
        "rx" => "rx",
        "cx" => "cx",
        "cy" => "cy",
        "r" => "r",
        "fill" => "fill",
        "fill-opacity" => "fill_opacity",
        "stroke" => "stroke",
        "stroke-width" => "stroke_width",
        "stroke-linecap" => "stroke_linecap",
        "stroke-linejoin" => "stroke_linejoin",
        "stroke-opacity" => "stroke_opacity",
        "stroke-dasharray" => "stroke_dasharray",
        other => panic!("{}: unsupported SVG attribute `{other}`", path.display()),
    }
}

fn to_pascal_case(stem: &str) -> String {
    stem.split('-')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => String::new(),
            }
        })
        .collect()
}

fn generate_rust(entries: &[IconEntry]) -> String {
    let mut out = String::new();

    out.push_str("#[derive(Debug, Clone, Copy, PartialEq, Eq)]\n");
    out.push_str("pub enum IconName {\n");
    for entry in entries {
        let _ = writeln!(out, "    {},", entry.variant);
    }
    out.push_str("}\n\n");

    out.push_str("impl IconName {\n");
    out.push_str("    pub const fn view_box(self) -> &'static str {\n");
    out.push_str("        match self {\n");
    for entry in entries {
        let _ = writeln!(
            out,
            "            Self::{} => {:?},",
            entry.variant, entry.view_box
        );
    }
    out.push_str("        }\n");
    out.push_str("    }\n");
    out.push_str("}\n\n");

    out.push_str("pub(crate) fn render_shapes(name: IconName) -> Element {\n");
    out.push_str("    match name {\n");
    for entry in entries {
        let _ = writeln!(out, "        IconName::{} => rsx! {{", entry.variant);
        for el in &entry.elements {
            let _ = write!(out, "            {} {{ ", el.tag);
            for (idx, (k, v)) in el.attrs.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{k}: {v:?}");
            }
            out.push_str(" }\n");
        }
        out.push_str("        },\n");
    }
    out.push_str("    }\n");
    out.push_str("}\n");

    out
}
