use std::env;
use std::path::Path;

fn main() {
    // Windows 资源与安装包共用同一个图标，变更时重新嵌入。
    let icon = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../packaging/windows/cemcl.ico");
    println!("cargo:rerun-if-changed={}", icon.display());
    println!("cargo:rerun-if-changed=build.rs");

    // 按目标平台而非构建主机判断，交叉编译到 Windows 时同样嵌入资源。
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut res = winresource::WindowsResource::new();
    res.set_icon(icon.to_str().expect("icon path is not valid UTF-8"))
        .set("ProductName", "CEMCL")
        .set("FileDescription", "CEMCL")
        .set("InternalName", "cemcl")
        .set("OriginalFilename", "cemcl.exe")
        .set("CompanyName", "a2559fb")
        .set(
            "LegalCopyright",
            "Copyright © a2559fb. Licensed under the Apache License 2.0.",
        );
    // 只链接到启动器二进制，避免影响库和测试二进制。
    res.compile_for("cemcl")
        .expect("failed to compile Windows resources");
}
