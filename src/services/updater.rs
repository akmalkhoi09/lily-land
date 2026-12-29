use crate::services::{atomic_write_file, http_agent};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};

pub const REPO_API_LATEST: &str = "https://api.github.com/repos/akmalkhoi09/lily-land/releases/latest";
const ALLOWED_DOWNLOAD_PREFIX: &str =
    "https://github.com/akmalkhoi09/lily-land/releases/download/";
const MIN_INSTALLER_BYTES: u64 = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 50 * 1024 * 1024;

pub fn current_version() -> &'static str {
    option_env!("LILY_LAND_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: String,
    pub installer_name: String,
    pub installer_url: String,
    pub sha256sums_url: Option<String>,
    pub html_url: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    html_url: String,
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

pub fn parse_semver(raw: &str) -> Option<(u32, u32, u32)> {
    let s = raw.trim().trim_start_matches(['v', 'V']);
    let mut parts = s.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch_part = parts.next()?;
    let patch_digits: String = patch_part.chars().take_while(|c| c.is_ascii_digit()).collect();
    if patch_digits.is_empty() {
        return None;
    }
    let patch = patch_digits.parse::<u32>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.contains('\\') && !name.contains("..")
}

pub fn parse_latest_release_json(body: &str) -> Result<ReleaseInfo, String> {
    let rel: GhRelease = serde_json::from_str(body)
        .map_err(|e| format!("Format respons GitHub tidak valid: {e}"))?;
    let (maj, min, pat) = parse_semver(&rel.tag_name)
        .ok_or_else(|| format!("Tag versi tidak valid: {}", rel.tag_name))?;
    let installer = rel
        .assets
        .iter()
        .find(|a| {
            a.name.starts_with("Lily-Land-Setup-")
                && a.name.ends_with(".exe")
                && is_safe_asset_name(&a.name)
                && a.browser_download_url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
        })
        .ok_or_else(|| "File installer Lily-Land-Setup-*.exe tidak ditemukan di rilis.".to_string())?;
    let sha256sums_url = rel
        .assets
        .iter()
        .find(|a| {
            a.name == "SHA256SUMS.txt"
                && a.browser_download_url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
        })
        .map(|a| a.browser_download_url.clone());

    Ok(ReleaseInfo {
        tag: rel.tag_name,
        version: format!("{maj}.{min}.{pat}"),
        installer_name: installer.name.clone(),
        installer_url: installer.browser_download_url.clone(),
        sha256sums_url,
        html_url: rel.html_url,
    })
}

pub fn parse_sha256_for_file(sums_text: &str, filename: &str) -> Option<String> {
    for line in sums_text.lines() {
        let mut it = line.split_whitespace();
        let Some(hash) = it.next() else { continue };
        let Some(name) = it.next() else { continue };
        if name.trim_start_matches('*') == filename
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

// Pure FIPS 180-4 SHA-256 to verify downloaded installers without extra crates.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity((data.len() + 9 + 63) & !63);
    msg.extend_from_slice(data);
    msg.push(0x80);
    while (msg.len() + 8) % 64 != 0 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in msg.chunks_exact(64) {
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(64);
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

pub fn check_latest_release() -> Result<Option<ReleaseInfo>, String> {
    let resp = http_agent(12)
        .get(REPO_API_LATEST)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Gagal cek update dari GitHub: {e}"))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("Gagal membaca respons GitHub: {e}"))?;
    let info = parse_latest_release_json(&body)?;
    if is_newer_version(current_version(), &info.version) {
        Ok(Some(info))
    } else {
        Ok(None)
    }
}

pub fn download_and_verify_installer(
    cache_root: &Path,
    info: &ReleaseInfo,
) -> Result<PathBuf, String> {
    if !info.installer_url.starts_with(ALLOWED_DOWNLOAD_PREFIX)
        || !is_safe_asset_name(&info.installer_name)
    {
        return Err("URL atau nama installer tidak valid.".to_string());
    }

    let resp = http_agent(120)
        .get(&info.installer_url)
        .call()
        .map_err(|e| format!("Gagal mengunduh installer: {e}"))?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take(MAX_INSTALLER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Gagal membaca file installer: {e}"))?;
    let len = bytes.len() as u64;
    if len < MIN_INSTALLER_BYTES {
        return Err("File installer terlalu kecil atau rusak.".to_string());
    }
    if len > MAX_INSTALLER_BYTES {
        return Err("Ukuran file installer melebihi batas 50 MB.".to_string());
    }

    if let Some(sums_url) = &info.sha256sums_url {
        if !sums_url.starts_with(ALLOWED_DOWNLOAD_PREFIX) {
            return Err("URL SHA256SUMS.txt tidak valid.".to_string());
        }
        let sums_body = http_agent(15)
            .get(sums_url)
            .call()
            .map_err(|e| format!("Gagal mengunduh SHA256SUMS.txt: {e}"))?
            .into_string()
            .map_err(|e| format!("Gagal membaca SHA256SUMS.txt: {e}"))?;
        let expected = parse_sha256_for_file(&sums_body, &info.installer_name)
            .ok_or_else(|| format!("Checksum untuk {} tidak ada di SHA256SUMS.txt.", info.installer_name))?;
        let actual = sha256_hex(&bytes);
        if actual != expected {
            return Err("Verifikasi SHA-256 gagal: file unduhan tidak cocok.".to_string());
        }
    }

    let dest = cache_root.join("updates").join(&info.installer_name);
    atomic_write_file(&dest, &bytes)
        .map_err(|e| format!("Gagal menyimpan installer: {e}"))?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_semver_and_compare_versions() {
        assert_eq!(parse_semver("v0.1.0"), Some((0, 1, 0)));
        assert_eq!(parse_semver("1.2.3-beta.1"), Some((1, 2, 3)));
        assert_eq!(parse_semver("bad"), None);
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(is_newer_version("0.1.9", "0.2.0"));
        assert!(!is_newer_version("0.1.1", "v0.1.1"));
        assert!(!is_newer_version("0.2.0", "v0.1.9"));
    }

    #[test]
    fn parse_latest_release_json_validates_assets_and_url_allowlist() {
        let ok_json = r#"{
          "tag_name": "v0.1.2",
          "html_url": "https://github.com/akmalkhoi09/lily-land/releases/tag/v0.1.2",
          "assets": [
            {
              "name": "Lily-Land-Setup-v0.1.2.exe",
              "browser_download_url": "https://github.com/akmalkhoi09/lily-land/releases/download/v0.1.2/Lily-Land-Setup-v0.1.2.exe"
            },
            {
              "name": "SHA256SUMS.txt",
              "browser_download_url": "https://github.com/akmalkhoi09/lily-land/releases/download/v0.1.2/SHA256SUMS.txt"
            }
          ]
        }"#;
        let info = parse_latest_release_json(ok_json).expect("valid release JSON");
        assert_eq!(info.version, "0.1.2");
        assert_eq!(info.installer_name, "Lily-Land-Setup-v0.1.2.exe");
        assert!(info.sha256sums_url.is_some());

        let bad_url = ok_json.replace(ALLOWED_DOWNLOAD_PREFIX, "https://evil.example/");
        assert!(parse_latest_release_json(&bad_url).is_err());

        let traversal = ok_json.replace("Lily-Land-Setup-v0.1.2.exe", "Lily-Land-Setup-../x.exe");
        assert!(parse_latest_release_json(&traversal).is_err());
    }

    #[test]
    fn parse_sha256_for_file_extracts_matching_digest() {
        let sums = "\
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  other.zip\n\
ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef0123456789  Lily-Land-Setup-v0.1.2.exe\n";
        assert_eq!(
            parse_sha256_for_file(sums, "Lily-Land-Setup-v0.1.2.exe").as_deref(),
            Some("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789")
        );
        assert!(parse_sha256_for_file(sums, "missing.exe").is_none());
    }

    #[test]
    fn sha256_hex_matches_fips_test_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
