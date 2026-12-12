fn main() {
    println!("cargo:rerun-if-changed=src/vm.m");
    cc::Build::new()
        .file("src/vm.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .flag("-mmacosx-version-min=13.0")
        .compile("vm");
    for framework in ["Foundation", "Virtualization"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
