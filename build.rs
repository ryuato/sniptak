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

    let ver = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION not set");
    let major: u16 = env::var("CARGO_PKG_VERSION_MAJOR").expect("CARGO_PKG_VERSION_MAJOR not set").parse().expect("invalid major version");
    let minor: u16 = env::var("CARGO_PKG_VERSION_MINOR").expect("CARGO_PKG_VERSION_MINOR not set").parse().expect("invalid minor version");
    let patch: u16 = env::var("CARGO_PKG_VERSION_PATCH").expect("CARGO_PKG_VERSION_PATCH not set").parse().expect("invalid patch version");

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
    if env::var("PROFILE").as_deref() == Ok("release") {
        println!("cargo:rustc-link-arg-bins=/OPT:REF,ICF=10");
        println!("cargo:rustc-link-arg-bins=/DEBUG:NONE");
    }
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

/// Builds a spec-compliant multi-size PNG-compressed 32-bit RGBA Windows `.ico` matching the
/// Sniptak tray icon (slate-blue rounded badge `#0078D4` with crisp white viewfinder corners and
/// center crosshair).
fn build_multi_size_ico(sizes: &[u32]) -> Vec<u8> {
    let entries: Vec<(u32, Vec<u8>)> = sizes.iter().map(|&sz| (sz, build_ico_png(sz))).collect();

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

fn build_ico_png(size: u32) -> Vec<u8> {
    let s = size as f32;
    let row_bytes = (size * 4) as usize;
    let mut raw = Vec::with_capacity((row_bytes + 1) * size as usize);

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

    let mut row = vec![0u8; row_bytes];
    for y in 0..size {
        row.fill(0);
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

            let (r, g, b) = if on_frame_v || on_frame_h || on_cross {
                (255u8, 255u8, 255u8)
            } else {
                // #0078D4
                (0x00u8, 0x78u8, 0xD4u8)
            };
            let i = (x * 4) as usize;
            row[i] = r;
            row[i + 1] = g;
            row[i + 2] = b;
            row[i + 3] = alpha;
        }
        // PNG filter type 1 (Sub, bpp = 4): adjacent identical RGBA pixels become zeros.
        raw.push(1);
        for i in 0..row_bytes {
            let left = if i >= 4 { row[i - 4] } else { 0 };
            raw.push(row[i].wrapping_sub(left));
        }
    }

    encode_rgba_png(size, size, &raw)
}

fn encode_rgba_png(width: u32, height: u32, filtered_scanlines: &[u8]) -> Vec<u8> {
    let mut png = Vec::with_capacity(256);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = [0u8; 13];
    ihdr[0..4].copy_from_slice(&width.to_be_bytes());
    ihdr[4..8].copy_from_slice(&height.to_be_bytes());
    ihdr[8] = 8; // bit depth
    ihdr[9] = 6; // color type: RGBA
    write_png_chunk(&mut png, *b"IHDR", &ihdr);

    let idat = zlib_compress_fixed(filtered_scanlines);
    write_png_chunk(&mut png, *b"IDAT", &idat);
    write_png_chunk(&mut png, *b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = out.len();
    out.extend_from_slice(&chunk_type);
    out.extend_from_slice(data);
    let crc = crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (0u32.wrapping_sub(crc & 1)));
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// Minimal RFC 1950 + RFC 1951 fixed-Huffman DEFLATE compressor with greedy LZ77 matching.
fn zlib_compress_fixed(data: &[u8]) -> Vec<u8> {
    struct BitWriter {
        buf: Vec<u8>,
        acc: u32,
        bits: u8,
    }
    impl BitWriter {
        fn write_bits(&mut self, val: u32, n: u8) {
            self.acc |= val << self.bits;
            self.bits += n;
            while self.bits >= 8 {
                self.buf.push(self.acc as u8);
                self.acc >>= 8;
                self.bits -= 8;
            }
        }
        fn write_huff(&mut self, code: u16, n: u8) {
            let rev = code.reverse_bits() >> (16 - n);
            self.write_bits(rev as u32, n);
        }
        fn write_litlen(&mut self, sym: u16) {
            match sym {
                0..=143 => self.write_huff(0x30 + sym, 8),
                144..=255 => self.write_huff(0x190 + (sym - 144), 9),
                256..=279 => self.write_huff(sym - 256, 7),
                _ => self.write_huff(0xC0 + (sym - 280), 8),
            }
        }
        fn finish(mut self) -> Vec<u8> {
            if self.bits > 0 {
                self.buf.push(self.acc as u8);
            }
            self.buf
        }
    }

    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];

    let mut w = BitWriter { buf: vec![0x78, 0x9C], acc: 0, bits: 0 };
    w.write_bits(1, 1); // BFINAL = 1
    w.write_bits(1, 2); // BTYPE = 01 (fixed Huffman)

    let mut i = 0;
    while i < data.len() {
        let mut best_len = 0usize;
        let mut best_dist = 0usize;
        if i + 3 <= data.len() {
            let max_dist = i.min(32768);
            let max_len = (data.len() - i).min(258);
            for dist in 1..=max_dist {
                if data[i - dist] != data[i] || data[i - dist + 1] != data[i + 1] || data[i - dist + 2] != data[i + 2] {
                    continue;
                }
                let mut len = 3;
                while len < max_len && data[i - dist + len] == data[i + len] {
                    len += 1;
                }
                if len > best_len {
                    best_len = len;
                    best_dist = dist;
                    if len == max_len {
                        break;
                    }
                }
            }
        }
        if best_len >= 3 {
            let li = LEN_BASE.partition_point(|&b| (b as usize) <= best_len) - 1;
            w.write_litlen(257 + li as u16);
            if LEN_EXTRA[li] > 0 {
                w.write_bits((best_len - LEN_BASE[li] as usize) as u32, LEN_EXTRA[li]);
            }
            let di = DIST_BASE.partition_point(|&b| (b as usize) <= best_dist) - 1;
            w.write_huff(di as u16, 5);
            if DIST_EXTRA[di] > 0 {
                w.write_bits((best_dist - DIST_BASE[di] as usize) as u32, DIST_EXTRA[di]);
            }
            i += best_len;
        } else {
            w.write_litlen(data[i] as u16);
            i += 1;
        }
    }
    w.write_litlen(256); // end-of-block

    let mut out = w.finish();
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}
