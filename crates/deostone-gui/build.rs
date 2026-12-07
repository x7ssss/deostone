fn main() {
    println!("cargo:rerun-if-changed=assets/deostone.ico");
    println!("cargo:rerun-if-changed=assets/deostone.png");

    #[cfg(windows)]
    {
        if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
            let mut res = winresource::WindowsResource::new();
            res.set_icon("assets/deostone.ico");
            if let Err(err) = res.compile() {
                println!("cargo:warning=winresource skipped: {err}");
            }
        }
    }
}
