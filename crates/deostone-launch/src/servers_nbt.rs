use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::error::{LaunchError, Result};

/// Maximum nesting depth when parsing NBT to prevent stack overflow on malformed inputs.
const MAX_NBT_DEPTH: usize = 64;

/// A lossless representation of an NBT tag value.
#[derive(Debug, Clone, PartialEq)]
pub enum NbtValue {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<i8>),
    String(String),
    List { tag_id: u8, items: Vec<NbtValue> },
    Compound(Vec<(String, NbtValue)>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

impl NbtValue {
    pub fn tag_id(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::ByteArray(_) => 7,
            Self::String(_) => 8,
            Self::List { .. } => 9,
            Self::Compound(_) => 10,
            Self::IntArray(_) => 11,
            Self::LongArray(_) => 12,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Long(v) => Some(*v),
            Self::Int(v) => Some(*v as i64),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&NbtValue> {
        match self {
            Self::Compound(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// A lossless NBT compound representing a single entry in `servers.dat`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerNbtEntry {
    pub fields: Vec<(String, NbtValue)>,
}

impl ServerNbtEntry {
    pub fn new(name: impl Into<String>, ip: impl Into<String>) -> Self {
        Self {
            fields: vec![
                ("name".to_string(), NbtValue::String(name.into())),
                ("ip".to_string(), NbtValue::String(ip.into())),
            ],
        }
    }

    pub fn ip(&self) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == "ip")
            .and_then(|(_, v)| v.as_str())
    }

    pub fn name(&self) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k == "name")
            .and_then(|(_, v)| v.as_str())
    }

    pub fn normalized_ip(&self) -> Option<String> {
        self.ip().map(normalize_server_ip).filter(|s| !s.is_empty())
    }
}

/// Normalizes a Minecraft server address for deduplication:
/// trims whitespace, lowercases the host, and strips the default `:25565` port.
pub fn normalize_server_ip(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }
    // Bracketed IPv6: `[::1]:25565` -> `[::1]`
    if let Some(stripped) = trimmed.strip_suffix(":25565") {
        if stripped.starts_with('[') && stripped.ends_with(']') {
            return stripped.to_string();
        }
        // Standard hostname or IPv4 with single colon
        if !stripped.contains(':') {
            return stripped.to_string();
        }
    }
    trimmed
}

/// Encodes a Rust UTF-8 string into Java Modified UTF-8 bytes (without length prefix).
pub fn encode_java_mutf8(s: &str) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len());
    for u in s.encode_utf16() {
        if (0x0001..=0x007F).contains(&u) {
            out.push(u as u8);
        } else if u == 0x0000 || (0x0080..=0x07FF).contains(&u) {
            out.push(0xC0 | ((u >> 6) & 0x1F) as u8);
            out.push(0x80 | (u & 0x3F) as u8);
        } else {
            out.push(0xE0 | ((u >> 12) & 0x0F) as u8);
            out.push(0x80 | ((u >> 6) & 0x3F) as u8);
            out.push(0x80 | (u & 0x3F) as u8);
        }
    }
    if out.len() > u16::MAX as usize {
        return Err(LaunchError::Other(format!(
            "NBT string exceeds 65535 Modified UTF-8 bytes ({} bytes)",
            out.len()
        )));
    }
    Ok(out)
}

/// Decodes Java Modified UTF-8 bytes (including `0xC0 0x80` NUL and 6-byte surrogate pairs)
/// into a Rust `String`.
pub fn decode_java_mutf8(bytes: &[u8]) -> Result<String> {
    let mut utf16 = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        if b0 & 0x80 == 0 {
            utf16.push(b0 as u16);
            i += 1;
        } else if (b0 & 0xE0) == 0xC0 {
            if i + 1 >= bytes.len() {
                return Err(LaunchError::Other(
                    "truncated 2-byte Java Modified UTF-8 sequence".into(),
                ));
            }
            let b1 = bytes[i + 1];
            if (b1 & 0xC0) != 0x80 {
                return Err(LaunchError::Other(
                    "invalid continuation byte in 2-byte Java Modified UTF-8 sequence".into(),
                ));
            }
            let code_unit = (((b0 & 0x1F) as u16) << 6) | ((b1 & 0x3F) as u16);
            utf16.push(code_unit);
            i += 2;
        } else if (b0 & 0xF0) == 0xE0 {
            if i + 2 >= bytes.len() {
                return Err(LaunchError::Other(
                    "truncated 3-byte Java Modified UTF-8 sequence".into(),
                ));
            }
            let b1 = bytes[i + 1];
            let b2 = bytes[i + 2];
            if (b1 & 0xC0) != 0x80 || (b2 & 0xC0) != 0x80 {
                return Err(LaunchError::Other(
                    "invalid continuation byte in 3-byte Java Modified UTF-8 sequence".into(),
                ));
            }
            let code_unit = (((b0 & 0x0F) as u16) << 12)
                | (((b1 & 0x3F) as u16) << 6)
                | ((b2 & 0x3F) as u16);
            utf16.push(code_unit);
            i += 3;
        } else if (b0 & 0xF8) == 0xF0 {
            // Gracefully accept standard 4-byte UTF-8 if produced by third-party tools.
            if i + 3 >= bytes.len() {
                return Err(LaunchError::Other(
                    "truncated 4-byte UTF-8 sequence in NBT string".into(),
                ));
            }
            let b1 = bytes[i + 1];
            let b2 = bytes[i + 2];
            let b3 = bytes[i + 3];
            let cp = (((b0 & 0x07) as u32) << 18)
                | (((b1 & 0x3F) as u32) << 12)
                | (((b2 & 0x3F) as u32) << 6)
                | ((b3 & 0x3F) as u32);
            if let Some(ch) = char::from_u32(cp) {
                let mut buf = [0u16; 2];
                utf16.extend_from_slice(ch.encode_utf16(&mut buf));
            }
            i += 4;
        } else {
            return Err(LaunchError::Other(format!(
                "invalid leading byte 0x{b0:02X} in Java Modified UTF-8"
            )));
        }
    }
    Ok(String::from_utf16_lossy(&utf16))
}

struct NbtReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> NbtReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn read_exact(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.pos.saturating_add(n) > self.data.len() {
            return Err(LaunchError::Other(format!(
                "unexpected EOF reading {n} bytes at offset {}",
                self.pos
            )));
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8> {
        Ok(self.read_exact(1)?[0])
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    fn read_u16(&mut self) -> Result<u16> {
        let b = self.read_exact(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i16(&mut self) -> Result<i16> {
        let b = self.read_exact(2)?;
        Ok(i16::from_be_bytes([b[0], b[1]]))
    }

    fn read_i32(&mut self) -> Result<i32> {
        let b = self.read_exact(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i64(&mut self) -> Result<i64> {
        let b = self.read_exact(8)?;
        Ok(i64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_f32(&mut self) -> Result<f32> {
        let b = self.read_exact(4)?;
        Ok(f32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f64(&mut self) -> Result<f64> {
        let b = self.read_exact(8)?;
        Ok(f64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_string(&mut self) -> Result<String> {
        let len = self.read_u16()? as usize;
        let bytes = self.read_exact(len)?;
        decode_java_mutf8(bytes)
    }

    fn read_payload(&mut self, tag_id: u8, depth: usize) -> Result<NbtValue> {
        if depth > MAX_NBT_DEPTH {
            return Err(LaunchError::Other("NBT nesting depth exceeded".into()));
        }
        match tag_id {
            1 => Ok(NbtValue::Byte(self.read_i8()?)),
            2 => Ok(NbtValue::Short(self.read_i16()?)),
            3 => Ok(NbtValue::Int(self.read_i32()?)),
            4 => Ok(NbtValue::Long(self.read_i64()?)),
            5 => Ok(NbtValue::Float(self.read_f32()?)),
            6 => Ok(NbtValue::Double(self.read_f64()?)),
            7 => {
                let len = self.read_i32()?;
                if len < 0 {
                    return Err(LaunchError::Other("negative NBT ByteArray length".into()));
                }
                let raw = self.read_exact(len as usize)?;
                Ok(NbtValue::ByteArray(raw.iter().map(|&b| b as i8).collect()))
            }
            8 => Ok(NbtValue::String(self.read_string()?)),
            9 => {
                let elem_tag = self.read_u8()?;
                let len = self.read_i32()?;
                if len < 0 {
                    return Err(LaunchError::Other("negative NBT List length".into()));
                }
                let mut items = Vec::with_capacity(len.min(4096) as usize);
                for _ in 0..len {
                    items.push(self.read_payload(elem_tag, depth + 1)?);
                }
                Ok(NbtValue::List {
                    tag_id: elem_tag,
                    items,
                })
            }
            10 => {
                let mut fields = Vec::new();
                loop {
                    let child_tag = self.read_u8()?;
                    if child_tag == 0 {
                        break;
                    }
                    let name = self.read_string()?;
                    let value = self.read_payload(child_tag, depth + 1)?;
                    fields.push((name, value));
                }
                Ok(NbtValue::Compound(fields))
            }
            11 => {
                let len = self.read_i32()?;
                if len < 0 {
                    return Err(LaunchError::Other("negative NBT IntArray length".into()));
                }
                let mut out = Vec::with_capacity(len.min(4096) as usize);
                for _ in 0..len {
                    out.push(self.read_i32()?);
                }
                Ok(NbtValue::IntArray(out))
            }
            12 => {
                let len = self.read_i32()?;
                if len < 0 {
                    return Err(LaunchError::Other("negative NBT LongArray length".into()));
                }
                let mut out = Vec::with_capacity(len.min(4096) as usize);
                for _ in 0..len {
                    out.push(self.read_i64()?);
                }
                Ok(NbtValue::LongArray(out))
            }
            other => Err(LaunchError::Other(format!("unknown NBT tag id {other}"))),
        }
    }
}

fn write_mutf8_string(out: &mut Vec<u8>, s: &str) -> Result<()> {
    let encoded = encode_java_mutf8(s)?;
    out.extend_from_slice(&(encoded.len() as u16).to_be_bytes());
    out.extend_from_slice(&encoded);
    Ok(())
}

fn write_payload(out: &mut Vec<u8>, val: &NbtValue) -> Result<()> {
    match val {
        NbtValue::Byte(v) => out.push(*v as u8),
        NbtValue::Short(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtValue::Int(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtValue::Long(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtValue::Float(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtValue::Double(v) => out.extend_from_slice(&v.to_be_bytes()),
        NbtValue::ByteArray(arr) => {
            out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
            for &b in arr {
                out.push(b as u8);
            }
        }
        NbtValue::String(s) => write_mutf8_string(out, s)?,
        NbtValue::List { tag_id, items } => {
            let effective_tag = if items.is_empty() {
                *tag_id
            } else {
                items[0].tag_id()
            };
            out.push(effective_tag);
            out.extend_from_slice(&(items.len() as i32).to_be_bytes());
            for item in items {
                write_payload(out, item)?;
            }
        }
        NbtValue::Compound(fields) => {
            for (name, v) in fields {
                out.push(v.tag_id());
                write_mutf8_string(out, name)?;
                write_payload(out, v)?;
            }
            out.push(0); // TAG_End
        }
        NbtValue::IntArray(arr) => {
            out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
            for &v in arr {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
        NbtValue::LongArray(arr) => {
            out.extend_from_slice(&(arr.len() as i32).to_be_bytes());
            for &v in arr {
                out.extend_from_slice(&v.to_be_bytes());
            }
        }
    }
    Ok(())
}

/// Parses an uncompressed big-endian NBT root compound from `bytes`.
pub fn parse_nbt_root(bytes: &[u8]) -> Result<NbtValue> {
    let mut reader = NbtReader::new(bytes);
    let root_tag = reader.read_u8()?;
    if root_tag != 10 {
        return Err(LaunchError::Other(format!(
            "expected root TAG_Compound (10), got {root_tag}"
        )));
    }
    let _root_name = reader.read_string()?;
    reader.read_payload(10, 0)
}

/// Encodes a root `NbtValue::Compound` into uncompressed big-endian NBT bytes.
pub fn encode_nbt_root(root: &NbtValue) -> Result<Vec<u8>> {
    if root.tag_id() != 10 {
        return Err(LaunchError::Other(
            "root NBT value must be a TAG_Compound".into(),
        ));
    }
    let mut out = Vec::new();
    out.push(10);
    write_mutf8_string(&mut out, "")?;
    write_payload(&mut out, root)?;
    Ok(out)
}

/// Parses an uncompressed big-endian `servers.dat` NBT byte buffer into server entries.
pub fn parse_servers_dat_bytes(bytes: &[u8]) -> Result<Vec<ServerNbtEntry>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B {
        return Err(LaunchError::Other(
            "servers.dat appears to be GZip-compressed; Minecraft requires uncompressed NBT".into(),
        ));
    }
    let mut reader = NbtReader::new(bytes);
    let root_tag = reader.read_u8()?;
    if root_tag != 10 {
        return Err(LaunchError::Other(format!(
            "expected root TAG_Compound (10) in servers.dat, got {root_tag}"
        )));
    }
    let _root_name = reader.read_string()?;
    let root = reader.read_payload(10, 0)?;
    let NbtValue::Compound(root_fields) = root else {
        return Ok(Vec::new());
    };
    let mut servers = Vec::new();
    for (name, val) in root_fields {
        if name == "servers" {
            if let NbtValue::List { items, .. } = val {
                for item in items {
                    if let NbtValue::Compound(fields) = item {
                        servers.push(ServerNbtEntry { fields });
                    }
                }
            }
        }
    }
    Ok(servers)
}

/// Serializes server entries into uncompressed big-endian `servers.dat` NBT bytes.
pub fn encode_servers_dat_bytes(servers: &[ServerNbtEntry]) -> Result<Vec<u8>> {
    let list_items: Vec<NbtValue> = servers
        .iter()
        .map(|s| NbtValue::Compound(s.fields.clone()))
        .collect();
    let root = NbtValue::Compound(vec![(
        "servers".to_string(),
        NbtValue::List {
            tag_id: 10, // TAG_Compound
            items: list_items,
        },
    )]);
    let mut out = Vec::new();
    out.push(10); // root TAG_Compound
    write_mutf8_string(&mut out, "")?; // empty root name
    write_payload(&mut out, &root)?;
    Ok(out)
}

/// Reads `<path>` (`servers.dat`) as uncompressed NBT. Returns empty `Vec` if missing.
pub fn read_servers_dat(path: &Path) -> Result<Vec<ServerNbtEntry>> {
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => {
            return Err(LaunchError::io(
                format!("failed to read {}", path.display()),
                e,
            ));
        }
    };
    parse_servers_dat_bytes(&bytes)
}

/// Writes `servers.dat` atomically as uncompressed big-endian NBT, preserving any existing
/// file as `servers.dat_old` before the atomic swap.
pub fn write_servers_dat_atomic(path: &Path, servers: &[ServerNbtEntry]) -> Result<()> {
    let bytes = encode_servers_dat_bytes(servers)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| {
            LaunchError::io(format!("failed to create {}", parent.display()), e)
        })?;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("servers.dat");
    let tmp_path = path.with_file_name(format!("{file_name}.tmp"));
    let old_path = path.with_file_name(format!("{file_name}_old"));

    fs::write(&tmp_path, &bytes)
        .map_err(|e| LaunchError::io(format!("failed to write {}", tmp_path.display()), e))?;

    if path.exists() {
        let _ = fs::copy(path, &old_path);
        let _ = fs::remove_file(path);
    }

    fs::rename(&tmp_path, path)
        .map_err(|e| LaunchError::io(format!("failed to replace {}", path.display()), e))?;
    Ok(())
}

/// Merges two server lists, deduplicating by normalized IP (lowercased host, stripping `:25565`).
/// Entries in `primary` retain their order and take precedence over duplicates in `secondary`.
pub fn merge_server_lists(
    primary: &[ServerNbtEntry],
    secondary: &[ServerNbtEntry],
) -> Vec<ServerNbtEntry> {
    let mut seen = HashSet::new();
    let mut merged = Vec::with_capacity(primary.len() + secondary.len());

    for entry in primary.iter().chain(secondary.iter()) {
        if let Some(norm) = entry.normalized_ip() {
            if seen.insert(norm) {
                merged.push(entry.clone());
            }
        } else {
            merged.push(entry.clone());
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ip_strips_default_port_and_lowercases() {
        assert_eq!(normalize_server_ip("Play.Hypixel.NET:25565"), "play.hypixel.net");
        assert_eq!(normalize_server_ip("  mc.example.com  "), "mc.example.com");
        assert_eq!(
            normalize_server_ip("play.example.com:25566"),
            "play.example.com:25566"
        );
        assert_eq!(normalize_server_ip("[::1]:25565"), "[::1]");
        assert_eq!(normalize_server_ip("[::1]:25566"), "[::1]:25566");
    }

    #[test]
    fn java_mutf8_round_trips_ascii_nul_bmp_and_surrogates() {
        let samples = [
            "Hypixel Network",
            "§aGreen §lBold",
            "Server \u{0000} NUL",
            "Emoji 🚀🎮🔥 SMP",
            "日本語サーバー",
        ];
        for s in samples {
            let encoded = encode_java_mutf8(s).expect("encode");
            if s.contains('\0') {
                assert!(
                    encoded.windows(2).any(|w| w == [0xC0, 0x80]),
                    "NUL must be encoded as 0xC0 0x80"
                );
            }
            let decoded = decode_java_mutf8(&encoded).expect("decode");
            assert_eq!(decoded, s);
        }
    }

    #[test]
    fn uncompressed_servers_dat_round_trip_and_dedup() {
        let mut s1 = ServerNbtEntry::new("§bHypixel 🚀", "mc.Hypixel.net:25565");
        s1.fields.push(("acceptTextures".into(), NbtValue::Byte(1)));
        s1.fields.push(("hidden".into(), NbtValue::Byte(0)));

        let s2 = ServerNbtEntry::new("Local Test", "127.0.0.1:25566");
        let s_dup = ServerNbtEntry::new("Hypixel Dup", "MC.HYPIXEL.NET");

        let merged = merge_server_lists(&[s1.clone()], &[s_dup, s2.clone()]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].name(), Some("§bHypixel 🚀"));
        assert_eq!(merged[1].name(), Some("Local Test"));

        let bytes = encode_servers_dat_bytes(&merged).expect("encode nbt");
        // Must be uncompressed NBT starting with TAG_Compound (0x0A), NEVER GZip (0x1F 0x8B)
        assert_eq!(bytes[0], 0x0A);
        assert_ne!(&bytes[..2], &[0x1F, 0x8B]);

        let parsed = parse_servers_dat_bytes(&bytes).expect("parse nbt");
        assert_eq!(parsed, merged);
    }

    #[test]
    fn write_servers_dat_atomic_preserves_old_backup() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "deostone-servers-nbt-test-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&tmp_dir).unwrap();
        let path = tmp_dir.join("servers.dat");

        let first = vec![ServerNbtEntry::new("First", "one.example.com")];
        write_servers_dat_atomic(&path, &first).unwrap();
        assert!(path.exists());

        let second = vec![
            ServerNbtEntry::new("First", "one.example.com"),
            ServerNbtEntry::new("Second", "two.example.com"),
        ];
        write_servers_dat_atomic(&path, &second).unwrap();

        let old_path = tmp_dir.join("servers.dat_old");
        assert!(old_path.exists());
        assert_eq!(read_servers_dat(&old_path).unwrap(), first);
        assert_eq!(read_servers_dat(&path).unwrap(), second);

        let _ = fs::remove_dir_all(&tmp_dir);
    }
}
