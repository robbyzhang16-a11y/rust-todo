fn main() {
    println!("cargo:rerun-if-changed=assets/todo.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/todo.ico");
        res.set("ProductName", "Rust Todo");
        res.set("FileDescription", "Rust Todo");
        res.compile().expect("embed Windows application icon");
    }
}
