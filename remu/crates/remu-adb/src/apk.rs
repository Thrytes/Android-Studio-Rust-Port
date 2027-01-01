//! Narrow ZIP32 metadata reader. Package Manager validates payloads and signatures.
use std::{
    collections::BTreeSet,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};
fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "INVALID_ARCHIVE: malformed APK ZIP metadata",
    )
}
fn unknown() -> io::Error {
    io::Error::new(
        io::ErrorKind::Unsupported,
        "ABI_UNKNOWN: unsupported ZIP format or inspection limit",
    )
}
fn u16at(b: &[u8], p: usize) -> usize {
    u16::from_le_bytes(b[p..p + 2].try_into().unwrap()) as usize
}
fn u32at(b: &[u8], p: usize) -> u64 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap()) as u64
}
fn scan(path: &Path, abis: &mut BTreeSet<String>) -> io::Result<()> {
    let mut f = File::open(path)?;
    let meta = f.metadata()?;
    if !meta.is_file() || meta.len() < 22 {
        return Err(invalid());
    }
    let mut tail = vec![0; meta.len().min(65557) as usize];
    f.seek(SeekFrom::End(-(tail.len() as i64)))?;
    f.read_exact(&mut tail)?;
    let mut ends = (0..=tail.len() - 22).filter(|&i| {
        tail[i..i + 4] == *b"PK\x05\x06" && i + 22 + u16at(&tail, i + 20) == tail.len()
    });
    let i = ends.next().ok_or_else(invalid)?;
    if ends.next().is_some() {
        return Err(unknown());
    }
    let end = &tail[i..];
    let (count, size, start) = (u16at(end, 10), u32at(end, 12), u32at(end, 16));
    if count == 65535
        || size > 16 * 1024 * 1024
        || start == 0xffffffff
        || end[4..8] != [0; 4]
        || u16at(end, 8) != count
    {
        return Err(unknown());
    }
    if count == 0 || start + size != meta.len() - end.len() as u64 {
        return Err(invalid());
    }
    f.seek(SeekFrom::Start(start))?;
    let mut buf = vec![0; size as usize];
    f.read_exact(&mut buf)?;
    let mut cd = &buf[..];
    let mut names = BTreeSet::new();
    let mut local = Vec::new();
    for _ in 0..count {
        if cd.len() < 46 || &cd[..4] != b"PK\x01\x02" {
            return Err(invalid());
        }
        let (flags, method, packed, off) =
            (u16at(cd, 8), u16at(cd, 10), u32at(cd, 20), u32at(cd, 42));
        if flags & !0x80e != 0
            || !matches!(method, 0 | 8)
            || u16at(cd, 34) != 0
            || [off, packed, u32at(cd, 24)].contains(&0xffffffff)
        {
            return Err(unknown());
        }
        let n = u16at(cd, 28);
        let after = 46 + n + u16at(cd, 30) + u16at(cd, 32);
        if after > cd.len() || off + 30 + n as u64 + packed > start {
            return Err(invalid());
        }
        let name = std::str::from_utf8(&cd[46..46 + n]).map_err(|_| unknown())?;
        if name.contains(['\\', '\0'])
            || name
                .strip_suffix('/')
                .unwrap_or(name)
                .split('/')
                .any(|x| matches!(x, "" | "." | ".."))
            || !names.insert(name)
        {
            return Err(invalid());
        }
        // Do not trust a central name that disagrees with the local entry.
        f.seek(SeekFrom::Start(off))?;
        let mut header = [0; 30];
        f.read_exact(&mut header)?;
        if &header[..4] != b"PK\x03\x04"
            || u16at(&header, 6) != flags
            || u16at(&header, 8) != method
            || u16at(&header, 26) != n
            || off + 30 + n as u64 + u16at(&header, 28) as u64 + packed > start
        {
            return Err(invalid());
        }
        local.resize(n, 0);
        f.read_exact(&mut local)?;
        if local != name.as_bytes() {
            return Err(invalid());
        }
        let mut parts = name.split('/');
        if let (Some("lib"), Some(abi), Some(file), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        {
            if file.starts_with("lib") && file.ends_with(".so") && file.len() > 6 {
                if abi.len() > 64
                    || !abi
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                    || abis.len() >= 128
                {
                    return Err(unknown());
                }
                abis.insert(abi.to_owned());
            }
        }
        cd = &cd[after..];
    }
    if !cd.is_empty() {
        return Err(invalid());
    }
    Ok(())
}
/// Inspect the selected set together. Returns managed-only or native compatibility.
pub fn inspect_apks(paths: &[PathBuf]) -> io::Result<&'static str> {
    if paths.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "expected APKs"));
    }
    if paths.len() > 128 {
        return Err(unknown());
    }
    let mut abis = BTreeSet::new();
    for p in paths {
        scan(p, &mut abis)?;
    }
    if abis.is_empty() {
        return Ok("NO_NATIVE_LIBRARIES");
    }
    if abis.contains("x86_64") {
        return Ok("COMPATIBLE");
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("INSTALL_FAILED_NO_MATCHING_ABIS: {abis:?}, requires x86_64"),
    ))
}
/// Reject incompatible or uninspectable selected sets before deployment.
pub fn check_apk_abis(paths: &[PathBuf]) -> io::Result<()> {
    inspect_apks(paths).map(drop)
}
