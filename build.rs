fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint build failed");

    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/syncthing-gui.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/syncthing-gui.ico");
        res.set("ProductName", "Syncthing GUI");
        res.set(
            "FileDescription",
            "Interface leve em Rust e Slint para o Syncthing",
        );
        res.set("LegalCopyright", "GPL-3.0-or-later");
        res.compile()
            .expect("Failed to compile Windows resource icon");
    }
}
