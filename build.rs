include!("src/logo.rs");
fn image(size: u32) -> Vec<u8> {
    let pixels = logo_size(size);
    let mask_row = ((size + 31) / 32) * 4;
    let mask = mask_row * size;
    let mut image = Vec::with_capacity(40 + pixels.len() + mask as usize);
    image.extend(40u32.to_le_bytes());
    image.extend(size.to_le_bytes());
    image.extend((size * 2).to_le_bytes());
    image.extend(1u16.to_le_bytes());
    image.extend(32u16.to_le_bytes());
    image.extend(0u32.to_le_bytes());
    image.extend(((pixels.len() + mask as usize) as u32).to_le_bytes());
    for _ in 0..4 {
        image.extend(0u32.to_le_bytes());
    }
    for row in pixels.chunks((size * 4) as usize).rev() {
        for c in row.chunks(4) {
            image.extend([c[2], c[1], c[0], c[3]]);
        }
    }
    image.resize(image.len() + mask as usize, 0);
    image
}
fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=src/logo.rs");
    let dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=native");
    let compile = |args: &[&str]| {
        let status = std::process::Command::new("g++")
            .current_dir(&dir)
            .args(["-std=c++17", "-O3", "-fno-exceptions", "-fno-rtti"])
            .args(args)
            .status()
            .expect("g++ from MinGW-w64 is required to build the UI");
        assert!(status.success(), "native renderer build");
    };
    for file in ["shader.cpp", "renderer.cpp"] {
        std::fs::copy(std::path::Path::new("native").join(file), dir.join(file)).unwrap();
    }
    compile(&["shader.cpp", "-ld3dcompiler", "-o", "shaders.exe"]);
    let shaders = std::process::Command::new(dir.join("shaders.exe"))
        .output()
        .unwrap();
    assert!(
        shaders.status.success(),
        "{}",
        String::from_utf8_lossy(&shaders.stderr)
    );
    std::fs::write(dir.join("shaders.h"), shaders.stdout).unwrap();
    compile(&["-c", "renderer.cpp", "-o", "renderer.o"]);
    println!(
        "cargo:rustc-link-arg-bins={}",
        dir.join("renderer.o").display()
    );
    println!("cargo:rustc-link-arg-bins=-ldxguid");
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 128, 256];
    let images: Vec<_> = sizes.iter().map(|s| image(*s)).collect();
    let mut ico = vec![0, 0, 1, 0];
    ico.extend((sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (size, image) in sizes.iter().zip(&images) {
        ico.extend([if *size == 256 { 0 } else { *size as u8 }; 2]);
        ico.extend([0, 0]);
        ico.extend(1u16.to_le_bytes());
        ico.extend(32u16.to_le_bytes());
        ico.extend((image.len() as u32).to_le_bytes());
        ico.extend(offset.to_le_bytes());
        offset += image.len() as u32;
    }
    for image in images {
        ico.extend(image);
    }
    std::fs::write(dir.join("app.ico"), ico).unwrap();
    std::fs::write(dir.join("icon.rc"), include_str!("app.rc")).unwrap();
    assert!(
        std::process::Command::new("windres")
            .current_dir(&dir)
            .args(["icon.rc", "-O", "coff", "-o", "icon.o"])
            .status()
            .unwrap()
            .success()
    );
    println!("cargo:rustc-link-arg-bins={}", dir.join("icon.o").display());
}
