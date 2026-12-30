fn main() {
    // 与 Ruffle 桌面壳一致，给 Windows 主线程上的嵌套时间轴留出栈空间。
    // 只扩大虚拟地址预留，提交页数仍由链接器决定。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:4000000"),
            Ok("gnu") => println!("cargo:rustc-link-arg-bins=-Wl,--stack,4000000"),
            _ => {}
        }
    }
    // iOS 主线程默认栈仅 1MB。摩尔庄园部分场景(深层嵌套显示列表 / 递归 AS 脚本)递归很深,
    // 会撑爆主线程栈 → 撞栈保护页 EXC_BAD_ACCESS/SIGSEGV(真机崩溃报告:三函数逐层递归、
    // "Could not determine thread index for stack guard region")。winit 的事件循环(及其上跑的
    // Ruffle tick/render)在 iOS 上固定跑主线程,无法换大栈线程,故通过链接器把 LC_MAIN.stacksize
    // 调到 64MB(0x4000000,16KB 页对齐),给深层递归足够空间。仅对 iOS 目标二进制生效。
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("ios") {
        // 非 Xcode 模拟器构建没有签名团队，给钥匙串指定独立的模拟器访问组。
        if std::env::var("CARGO_CFG_TARGET_ABI").as_deref() == Ok("sim") {
            let file = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
                .join("../ios/Simulator.entitlements");
            println!("cargo:rerun-if-changed={}", file.display());
            println!(
                "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__entitlements,{}",
                file.display()
            );
        }
        println!("cargo:rerun-if-changed=src/ios_native.m");
        println!("cargo:rerun-if-changed=src/ios_stall.h");
        println!("cargo:rerun-if-changed=src/ios_credentials.h");
        println!("cargo:rustc-link-lib=framework=Security");
        cc::Build::new()
            .file("src/ios_native.m")
            .flag("-fobjc-arc")
            .compile("mole_ios_native");
        // ★只对 bin(main executable)加★:-stack_size 是 LC_MAIN 的属性,cdylib(本 crate
        //   crate-type 含 cdylib,给安卓/其它壳用)不是 main executable,给它加会链接失败
        //   (ld: -stack_size option can only be used when linking a main executable)。
        //   iOS 装机注入的正是 release/moleruffle 这个 bin,故 bins-only 完全够用。
        println!("cargo:rustc-link-arg-bins=-Wl,-stack_size,0x4000000");
    }
}
