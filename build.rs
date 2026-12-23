//! Puts the user guide (docs/guide) into the program; on Windows also the app
//! icon and version details into camtux.exe.

/// Write `$OUT_DIR/guide.rs`: every page and picture of the guide.
fn guide() {
    use std::path::Path;
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs").join("guide");
    println!("cargo:rerun-if-changed=docs/guide");
    let (mut pages, mut pictures) = (String::new(), String::new());
    let mut dirs = vec![root.clone()];
    let mut files = vec![];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).expect("docs/guide").flatten() {
            if e.path().is_dir() { dirs.push(e.path()) } else { files.push(e.path()) }
        }
    }
    files.sort();
    for f in files {
        println!("cargo:rerun-if-changed={}", f.display());
        let name = f.strip_prefix(&root).unwrap().with_extension("").to_string_lossy().replace('\\', "/");
        match f.extension().and_then(|e| e.to_str()) {
            Some("md") => pages.push_str(&format!("({name:?}, include_str!({:?})),\n", f.display().to_string())),
            Some("png") => pictures.push_str(&format!("({:?}, include_bytes!({:?})),\n", name.rsplit('/').next().unwrap(), f.display().to_string())),
            _ => {}
        }
    }
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("guide.rs");
    std::fs::write(out, format!("static PAGES: &[(&str, &str)] = &[{pages}];\nstatic PICTURES: &[(&str, &[u8])] = &[{pictures}];\n")).unwrap();
}

fn main() {
    guide();
    println!("cargo:rerun-if-changed=assets/icons/camtux.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/camtux.ico");
        res.set("ProductName", "CamTux");
        res.set("FileDescription", "CamTux - screen recorder and video editor");
        res.set("LegalCopyright", "Copyright (C) 2026 Triwar Design. GNU GPL v3 or later");
        if let Err(e) = res.compile() {
            panic!("could not embed the Windows icon: {e}");
        }
    }
}
