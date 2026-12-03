fn main() {
    println!("cargo:rerun-if-changed=resources/icon.ico");
    println!("cargo:rerun-if-changed=resources/app.manifest");

    let mut res = winresource::WindowsResource::new();
    res.set_icon("resources/icon.ico");
    res.set("ProductName", "ClipLine");
    res.set("FileDescription", "ClipLine Desktop Organizer");
    res.set("CompanyName", "xscanzm");
    res.set("LegalCopyright", "xscanzm");
    res.set_manifest_file("resources/app.manifest");

    if let Err(e) = res.compile() {
        let sdk_rc = std::path::Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64");
        if sdk_rc.join("rc.exe").exists() {
            let mut retry = winresource::WindowsResource::new();
            retry.set_toolkit_path(sdk_rc.to_str().unwrap());
            retry.set_icon("resources/icon.ico");
            retry.set("ProductName", "ClipLine");
            retry.set("FileDescription", "ClipLine Desktop Organizer");
            retry.set("CompanyName", "xscanzm");
            retry.set("LegalCopyright", "xscanzm");
            retry.set_manifest_file("resources/app.manifest");
            retry.compile().expect("Failed to compile Windows resources with SDK rc.exe");
        } else {
            panic!("Failed to compile Windows resources: {e}");
        }
    }
}
