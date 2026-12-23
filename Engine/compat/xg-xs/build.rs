fn main() {
    println!("cargo:rerun-if-changed=native");
    println!("cargo:rerun-if-changed=vendor/addrlib");

    if std::env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        return;
    }

    let vendor = std::path::Path::new("vendor/addrlib");
    let mut native = cc::Build::new();
    native
        .cpp(true)
        .std("c++17")
        .warnings(false)
        .define("ADDR_GFX10_BUILD", "1")
        .define("LITTLEENDIAN_CPU", "1")
        .define("ADDR_SILENCE_ASSERT_ALWAYS", "1")
        .include(vendor.join("inc"))
        .include(vendor.join("src"))
        .include(vendor.join("src/core"))
        .include(vendor.join("src/chip/gfx10"))
        .file("native/address.cpp");

    for source in [
        "src/addrinterface.cpp",
        "src/core/addrobject.cpp",
        "src/core/addrelemlib.cpp",
        "src/core/addrlib.cpp",
        "src/core/addrlib2.cpp",
        "src/core/addrswizzler.cpp",
        "src/core/coord.cpp",
        "src/gfx10/gfx10addrlib.cpp",
    ] {
        native.file(vendor.join(source));
    }

    native.compile("sxng_addr_native");
}
