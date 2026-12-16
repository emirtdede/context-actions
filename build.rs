//! Embeds `assets/app.ico` as the Windows executable resource icon (ID 1) without external crates.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/app.ico");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let ico = fs::read("assets/app.ico").expect("assets/app.ico must exist");
    let res = build_icon_res(&ico).expect("assets/app.ico must be a valid ICO");

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by Cargo"));
    let res_path = out_dir.join("app_icon.res");
    fs::write(&res_path, res).expect("write app_icon.res");
    println!("cargo:rustc-link-arg-bins={}", res_path.display());
}

fn build_icon_res(ico: &[u8]) -> Result<Vec<u8>, &'static str> {
    if ico.len() < 6 {
        return Err("ICO header truncated");
    }
    let reserved = u16::from_le_bytes([ico[0], ico[1]]);
    let kind = u16::from_le_bytes([ico[2], ico[3]]);
    let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
    if reserved != 0 || kind != 1 || count == 0 || ico.len() < 6 + count * 16 {
        return Err("invalid ICO directory");
    }

    let mut out = Vec::with_capacity(ico.len() + 512);
    // Standard 32-byte empty Win32 .res file prefix record.
    write_res_record(&mut out, 0, 0, 0, 0, &[]);

    let mut group = Vec::with_capacity(6 + count * 14);
    group.extend_from_slice(&0_u16.to_le_bytes());
    group.extend_from_slice(&1_u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());

    for index in 0..count {
        let entry = &ico[6 + index * 16..6 + (index + 1) * 16];
        let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
        let offset = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
        let end = offset.checked_add(size).ok_or("ICO entry overflow")?;
        if size == 0 || end > ico.len() {
            return Err("ICO frame out of bounds");
        }
        let icon_id = (index + 1) as u16;
        // RT_ICON = 3
        write_res_record(&mut out, 3, icon_id, 0x1010, 0, &ico[offset..end]);

        // GRPICONDIRENTRY (14 bytes): first 12 bytes of ICONDIRENTRY + u16 resource ID.
        group.extend_from_slice(&entry[0..12]);
        group.extend_from_slice(&icon_id.to_le_bytes());
    }

    // RT_GROUP_ICON = 14, resource ID = 1 (default application icon in Windows Explorer/Shell).
    write_res_record(&mut out, 14, 1, 0x1030, 0, &group);
    Ok(out)
}

fn write_res_record(
    out: &mut Vec<u8>,
    res_type: u16,
    res_name: u16,
    memory_flags: u16,
    language_id: u16,
    data: &[u8],
) {
    out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // DataSize
    out.extend_from_slice(&32_u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&0xFFFF_u16.to_le_bytes()); // Type ordinal marker
    out.extend_from_slice(&res_type.to_le_bytes());
    out.extend_from_slice(&0xFFFF_u16.to_le_bytes()); // Name ordinal marker
    out.extend_from_slice(&res_name.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&memory_flags.to_le_bytes());
    out.extend_from_slice(&language_id.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes()); // Version
    out.extend_from_slice(&0_u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}
