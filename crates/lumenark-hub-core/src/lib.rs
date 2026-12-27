//! Domain types and pure logic for Lumenark Hub. No I/O in this crate
//! (M1 design §1); the one-way dependency direction ends here.

use sha2::{Digest, Sha256};

pub mod crockford;

/// Identity of a `device_keys` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyId(pub uuid::Uuid);

/// Identity of a user. M1 has exactly one user (the owner); collaborator
/// roles arrive with M4.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UserId(pub uuid::Uuid);

/// Signature algorithm identifiers. The identity spec requires the algorithm
/// to be fixed, documented, and versioned in the API; the version travels in
/// the `X-Lumenark-Alg` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Ed25519V1,
}

impl Algorithm {
    /// The header value identifying this algorithm.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ed25519V1 => "ed25519-v1",
        }
    }

    /// Parse an algorithm header value. Unknown values return `None` so the
    /// API can report the mismatch clearly (identity spec).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "ed25519-v1" => Some(Self::Ed25519V1),
            _ => None,
        }
    }
}

/// Lowercase hex encoding, kept dependency-free.
pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Decode hex (either case) into bytes; None on odd length or bad digits.
pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// SHA-256 of a request body as lowercase hex — the last line of the
/// canonical signing string (M1 design §4).
pub fn body_hash_hex(body: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(body);
    to_hex(&hasher.finalize())
}

/// SHA-256 of arbitrary data as raw bytes (for stored code hashes,
/// M1 design §6–§7).
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

/// The canonical string that clients sign and the Hub verifies
/// (M1 design §4): `alg\nMETHOD\nPATH\nTIMESTAMP\nNONCE\nBODY_SHA256_HEX`.
pub fn canonical_string(
    algorithm: Algorithm,
    method: &str,
    path: &str,
    timestamp: &str,
    nonce: &str,
    body: &[u8],
) -> String {
    format!(
        "{}\n{method}\n{path}\n{timestamp}\n{nonce}\n{}",
        algorithm.as_str(),
        body_hash_hex(body)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn algorithm_roundtrip() {
        assert_eq!(Algorithm::parse("ed25519-v1"), Some(Algorithm::Ed25519V1));
        assert_eq!(Algorithm::parse("rsa-v1"), None);
        assert_eq!(Algorithm::Ed25519V1.as_str(), "ed25519-v1");
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(to_hex(&[0x00, 0xab, 0xff]), "00abff");
    }

    #[test]
    fn body_hash_is_sha256() {
        // Well-known SHA-256 of the empty string.
        assert_eq!(
            body_hash_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn from_hex_roundtrip() {
        assert_eq!(from_hex("00abFF"), Some(vec![0x00, 0xab, 0xff]));
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex(&to_hex(&[1, 2, 3])), Some(vec![1, 2, 3]));
    }

    #[test]
    fn sha256_bytes_matches_hex() {
        assert_eq!(
            to_hex(&sha256_bytes(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn canonical_string_has_six_lines() {
        let s = canonical_string(
            Algorithm::Ed25519V1,
            "POST",
            "/api/v1/enroll",
            "1700000000",
            "ab12",
            b"",
        );
        let lines: Vec<&str> = s.split('\n').collect();
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[0], "ed25519-v1");
        assert_eq!(lines[1], "POST");
        assert_eq!(lines[2], "/api/v1/enroll");
        assert_eq!(lines[3], "1700000000");
        assert_eq!(lines[4], "ab12");
        assert_eq!(lines[5], body_hash_hex(b""));
    }
}

/// Sniff an image format from magic bytes (M2 design §3): JPEG starts with
/// `FF D8 FF`; WebP is `RIFF....WEBP`. Returns "jpeg", "webp", or None.
/// Pure logic; the API layer uses it to validate rendition uploads.
pub fn sniff_image_format(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some("jpeg");
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    None
}

#[cfg(test)]
mod sniff_tests {
    use super::sniff_image_format;

    #[test]
    fn sniffs_jpeg_and_webp_magic() {
        assert_eq!(sniff_image_format(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("jpeg"));
        let mut webp = b"RIFF".to_vec();
        webp.extend_from_slice(&[0, 0, 0, 0]);
        webp.extend_from_slice(b"WEBPpayload");
        assert_eq!(sniff_image_format(&webp), Some("webp"));
    }

    #[test]
    fn rejects_non_images_and_truncated_input() {
        assert_eq!(sniff_image_format(b"not an image"), None);
        assert_eq!(sniff_image_format(&[0xFF, 0xD8]), None);
        assert_eq!(sniff_image_format(b"RIFF"), None);
        assert_eq!(sniff_image_format(b""), None);
    }
}

/// Filter a photo's metadata JSON for gallery display (M2 design §5): only
/// keys listed in the share's `metadata_visibility.fields` array are kept,
/// and GPS/location keys are dropped unless the share allows location.
/// Pure logic; gallery handlers call it before rendering.
pub fn filter_metadata(
    metadata: &serde_json::Value,
    visibility: &serde_json::Value,
    allow_location: bool,
) -> serde_json::Value {
    let fields: Vec<&str> = visibility
        .get("fields")
        .and_then(|f| f.as_array())
        .map(|arr| arr.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    let Some(obj) = metadata.as_object() else {
        return serde_json::Value::Object(serde_json::Map::new());
    };
    let mut out = serde_json::Map::new();
    for (key, value) in obj {
        if !fields.contains(&key.as_str()) {
            continue;
        }
        if !allow_location && is_location_key(key) {
            continue;
        }
        out.insert(key.clone(), value.clone());
    }
    serde_json::Value::Object(out)
}

/// Whether a metadata key looks like GPS/location data.
fn is_location_key(key: &str) -> bool {
    let lower = key.to_lowercase();
    lower.contains("gps")
        || lower.contains("latitude")
        || lower.contains("longitude")
        || lower.contains("location")
}

#[cfg(test)]
mod filter_tests {
    use super::filter_metadata;
    use serde_json::json;

    #[test]
    fn only_listed_fields_are_kept() {
        let metadata = json!({"iso": 100, "copyright": "me", "secret": "x"});
        let visibility = json!({"fields": ["iso", "copyright"]});
        let filtered = filter_metadata(&metadata, &visibility, false);
        assert_eq!(filtered, json!({"iso": 100, "copyright": "me"}));
    }

    #[test]
    fn location_keys_are_dropped_unless_allowed() {
        let metadata = json!({"gps_latitude": 52.5, "iso": 100});
        let visibility = json!({"fields": ["gps_latitude", "iso"]});
        // Default: GPS stripped even when listed.
        assert_eq!(
            filter_metadata(&metadata, &visibility, false),
            json!({"iso": 100})
        );
        // Owner explicitly allowed location.
        assert_eq!(
            filter_metadata(&metadata, &visibility, true),
            json!({"gps_latitude": 52.5, "iso": 100})
        );
    }

    #[test]
    fn empty_visibility_and_non_objects_yield_empty() {
        let metadata = json!({"iso": 100});
        assert_eq!(filter_metadata(&metadata, &json!({}), false), json!({}));
        assert_eq!(
            filter_metadata(&json!("not-an-object"), &json!({"fields": ["iso"]}), false),
            json!({})
        );
    }
}

/// Fixed color-tag palette for guest contributions (M2 design §6).
pub const COLOR_TAG_PALETTE: [&str; 6] = ["red", "orange", "yellow", "green", "blue", "purple"];

/// Whether a color tag is in the fixed palette.
pub fn is_valid_color_tag(color: &str) -> bool {
    COLOR_TAG_PALETTE.contains(&color)
}

#[cfg(test)]
mod palette_tests {
    use super::{COLOR_TAG_PALETTE, is_valid_color_tag};

    #[test]
    fn palette_membership() {
        assert!(is_valid_color_tag("red"));
        assert!(is_valid_color_tag("purple"));
        assert!(!is_valid_color_tag("mauve"));
        assert!(!is_valid_color_tag(""));
        assert!(!is_valid_color_tag("RED"), "palette is lowercase-only");
        assert_eq!(COLOR_TAG_PALETTE.len(), 6);
    }
}
