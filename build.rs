fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/logos/ShredderLogoGlitched.png");

    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_icon::embed();
    }
}

#[cfg(windows)]
mod windows_icon {
    use std::{
        env,
        fs::{self, File},
        io::Cursor,
        path::{Path, PathBuf},
        process::Command,
    };

    pub fn embed() {
        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
        let png_path = Path::new("assets/logos/ShredderLogoGlitched.png");
        let ico_path = out_dir.join("shredder.ico");
        let rc_path = out_dir.join("shredder.rc");
        let res_path = out_dir.join("shredder.res");

        write_multi_size_ico(png_path, &ico_path)
            .expect("Failed to build shredder.ico from PNG logo");

        let ico_rc_str = ico_path.to_string_lossy().replace('\\', "/");
        fs::write(&rc_path, format!("1 ICON \"{ico_rc_str}\"\n"))
            .expect("Failed to write shredder.rc");

        let rc_exe = find_rc_exe().expect("Could not locate Windows SDK rc.exe");
        let status = Command::new(&rc_exe)
            .arg("/nologo")
            .arg(format!("/fo{}", res_path.display()))
            .arg(&rc_path)
            .status()
            .expect("Failed to invoke rc.exe");
        if !status.success() {
            panic!("rc.exe exited with status {status}");
        }

        println!("cargo:rustc-link-arg-bins={}", res_path.display());
    }

    fn write_multi_size_ico(
        src_png: &Path,
        dst_ico: &Path,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let img = image::open(src_png)?;
        let sizes: [u32; 5] = [16, 32, 48, 64, 256];
        let mut entries: Vec<(u32, Vec<u8>)> = Vec::with_capacity(sizes.len());

        for &sz in &sizes {
            let resized = img.resize_exact(sz, sz, image::imageops::FilterType::Lanczos3);
            let mut buf = Cursor::new(Vec::new());
            resized.write_to(&mut buf, image::ImageFormat::Png)?;
            entries.push((sz, buf.into_inner()));
        }

        let count = entries.len() as u16;
        let mut ico = Vec::new();
        // ICONDIR header: reserved (0), type (1 = icon), count
        ico.extend_from_slice(&0u16.to_le_bytes());
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&count.to_le_bytes());

        let mut offset = 6u32 + (entries.len() as u32) * 16;
        for (sz, data) in &entries {
            let dim = if *sz >= 256 { 0u8 } else { *sz as u8 };
            ico.push(dim); // bWidth
            ico.push(dim); // bHeight
            ico.push(0); // bColorCount
            ico.push(0); // bReserved
            ico.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
            ico.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
            ico.extend_from_slice(&(data.len() as u32).to_le_bytes()); // dwBytesInRes
            ico.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset
            offset += data.len() as u32;
        }

        for (_, data) in &entries {
            ico.extend_from_slice(data);
        }

        let mut f = File::create(dst_ico)?;
        std::io::Write::write_all(&mut f, &ico)?;
        Ok(())
    }

    fn find_rc_exe() -> Option<PathBuf> {
        if let Ok(path_var) = env::var("PATH") {
            for dir in env::split_paths(&path_var) {
                let cand = dir.join("rc.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }

        let arch = if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86") {
            "x86"
        } else {
            "x64"
        };

        for root in [
            r"C:\Program Files (x86)\Windows Kits\10\bin",
            r"C:\Program Files\Windows Kits\10\bin",
        ] {
            let Ok(read_dir) = fs::read_dir(root) else {
                continue;
            };
            let mut versions: Vec<PathBuf> = read_dir
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| p.is_dir())
                .collect();
            versions.sort();
            versions.reverse();
            for ver in versions {
                let cand = ver.join(arch).join("rc.exe");
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }

        None
    }
}
