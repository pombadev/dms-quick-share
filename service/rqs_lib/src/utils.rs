use std::fs::File;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use anyhow::anyhow;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use get_if_addrs::get_if_addrs;
use hkdf::Hkdf;
use num_bigint::{BigUint, ToBigInt};
use p256::elliptic_curve::rand_core::OsRng;
use p256::{PublicKey, SecretKey};
use rand::{Rng, RngCore};
use sha2::Sha256;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::CUSTOM_DOWNLOAD;

#[derive(Debug, Clone, PartialEq)]
#[allow(dead_code)]
pub enum DeviceType {
    Unknown = 0,
    Phone = 1,
    Tablet = 2,
    Laptop = 3,
}

#[allow(dead_code)]
impl DeviceType {
    pub fn from_raw_value(value: u8) -> Self {
        match value {
            0 => DeviceType::Unknown,
            1 => DeviceType::Phone,
            2 => DeviceType::Tablet,
            3 => DeviceType::Laptop,
            _ => DeviceType::Unknown,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RemoteDeviceInfo {
    pub name: String,
    pub device_type: DeviceType,
}

impl RemoteDeviceInfo {
    pub fn serialize(&self) -> Vec<u8> {
        // 1 byte: Version(3 bits)|Visibility(1 bit)|Device Type(3 bits)|Reserved(1 bit)
        let mut endpoint_info: Vec<u8> = vec![((self.device_type.clone() as u8) << 1) & 0b111];

        // 16 bytes: unknown random bytes
        endpoint_info.extend((0..16).map(|_| rand::rng().random_range(0..=255)));

        // Device name in UTF-8 prefixed with 1-byte length
        let name_chars = truncate_name(&self.name).as_bytes();
        endpoint_info.push(name_chars.len() as u8);
        endpoint_info.extend(name_chars);

        endpoint_info
    }
}

/// The wire format stores the name length in one byte, and mDNS TXT values are capped at 255 bytes.
fn truncate_name(name: &str) -> &str {
    let mut end = name.len().min(120);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

pub fn gen_mdns_name(endpoint_id: [u8; 4]) -> String {
    let mut name_b = Vec::new();

    let pcp: [u8; 1] = [0x23];
    name_b.extend_from_slice(&pcp);

    name_b.extend_from_slice(&endpoint_id);

    let service_id: [u8; 3] = [0xFC, 0x9F, 0x5E];
    name_b.extend_from_slice(&service_id);

    let unknown_bytes: [u8; 2] = [0x00, 0x00];
    name_b.extend_from_slice(&unknown_bytes);

    URL_SAFE_NO_PAD.encode(&name_b)
}

/// Contains random bytes, so everything that describes this computer has to use the same one.
pub fn gen_endpoint_info(device_type: u8, device_name: &str) -> Vec<u8> {
    let mut record = Vec::new();

    // 1 byte: Version(3 bits)|Visibility(1 bit)|Device Type(3 bits)|Reserved(1 bits)
    // Device types: unknown=0, phone=1, tablet=2, laptop=3
    record.push(device_type << 1);

    let unknown_bytes = rand::rng().random::<[u8; 16]>();
    record.extend_from_slice(&unknown_bytes);

    let device_name = truncate_name(device_name).as_bytes();
    let length = device_name.len() as u8;
    record.push(length);
    record.extend_from_slice(device_name);
    record
}

pub fn encode_mdns_endpoint_info(endpoint_info: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(endpoint_info)
}

pub fn parse_mdns_endpoint_info(encoded_str: &str) -> Result<(DeviceType, String), anyhow::Error> {
    parse_endpoint_info(&URL_SAFE_NO_PAD.decode(encoded_str)?)
}

pub fn parse_endpoint_info(decoded_bytes: &[u8]) -> Result<(DeviceType, String), anyhow::Error> {
    if decoded_bytes.len() < 19 {
        return Err(anyhow!("Invalid data length"));
    }

    let device_type = (decoded_bytes[0] >> 1) & 0x7;
    let name_length = decoded_bytes[17] as usize;
    if 18 + name_length > decoded_bytes.len() {
        return Err(anyhow!("Invalid name length"));
    }

    let device_name_bytes = &decoded_bytes[18..18 + name_length];
    let device_name = String::from_utf8(device_name_bytes.to_vec())?;

    Ok((DeviceType::from_raw_value(device_type), device_name))
}

/// The part of an mDNS service name that identifies the device, the same one it uses over Bluetooth
pub fn endpoint_id_from_mdns_name(fullname: &str) -> Option<String> {
    let name = URL_SAFE_NO_PAD.decode(fullname.split('.').next()?).ok()?;
    String::from_utf8(name.get(1..5)?.to_vec()).ok()
}

pub async fn stream_read_exact(
    socket: &mut (impl AsyncRead + Unpin + ?Sized),
    buf: &mut [u8],
) -> Result<(), anyhow::Error> {
    match socket.read_exact(buf).await {
        Ok(_) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

pub fn gen_ecdsa_keypair() -> (SecretKey, PublicKey) {
    let secret_key = SecretKey::random(&mut OsRng);
    let public_key = secret_key.public_key();

    (secret_key, public_key)
}

pub fn encode_point(unsigned: Bytes) -> Result<Vec<u8>, anyhow::Error> {
    let big_int = BigUint::from_bytes_be(&unsigned)
        .to_bigint()
        .ok_or_else(|| anyhow!("Failed to convert to bigint"))?;

    Ok(big_int.to_signed_bytes_be())
}

/// The opposite of `encode_point`, which drops leading zeros and may add one for the sign.
pub fn decode_point(x: &[u8], y: &[u8]) -> Result<PublicKey, anyhow::Error> {
    let mut bytes = vec![0x04];
    for number in [x, y] {
        let start = number.iter().position(|it| *it != 0).unwrap_or(number.len());
        let digits = &number[start..];
        let padding = 32usize
            .checked_sub(digits.len())
            .ok_or_else(|| anyhow!("The other device's key is too long"))?;
        bytes.extend(std::iter::repeat_n(0, padding));
        bytes.extend_from_slice(digits);
    }
    PublicKey::from_sec1_bytes(&bytes).map_err(|_| anyhow!("The other device's key isn't valid"))
}

pub fn hkdf_extract_expand(
    salt: &[u8],
    input: &[u8],
    info: &[u8],
    output_len: usize,
) -> Result<Vec<u8>, anyhow::Error> {
    let hkdf = Hkdf::<Sha256>::new(Some(salt), input);
    let mut okm = vec![0u8; output_len];
    hkdf.expand(info, &mut okm)
        .map_err(|e| anyhow!("HKDF expand failed: {}", e))?;
    Ok(okm)
}

pub fn to_four_digit_string(bytes: &Vec<u8>) -> String {
    let k_hash_modulo = 9973;
    let k_hash_base_multiplier = 31;

    let mut hash = 0;
    let mut multiplier = 1;
    for &byte in bytes {
        let byte = byte as i8 as i32;
        hash = (hash + byte * multiplier) % k_hash_modulo;
        multiplier = (multiplier * k_hash_base_multiplier) % k_hash_modulo;
    }

    format!("{:04}", hash.abs())
}

pub fn gen_random(size: usize) -> Vec<u8> {
    let mut data = vec![0; size];
    rand::rng().fill_bytes(&mut data);

    data
}

/// Reduces a peer-supplied name to a single path component so it can't escape the download folder.
pub fn sanitize_file_name(name: &str) -> String {
    const MAX_BYTES: usize = 200;

    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        return "file".into();
    }
    if cleaned.len() <= MAX_BYTES {
        return cleaned.into();
    }

    let extension = Path::new(cleaned)
        .extension()
        .and_then(|it| it.to_str())
        .filter(|it| it.len() <= 16)
        .map(|it| format!(".{it}"))
        .unwrap_or_default();
    let mut end = MAX_BYTES - extension.len();
    while !cleaned.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{extension}", &cleaned[..end])
}

/// Creates a new file in `dir`, numbering the name (`a.txt`, `a (1).txt`, ...) instead of overwriting.
pub fn create_unique_file(dir: &Path, name: &str) -> std::io::Result<(File, PathBuf)> {
    let name = sanitize_file_name(name);
    let as_path = Path::new(&name);
    let stem = as_path.file_stem().and_then(|it| it.to_str()).unwrap_or(&name);
    let extension = as_path
        .extension()
        .and_then(|it| it.to_str())
        .map(|it| format!(".{it}"))
        .unwrap_or_default();

    let mut counter = 0;
    loop {
        let candidate = if counter == 0 {
            dir.join(&name)
        } else {
            dir.join(format!("{stem} ({counter}){extension}"))
        };
        match File::options().write(true).create_new(true).open(&candidate) {
            Ok(file) => return Ok((file, candidate)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => counter += 1,
            Err(e) => return Err(e),
        }
    }
}

pub fn get_download_dir() -> PathBuf {
    let cdown = CUSTOM_DOWNLOAD.read();
    match cdown {
        Ok(mg) => {
            if mg.is_some() {
                return mg.as_ref().unwrap().to_path_buf();
            }
        }
        Err(_) => {
            // TODO
        }
    }

    if let Some(user_dirs) = directories::UserDirs::new() {
        if let Some(dd) = user_dirs.download_dir() {
            return dd.to_path_buf();
        }

        return user_dirs.home_dir().to_path_buf();
    }

    Path::new("/").to_path_buf()
}

pub fn is_not_self_ip(ip_address: &Ipv4Addr) -> bool {
    if let Ok(if_addrs) = get_if_addrs() {
        for if_addr in if_addrs {
            if if_addr.ip() == *ip_address {
                return false;
            }
        }
    }

    true
}

pub fn create_text_preview(text: &str, max_chars: usize) -> String {
    // Flatten newlines so the preview renders cleanly on a single line
    let single_line = text.lines().next().unwrap_or("").trim();

    let char_count = single_line.chars().count();
    if char_count <= max_chars {
        single_line.to_string()
    } else {
        let truncated: String = single_line.chars().take(max_chars).collect();
        format!("{truncated}…")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_survive_the_trip_even_with_leading_zeros() {
        use p256::elliptic_curve::sec1::ToEncodedPoint;
        let mut short_ones = 0;
        while short_ones < 4 {
            let (_, key) = gen_ecdsa_keypair();
            let point = key.to_encoded_point(false);
            let encode = |it: &[u8]| encode_point(Bytes::from(it.to_vec())).unwrap();
            let (x, y) = (encode(point.x().unwrap()), encode(point.y().unwrap()));
            short_ones += usize::from(x.len() < 32 || y.len() < 32);
            assert_eq!(decode_point(&x, &y).unwrap(), key);
        }
        assert!(decode_point(&[1; 32], &[1; 32]).is_err());
        assert!(decode_point(&[1; 40], &[1; 32]).is_err());
        assert!(decode_point(&[], &[]).is_err());
    }

    #[test]
    fn sanitize_keeps_names_inside_the_folder() {
        for (input, expected) in [
            ("photo.jpg", "photo.jpg"),
            ("../../.bashrc", ".bashrc"),
            ("/etc/passwd", "passwd"),
            ("..\\..\\evil.exe", "evil.exe"),
            ("..", "file"),
            ("a/..", "file"),
            ("", "file"),
            ("dir/", "file"),
            ("a\nb\0.txt", "ab.txt"),
            ("नमस्ते.txt", "नमस्ते.txt"),
        ] {
            assert_eq!(sanitize_file_name(input), expected, "{input:?}");
        }

        let long = sanitize_file_name(&format!("{}.jpeg", "न".repeat(300)));
        assert!(long.len() <= 200 && long.ends_with(".jpeg"));
    }

    #[test]
    fn unique_files_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("rqs-unique-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let names: Vec<_> = (0..3)
            .map(|_| create_unique_file(&dir, "../a.txt").unwrap().1)
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            names,
            [dir.join("a.txt"), dir.join("a (1).txt"), dir.join("a (2).txt")]
        );
    }

    #[test]
    fn test_gen_and_parse_mdns_info() {
        let device_name = "a_device_name";
        let device_type = DeviceType::Laptop;

        dbg!(&device_type);
        dbg!(device_type.clone() as u8);

        let info = encode_mdns_endpoint_info(&gen_endpoint_info(device_type.clone() as u8, device_name));
        let parse_info = parse_mdns_endpoint_info(&info).unwrap();

        assert_eq!(parse_info.1, device_name);
        assert_eq!(parse_info.0, device_type);
    }
}
