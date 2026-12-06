//! Windows: build the app icon into undercurrent.exe, so Explorer, the
//! taskbar and shortcuts show it. Nothing to do elsewhere.

fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("packaging/icons/undercurrent.ico");
        res.compile().expect("couldn't build the Windows icon resource");
    }
    println!("cargo:rerun-if-changed=packaging/icons/undercurrent.ico");
}
