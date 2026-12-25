//! Shared SEH-safe GTA VI memory reading and signature verification helpers.
//!
//! All live memory reads route through ViceHook's `sys::memRead` with zero raw
//! pointer dereferences.

#[cfg(not(test))]
use vicehook::sys;

/// Read `buf.len()` bytes starting at `addr` using `read`.
/// Returns `false` if `addr == 0`, `buf` is empty, or the read fails.
pub fn mem_read_slice_with(
    addr: usize,
    buf: &mut [u8],
    read: impl FnOnce(usize, &mut [u8]) -> bool,
) -> bool {
    if addr == 0 || buf.is_empty() {
        return false;
    }
    read(addr, buf)
}

/// Read `buf.len()` bytes starting at `addr` using SEH-safe `sys::memRead`.
/// Returns `false` if `addr == 0`, `buf` is empty, or the read fails.
pub fn mem_read_slice(addr: usize, buf: &mut [u8]) -> bool {
    #[cfg(not(test))]
    {
        mem_read_slice_with(addr, buf, |a, b| unsafe {
            sys::memRead(a as *const core::ffi::c_void, b.as_mut_ptr().cast(), b.len()) != 0
        })
    }
    #[cfg(test)]
    {
        let _ = (addr, buf);
        false
    }
}

/// Read a fixed-size byte array starting at `addr`.
pub fn mem_read_bytes<const N: usize>(addr: usize) -> Option<[u8; N]> {
    let mut buf = [0u8; N];
    mem_read_slice(addr, &mut buf).then_some(buf)
}

/// Read a little-endian `u32` at `addr`.
pub fn mem_read_u32(addr: usize) -> Option<u32> {
    mem_read_bytes::<4>(addr).map(u32::from_le_bytes)
}

/// Read a little-endian `f32` at `addr`.
pub fn mem_read_f32(addr: usize) -> Option<f32> {
    mem_read_bytes::<4>(addr).map(f32::from_le_bytes)
}

/// Read a 64-bit little-endian pointer-sized value at `addr`.
pub fn mem_read_usize(addr: usize) -> Option<usize> {
    mem_read_bytes::<8>(addr).map(|b| u64::from_le_bytes(b) as usize)
}

/// Read four contiguous little-endian `f32` lanes (16 bytes) at `addr`.
pub fn mem_read_f32x4(addr: usize) -> Option<[f32; 4]> {
    let b = mem_read_bytes::<16>(addr)?;
    Some([
        f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        f32::from_le_bytes([b[8], b[9], b[10], b[11]]),
        f32::from_le_bytes([b[12], b[13], b[14], b[15]]),
    ])
}

/// Read a NUL-terminated printable ASCII C-string using `read`.
/// Falls back to byte-by-byte reads when a bulk read crosses an unmapped page boundary.
pub fn mem_read_cstr_ascii_with(
    addr: usize,
    max_len: usize,
    mut read: impl FnMut(usize, &mut [u8]) -> bool,
) -> Option<String> {
    if addr == 0 || max_len == 0 {
        return None;
    }
    let mut bulk = vec![0u8; max_len];
    let mut bytes = Vec::with_capacity(max_len.min(32));
    if mem_read_slice_with(addr, &mut bulk, |a, b| read(a, b)) {
        for b in bulk {
            if b == 0 {
                break;
            }
            bytes.push(b);
        }
    } else {
        for i in 0..max_len {
            let mut single = [0u8; 1];
            if !mem_read_slice_with(addr.checked_add(i)?, &mut single, |a, b| read(a, b)) {
                return None;
            }
            if single[0] == 0 {
                break;
            }
            bytes.push(single[0]);
        }
    }
    if bytes.is_empty() || !bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Read a NUL-terminated printable ASCII C-string of up to `max_len` bytes.
pub fn mem_read_cstr_ascii(addr: usize, max_len: usize) -> Option<String> {
    mem_read_cstr_ascii_with(addr, max_len, mem_read_slice)
}

/// Verify an exact byte signature at `base + rva` using `read`.
pub fn check_sig_with<const N: usize>(
    base: usize,
    rva: usize,
    expected: &[u8; N],
    read: impl FnOnce(usize, &mut [u8]) -> bool,
) -> bool {
    if base == 0 {
        return false;
    }
    let Some(addr) = base.checked_add(rva) else {
        return false;
    };
    let mut buf = [0u8; N];
    mem_read_slice_with(addr, &mut buf, read) && buf == *expected
}

/// Verify an exact byte signature at `base + rva`.
pub fn check_sig<const N: usize>(base: usize, rva: usize, expected: &[u8; N]) -> bool {
    check_sig_with(base, rva, expected, mem_read_slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_address_empty_and_overflow_guards() {
        let mut buf = [0u8; 4];
        let mut called = false;
        assert!(!mem_read_slice_with(0, &mut buf, |_, _| {
            called = true;
            true
        }));
        assert!(!mem_read_slice_with(0x1000, &mut [], |_, _| {
            called = true;
            true
        }));
        assert!(!called);
        assert!(mem_read_cstr_ascii_with(0, 32, |_, _| true).is_none());
        assert!(mem_read_cstr_ascii_with(0x1000, 0, |_, _| true).is_none());
        assert!(!check_sig_with(0, 0x100, &[0x90; 4], |_, _| true));
        assert!(!check_sig_with(usize::MAX, 16, &[0x90; 4], |_, _| true));
    }

    #[test]
    fn cstr_bulk_and_page_boundary_fallback() {
        let data = b"ROAD_TARMAC\0GARBAGE";
        let s = mem_read_cstr_ascii_with(0x1000, 16, |_addr, out| {
            let n = out.len().min(data.len());
            out[..n].copy_from_slice(&data[..n]);
            true
        });
        assert_eq!(s.as_deref(), Some("ROAD_TARMAC"));

        // Bulk read fails -> falls back to 1-byte reads.
        let s2 = mem_read_cstr_ascii_with(0x2000, 32, |addr, out| {
            if out.len() > 1 {
                return false;
            }
            let idx = addr - 0x2000;
            if idx < data.len() {
                out[0] = data[idx];
                true
            } else {
                false
            }
        });
        assert_eq!(s2.as_deref(), Some("ROAD_TARMAC"));

        // Non-ASCII byte rejected.
        let bad = [b'O', b'K', 0xFF, 0];
        let s3 = mem_read_cstr_ascii_with(0x3000, 4, |_addr, out| {
            out.copy_from_slice(&bad);
            true
        });
        assert!(s3.is_none());
    }

    #[test]
    fn check_sig_matches_exact_bytes() {
        let expected = [0x48, 0x8B, 0x05, 0x0E];
        assert!(check_sig_with(0x1000, 0x20, &expected, |addr, out| {
            assert_eq!(addr, 0x1020);
            out.copy_from_slice(&expected);
            true
        }));
        assert!(!check_sig_with(0x1000, 0x20, &expected, |_addr, out| {
            out.copy_from_slice(&[0x48, 0x8B, 0x05, 0x0F]);
            true
        }));
    }
}
