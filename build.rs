fn main() {
    println!("cargo:rerun-if-changed=assets/rustoff.ico");
    slint_build::compile("ui/app.slint").unwrap();
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/rustoff.ico");
    res.set("ProductName", "Rustoff");
    res.set("FileDescription", "Rustoff");
    res.set("LegalCopyright", "Licence MIT");
    res.compile().unwrap();
}
