use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR not set"));
    let ico_path = out_dir.join("sniptak.ico");
    let rc_path = out_dir.join("sniptak.rc");
    let res_path = out_dir.join("sniptak.res");

    let ico_bytes = build_multi_size_ico(&[16, 32, 48, 64, 128]);
    fs::write(&ico_path, ico_bytes).expect("failed to write sniptak.ico");

    let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "1.0.0".into());
    let major: u16 = env::var("CARGO_PKG_VERSION_MAJOR").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let minor: u16 = env::var("CARGO_PKG_VERSION_MINOR").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let patch: u16 = env::var("CARGO_PKG_VERSION_PATCH").ok().and_then(|v| v.parse().ok()).unwrap_or(0);

    // Escape backslashes for .rc string literal.
    let ico_escaped = ico_path.to_string_lossy().replace('\\', "\\\\");
    let rc_content = format!(
        "1 ICON \"{ico_escaped}\"\r\n\
         1 VERSIONINFO\r\n\
         FILEVERSION {major},{minor},{patch},0\r\n\
         PRODUCTVERSION {major},{minor},{patch},0\r\n\
         FILEFLAGSMASK 0x3fL\r\n\
         FILEFLAGS 0x0L\r\n\
         FILEOS 0x40004L\r\n\
         FILETYPE 0x1L\r\n\
         FILESUBTYPE 0x0L\r\n\
         BEGIN\r\n\
             BLOCK \"StringFileInfo\"\r\n\
             BEGIN\r\n\
                 BLOCK \"080404b0\"\r\n\
                 BEGIN\r\n\
                     VALUE \"FileDescription\", \"Sniptak 轻量截图与贴图工具\\0\"\r\n\
                     VALUE \"FileVersion\", \"{ver}.0\\0\"\r\n\
                     VALUE \"InternalName\", \"sniptak\\0\"\r\n\
                     VALUE \"OriginalFilename\", \"sniptak.exe\\0\"\r\n\
                     VALUE \"ProductName\", \"Sniptak\\0\"\r\n\
                     VALUE \"ProductVersion\", \"{ver}\\0\"\r\n\
                 END\r\n\
             END\r\n\
             BLOCK \"VarFileInfo\"\r\n\
             BEGIN\r\n\
                 VALUE \"Translation\", 0x0804, 1200\r\n\
             END\r\n\
         END\r\n"
    );
    fs::write(&rc_path, rc_content).expect("failed to write sniptak.rc");

    let Some(rc_exe) = find_rc_exe() else {
        println!("cargo:warning=rc.exe not found; exe icon and version info will not be embedded");
        return;
    };

    let status = Command::new(&rc_exe)
        .arg("/nologo")
        .arg("/c65001")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("failed to run rc.exe");
    assert!(status.success(), "rc.exe failed with status {status}");

    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe")
        .arg("/?")
        .output()
        .is_ok()
    {
        return Some(PathBuf::from("rc.exe"));
    }

    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits_bin)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();

    for ver in versions.into_iter().rev() {
        let candidate = ver.join("x64").join("rc.exe");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Builds a spec-compliant multi-size 32-bit BGRA Windows `.ico` matching the Sniptak tray icon
/// (slate-blue rounded badge `#0078D4` with crisp white viewfinder corners and center crosshair).
fn build_multi_size_ico(sizes: &[u32]) -> Vec<u8> {
    let entries: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&sz| (sz, build_ico_dib(sz))).collect();

    let count = entries.len() as u16;
    let header_size = 6 + entries.len() * 16;
    let total_size = header_size + entries.iter().map(|(_, d)| d.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total_size);

    // ICONDIR header
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type = ICO
    out.extend_from_slice(&count.to_le_bytes());

    let mut offset = header_size as u32;
    for &(sz, ref data) in &entries {
        let dim = if sz >= 256 { 0u8 } else { sz as u8 };
        out.push(dim); // bWidth
        out.push(dim); // bHeight
        out.push(0); // bColorCount
        out.push(0); // bReserved
        out.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        out.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // dwBytesInRes
        out.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset
        offset += data.len() as u32;
    }

    for (_, data) in entries {
        out.extend_from_slice(&data);
    }
    out
}

fn build_ico_dib(size: u32) -> Vec<u8> {
    let s = size as f32;
    let mask_stride = size.div_ceil(32) * 4;
    let xor_bytes = (size * size * 4) as usize;
    let mask_bytes = (mask_stride * size) as usize;
    let mut buf = Vec::with_capacity(40 + xor_bytes + mask_bytes);

    // BITMAPINFOHEADER (40 bytes); biHeight is 2x size for ICO (XOR + AND masks).
    buf.extend_from_slice(&40u32.to_le_bytes());
    buf.extend_from_slice(&(size as i32).to_le_bytes());
    buf.extend_from_slice(&((size * 2) as i32).to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes());
    buf.extend_from_slice(&32u16.to_le_bytes());
    buf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    buf.extend_from_slice(&(xor_bytes as u32).to_le_bytes());
    buf.extend_from_slice(&[0u8; 16]);

    // Render pixels (top-down first, then write bottom-up for DIB).
    let mut rgba = vec![[0u8; 4]; (size * size) as usize];
    let center = (s - 1.0) * 0.5;
    let half_box = s * (13.5 / 32.0);
    let corner_r = s * (4.0 / 32.0);
    let inner_box = half_box - corner_r;

    let stroke = (s / 18.0).max(1.0);
    let frame_outer = s * (9.0 / 32.0);
    let frame_inner = frame_outer - stroke;
    let corner_gap = s * (3.2 / 32.0);
    let cross_half = s * (4.0 / 32.0);
    let cross_thick = (s / 24.0).max(0.8);

    for y in 0..size {
        for x in 0..size {
            let dx = (x as f32 - center).abs();
            let dy = (y as f32 - center).abs();

            // Signed distance to rounded square badge for crisp anti-aliased edge
            let qx = (dx - inner_box).max(0.0);
            let qy = (dy - inner_box).max(0.0);
            let sdf = qx.hypot(qy) - corner_r;
            let cov = (0.5 - sdf).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }

            let alpha = (cov * 255.0).round() as u8;
            let on_frame_v = dx >= frame_inner && dx <= frame_outer && dy <= frame_outer && dy >= corner_gap;
            let on_frame_h = dy >= frame_inner && dy <= frame_outer && dx <= frame_outer && dx >= corner_gap;
            let on_cross = (dx <= cross_thick && dy <= cross_half) || (dy <= cross_thick && dx <= cross_half);

            let (b, g, r) = if on_frame_v || on_frame_h || on_cross {
                (255u8, 255u8, 255u8)
            } else {
                // #0078D4
                (0xD4u8, 0x78u8, 0x00u8)
            };
            rgba[(y * size + x) as usize] = [b, g, r, alpha];
        }
    }

    // Bottom-up XOR BGRA rows
    for y in (0..size).rev() {
        for x in 0..size {
            buf.extend_from_slice(&rgba[(y * size + x) as usize]);
        }
    }

    // Bottom-up 1-bit AND mask rows
    for y in (0..size).rev() {
        let mut row = vec![0u8; mask_stride as usize];
        for x in 0..size {
            if rgba[(y * size + x) as usize][3] == 0 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        buf.extend_from_slice(&row);
    }

    buf
}
