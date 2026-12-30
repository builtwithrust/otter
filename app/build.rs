fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("failed to compile app.slint");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        // File details (Properties > Details, Task Manager).
        res.set("ProductName", "Otter");
        res.set("FileDescription", "Otter");
        res.set("CompanyName", "builtwithrust");
        res.set("LegalCopyright", "© 2026 builtwithrust");
        res.compile().expect("failed to embed Windows icon resource");
    }
}
