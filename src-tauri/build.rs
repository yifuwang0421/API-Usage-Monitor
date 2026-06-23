fn main() {
    // 显式声明对图标文件的依赖，保证图标变更后会触发重新编译与资源嵌入。
    // 否则 tauri_build 生成的中间产物 (.res) mtime 不变，cargo 会跳过 winres，
    // 导致 dev 构建仍嵌入旧图标。
    println!("cargo:rerun-if-changed=icons/icon.ico");
    println!("cargo:rerun-if-changed=icons/icon.png");
    println!("cargo:rerun-if-changed=icons/Square30x30Logo.png");
    println!("cargo:rerun-if-changed=icons/Square44x44Logo.png");
    println!("cargo:rerun-if-changed=icons/Square71x71Logo.png");
    println!("cargo:rerun-if-changed=icons/Square89x89Logo.png");
    println!("cargo:rerun-if-changed=icons/Square107x107Logo.png");
    println!("cargo:rerun-if-changed=icons/Square142x142Logo.png");
    println!("cargo:rerun-if-changed=icons/Square150x150Logo.png");
    println!("cargo:rerun-if-changed=icons/Square284x284Logo.png");
    println!("cargo:rerun-if-changed=icons/Square310x310Logo.png");
    println!("cargo:rerun-if-changed=icons/StoreLogo.png");
    println!("cargo:rerun-if-changed=icons/32x32.png");
    println!("cargo:rerun-if-changed=icons/64x64.png");
    println!("cargo:rerun-if-changed=icons/128x128.png");
    println!("cargo:rerun-if-changed=icons/128x128@2x.png");

    tauri_build::build()
}
