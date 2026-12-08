use std::path::{Path, PathBuf};

fn find_latest_sdk_rc() -> Option<PathBuf> {
    let bin_root = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(bin_root)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("x64").join("rc.exe").exists())
        .collect();
    dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    dirs.into_iter().next().map(|p| p.join("x64"))
}

fn configure_res(res: &mut winresource::WindowsResource) {
    res.set_icon("resources/icon.ico");
    res.set("ProductName", "ClipLine");
    res.set("FileDescription", "ClipLine Desktop Organizer");
    res.set("CompanyName", "xscanzm");
    res.set("LegalCopyright", "xscanzm");
    res.set_manifest_file("resources/app.manifest");
}

fn main() {
    println!("cargo:rerun-if-changed=resources/icon.ico");
    println!("cargo:rerun-if-changed=resources/app.manifest");

    let mut res = winresource::WindowsResource::new();
    configure_res(&mut res);
    if let Err(e) = res.compile() {
        let Some(sdk_rc) = find_latest_sdk_rc() else {
            panic!("Failed to compile Windows resources: {e}");
        };
        let mut retry = winresource::WindowsResource::new();
        retry.set_toolkit_path(sdk_rc.to_str().unwrap_or_default());
        configure_res(&mut retry);
        retry
            .compile()
            .expect("Failed to compile Windows resources with SDK rc.exe");
    }
}
