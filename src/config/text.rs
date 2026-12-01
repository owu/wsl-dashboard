// SPDX-FileCopyrightText: Copyright (c) 2026 owu <wqh@live.com>
// SPDX-License-Identifier: GPL-3.0-only

// Config file text reader.
//
// Files written by the app are always UTF-8 without BOM, but a user may edit them with an
// external tool that saves UTF-8 BOM, UTF-16 or the system ANSI code page. This helper decodes
// all of those and rewrites the file as UTF-8 (no BOM) once a conversion was needed, so the
// TOML parser never fails on byte-level encoding issues.

use std::fs;
use std::io;
use std::path::Path;
use tracing::{info, warn};

// Read a config file as text, converting non-UTF-8 encodings on the fly.
pub fn read_text(path: &Path) -> io::Result<String> {
    let bytes = fs::read(path)?;
    let (text, canonical) = decode(&bytes);
    if !canonical {
        match fs::write(path, text.as_bytes()) {
            Ok(_) => info!("Normalized config file encoding to UTF-8 (no BOM): {}", path.display()),
            Err(e) => warn!("Failed to rewrite config file as UTF-8 ({}): {}", path.display(), e),
        }
    }
    Ok(text)
}

// Decode raw bytes, returning the text and whether it was already canonical UTF-8 without BOM.
fn decode(bytes: &[u8]) -> (String, bool) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (String::from_utf8_lossy(rest).into_owned(), false);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return (decode_utf16(rest, true), false);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return (decode_utf16(rest, false), false);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_string(), true);
    }
    if looks_like_utf16_le(bytes) {
        return (decode_utf16(bytes, true), false);
    }
    (decode_ansi(bytes), false)
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes([pair[0], pair[1]])
            } else {
                u16::from_be_bytes([pair[0], pair[1]])
            }
        })
        .collect();
    String::from_utf16_lossy(&units)
}

// ASCII-only UTF-16LE text carries a NUL byte at most odd positions.
fn looks_like_utf16_le(bytes: &[u8]) -> bool {
    if bytes.len() < 4 || bytes.len() % 2 != 0 {
        return false;
    }
    let pairs = bytes.len() / 2;
    let odd_nuls = bytes.iter().skip(1).step_by(2).filter(|b| **b == 0).count();
    odd_nuls * 2 >= pairs
}

// Decode with the system ANSI code page (GBK on zh-CN systems).
#[cfg(target_os = "windows")]
fn decode_ansi(bytes: &[u8]) -> String {
    use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};

    if bytes.is_empty() {
        return String::new();
    }
    let flags = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    let len = unsafe { MultiByteToWideChar(CP_ACP, flags, bytes, None) };
    if len <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut buf = vec![0u16; len as usize];
    let written = unsafe { MultiByteToWideChar(CP_ACP, flags, bytes, Some(&mut buf)) };
    if written <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    String::from_utf16_lossy(&buf[..written as usize])
}

#[cfg(not(target_os = "windows"))]
fn decode_ansi(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::read_text;
    use std::fs;

    #[test]
    fn keeps_plain_utf8_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let original = "[settings]\nnote = \"English note\"\n";
        fs::write(&path, original).unwrap();

        assert_eq!(read_text(&path).unwrap(), original);
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
    }

    #[test]
    fn strips_utf8_bom_and_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("[settings]\n".as_bytes());
        fs::write(&path, &bytes).unwrap();

        assert_eq!(read_text(&path).unwrap(), "[settings]\n");
        assert_eq!(fs::read(&path).unwrap(), b"[settings]\n");
    }

    #[test]
    fn decodes_utf16le_with_bom_and_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let text = "[settings]\nnote = \"English note\"\n";
        let mut bytes = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&path, &bytes).unwrap();

        assert_eq!(read_text(&path).unwrap(), text);
        assert_eq!(fs::read(&path).unwrap(), text.as_bytes());
    }
}
