fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "noterust");
        res.set("FileDescription", "noterust - a fast notepad");
        res.set("LegalCopyright", "MIT License");
        if let Err(e) = res.compile() {
            // A missing resource compiler must not break the build; the exe just has no icon.
            println!("cargo:warning=could not embed icon: {e}");
        }
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
