//! Raw deflate с параметрами платформы: level 6, windowBits -15, memLevel 9.
//! С ними zlib даёт те же байты, что платформа 8.3.27, поэтому пересжатие не меняет хеши.
use anyhow::{bail, Result};
use libz_sys as z;
use std::mem::{size_of, MaybeUninit};
use std::os::raw::{c_int, c_uint};

const CHUNK: usize = 1 << 30;

fn new_stream() -> z::z_stream {
    // zalloc/zfree — функции, их нулевое значение означает «аллокатор по умолчанию».
    let mut s = MaybeUninit::<z::z_stream>::zeroed();
    extern "C" fn alloc(_: *mut std::ffi::c_void, n: c_uint, size: c_uint) -> *mut std::ffi::c_void {
        unsafe { z_calloc(n as usize, size as usize) }
    }
    extern "C" fn free(_: *mut std::ffi::c_void, p: *mut std::ffi::c_void) {
        unsafe { z_free(p) }
    }
    extern "C" {
        #[link_name = "calloc"]
        fn z_calloc(n: usize, size: usize) -> *mut std::ffi::c_void;
        #[link_name = "free"]
        fn z_free(p: *mut std::ffi::c_void);
    }
    // SAFETY: поля-функции записываются до assume_init, остальным нулевое значение подходит.
    unsafe {
        let p = s.as_mut_ptr();
        std::ptr::addr_of_mut!((*p).zalloc).write(alloc);
        std::ptr::addr_of_mut!((*p).zfree).write(free);
        s.assume_init()
    }
}

type Step = unsafe extern "C" fn(z::z_streamp, c_int) -> c_int;

fn drive(s: &mut z::z_stream, data: &[u8], out: &mut Vec<u8>, step: Step, name: &str) -> Result<()> {
    let mut pos = 0usize;
    loop {
        let take = (data.len() - pos).min(CHUNK);
        let last = pos + take == data.len();
        if out.capacity() - out.len() < 1024 {
            out.reserve(out.capacity().max(4096));
        }
        let room = (out.capacity() - out.len()).min(CHUNK);
        s.next_in = data[pos..].as_ptr() as *mut _;
        s.avail_in = take as c_uint;
        s.next_out = out.spare_capacity_mut().as_mut_ptr() as *mut _;
        s.avail_out = room as c_uint;
        // SAFETY: указатели и длины описывают живые буферы data и out.
        let rc = unsafe { step(s, if last { z::Z_FINISH } else { z::Z_NO_FLUSH }) };
        let read = take - s.avail_in as usize;
        let wrote = room - s.avail_out as usize;
        pos += read;
        // SAFETY: zlib записал ровно wrote байт в свободную часть буфера.
        unsafe { out.set_len(out.len() + wrote) };
        match rc {
            z::Z_STREAM_END if pos == data.len() => return Ok(()),
            z::Z_STREAM_END => bail!("{name}: лишние данные после конца потока"),
            z::Z_OK | z::Z_BUF_ERROR if read > 0 || wrote > 0 => {}
            _ => bail!("{name}: ошибка zlib {rc}"),
        }
    }
}

pub fn deflate(data: &[u8]) -> Result<Vec<u8>> {
    let mut s = new_stream();
    // SAFETY: s инициализирован, версия и размер структуры берутся из той же библиотеки.
    let rc = unsafe {
        z::deflateInit2_(
            &mut s,
            6,
            z::Z_DEFLATED,
            -15,
            9,
            z::Z_DEFAULT_STRATEGY,
            z::zlibVersion(),
            size_of::<z::z_stream>() as c_int,
        )
    };
    if rc != z::Z_OK {
        bail!("deflateInit2: ошибка zlib {rc}");
    }
    let mut out = Vec::with_capacity(data.len() / 3 + 64);
    let r = drive(&mut s, data, &mut out, z::deflate, "deflate");
    unsafe { z::deflateEnd(&mut s) };
    r.map(|_| out)
}

pub fn inflate(data: &[u8]) -> Result<Vec<u8>> {
    let mut s = new_stream();
    // SAFETY: см. deflate.
    let rc = unsafe { z::inflateInit2_(&mut s, -15, z::zlibVersion(), size_of::<z::z_stream>() as c_int) };
    if rc != z::Z_OK {
        bail!("inflateInit2: ошибка zlib {rc}");
    }
    let mut out = Vec::with_capacity(data.len().saturating_mul(4).clamp(1024, 1 << 26));
    let r = drive(&mut s, data, &mut out, z::inflate, "inflate");
    unsafe { z::inflateEnd(&mut s) };
    r.map(|_| out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for n in [0usize, 1, 100, 5_000, 300_000] {
            let data: Vec<u8> = (0..n).map(|i| (i * i % 251) as u8).collect();
            assert_eq!(inflate(&deflate(&data).unwrap()).unwrap(), data);
        }
    }

    #[test]
    fn rejects_garbage_and_truncated() {
        assert!(inflate(b"\xff\xff\xff\x7f garbage").is_err());
        let c = deflate(&vec![7u8; 10_000]).unwrap();
        assert!(inflate(&c[..c.len() - 2]).is_err());
    }
}
