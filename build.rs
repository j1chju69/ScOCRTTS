fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // 32비트 Windows 빌드에서도 64비트 OS에서 4GB 가상 주소 공간을 활용할 수 있도록 안전망 추가
        if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86") {
            println!("cargo:rustc-link-arg=/LARGEADDRESSAWARE");
        }
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Windows 실행 파일 아이콘 적용 실패: {}", e);
        }
    }
}
