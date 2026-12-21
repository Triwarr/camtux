//! Windows: put the app icon and version details into camtux.exe.

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/camtux.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/camtux.ico");
        res.set("ProductName", "CamTux");
        res.set("FileDescription", "CamTux - screen recorder and video editor");
        res.set("LegalCopyright", "MIT licence");
        if let Err(e) = res.compile() {
            panic!("could not embed the Windows icon: {e}");
        }
    }
}
