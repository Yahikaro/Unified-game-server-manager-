//! Server output to text. Java servers print UTF-8; native Windows servers
//! (Terraria, .NET tools) print in the console's OEM code page (CP866 on a
//! Russian system). Valid UTF-8 is taken as is, anything else is converted
//! from the OEM code page on Windows, and lossily elsewhere.

pub fn line(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => legacy(bytes),
    }
}

#[cfg(windows)]
fn legacy(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{CP_OEMCP, MultiByteToWideChar};
    if bytes.is_empty() || bytes.len() > i32::MAX as usize {
        return String::new();
    }
    unsafe {
        let len = MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), bytes.len() as i32, std::ptr::null_mut(), 0);
        if len <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; len as usize];
        let n = MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), bytes.len() as i32, wide.as_mut_ptr(), len);
        String::from_utf16_lossy(&wide[..n.max(0) as usize])
    }
}

#[cfg(not(windows))]
fn legacy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_passes_through() {
        assert_eq!(line("Привет, мир\n".as_bytes()), "Привет, мир\n");
    }

    #[test]
    fn invalid_bytes_never_fail() {
        assert!(!line(&[0xff, 0xfe, b'a']).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn oem_text_becomes_text() {
        // Whatever the OEM page is, plain ASCII survives and the result has no replacement characters for it.
        assert_eq!(line(b"abc\x80"), "abc\u{c7}".replace('\u{c7}', &legacy(b"\x80")));
    }
}
