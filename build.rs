fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set_manifest_file("assets/app.manifest");
        res.set("ProductName", "notefast");
        res.set("FileDescription", "notefast - a fast notepad");
        res.set("LegalCopyright", "MIT License");
        // The manifest carries DPI awareness and the common-controls version, so a build
        // without it must fail rather than ship a degraded exe.
        res.compile().expect("could not embed the icon and manifest");
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
}
