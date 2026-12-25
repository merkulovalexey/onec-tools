//! Контейнер 1С: заголовок, оглавление и документы, разбитые на блоки. 32- и 64-битный варианты.
use anyhow::{bail, ensure, Context, Result};
use std::borrow::Cow;
use std::io::Write;

const PAGE: u64 = 0x200;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Width {
    W32,
    W64,
}

impl Width {
    pub fn end(self) -> u64 {
        match self {
            Width::W32 => 0x7fff_ffff,
            Width::W64 => u64::MAX,
        }
    }
    fn digits(self) -> usize {
        match self {
            Width::W32 => 8,
            Width::W64 => 16,
        }
    }
    /// Заголовок блока: CRLF, три hex-числа с пробелом после каждого, CRLF.
    fn block_header(self) -> usize {
        4 + 3 * (self.digits() + 1)
    }
    pub fn file_header(self) -> usize {
        match self {
            Width::W32 => 16,
            Width::W64 => 20,
        }
    }
    fn addr(self) -> usize {
        self.digits() / 2
    }
    fn read(self, b: &[u8]) -> u64 {
        match self {
            Width::W32 => u32::from_le_bytes(b[..4].try_into().unwrap()) as u64,
            Width::W64 => u64::from_le_bytes(b[..8].try_into().unwrap()),
        }
    }
    fn push(self, out: &mut Vec<u8>, v: u64) {
        match self {
            Width::W32 => out.extend((v as u32).to_le_bytes()),
            Width::W64 => out.extend(v.to_le_bytes()),
        }
    }
    pub fn detect(b: &[u8]) -> Option<Width> {
        if b.len() >= 20 && b[..8] == [0xff; 8] {
            Some(Width::W64)
        } else if b.len() >= 16 && b[..4] == [0xff, 0xff, 0xff, 0x7f] {
            Some(Width::W32)
        } else {
            None
        }
    }
}

#[derive(Clone, Debug)]
pub struct Entry<'a> {
    pub name: String,
    /// Заголовок записи как есть: две даты, резерв, имя в UTF-16LE.
    pub header: Cow<'a, [u8]>,
    pub data: Cow<'a, [u8]>,
}

#[derive(Clone, Debug)]
pub struct Container<'a> {
    pub width: Width,
    pub header: Vec<u8>,
    pub entries: Vec<Entry<'a>>,
    /// Смещение сразу за последним блоком: за ним в .cf лежит 64-битный контейнер.
    pub end: usize,
}

struct Reader<'a> {
    buf: &'a [u8],
    w: Width,
    end: usize,
}

impl<'a> Reader<'a> {
    fn block(&mut self, addr: u64) -> Result<(u64, &'a [u8], u64)> {
        let hl = self.w.block_header();
        let start = usize::try_from(addr)?;
        let body = start
            .checked_add(hl)
            .filter(|e| *e <= self.buf.len())
            .with_context(|| format!("блок {addr:#x} за концом файла"))?;
        let h = &self.buf[start..body];
        let d = self.w.digits();
        ensure!(
            h.starts_with(b"\r\n") && h.ends_with(b" \r\n"),
            "нет заголовка блока по адресу {addr:#x}"
        );
        let num = |i: usize| -> Result<u64> {
            let at = 2 + i * (d + 1);
            let s = std::str::from_utf8(&h[at..at + d])?;
            u64::from_str_radix(s, 16).with_context(|| format!("заголовок блока {addr:#x}"))
        };
        let (doc, size, next) = (num(0)?, num(1)?, num(2)?);
        let stop = body.checked_add(usize::try_from(size)?).filter(|e| *e <= self.buf.len());
        let stop = stop.with_context(|| format!("блок {addr:#x} длиной {size} обрезан"))?;
        self.end = self.end.max(stop);
        Ok((doc, &self.buf[body..stop], next))
    }

    fn document(&mut self, addr: u64) -> Result<Cow<'a, [u8]>> {
        let (doc, body, mut next) = self.block(addr)?;
        let len = usize::try_from(doc)?;
        if len <= body.len() {
            return Ok(Cow::Borrowed(&body[..len]));
        }
        ensure!(len <= self.buf.len(), "документ {addr:#x}: длина {len} больше файла");
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(body);
        while out.len() < len {
            ensure!(next != self.w.end(), "документ {addr:#x} обрывается: {} из {len} байт", out.len());
            let (_, body, n) = self.block(next)?;
            // Пустой блок в цепочке — признак порчи; иначе цикл из ссылок не закончился бы.
            ensure!(!body.is_empty(), "документ {addr:#x}: пустой блок в цепочке");
            out.extend_from_slice(&body[..body.len().min(len - out.len())]);
            next = n;
        }
        Ok(Cow::Owned(out))
    }
}

pub fn entry_name(header: &[u8]) -> Result<String> {
    ensure!(header.len() >= 20, "короткий заголовок записи");
    let units: Vec<u16> = header[20..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|c| *c != 0)
        .collect();
    Ok(String::from_utf16(&units)?)
}

pub fn is_container(b: &[u8]) -> bool {
    Width::detect(b).is_some()
}

pub fn read(buf: &[u8]) -> Result<Container<'_>> {
    let Some(w) = Width::detect(buf) else {
        bail!("не контейнер 1С: нет сигнатуры")
    };
    let mut r = Reader {
        buf,
        w,
        end: w.file_header(),
    };
    if w == Width::W64 && buf.len() == w.file_header() {
        // Конфигурация БД, которую ещё ни разу не обновляли: платформа пишет один заголовок.
        return Ok(Container {
            width: w,
            header: buf.to_vec(),
            entries: Vec::new(),
            end: r.end,
        });
    }
    let toc = r.document(w.file_header() as u64).context("оглавление")?;
    let a = w.addr();
    let mut entries = Vec::with_capacity(toc.len() / (3 * a));
    for rec in toc.chunks_exact(3 * a) {
        let (haddr, daddr) = (w.read(rec), w.read(&rec[a..]));
        if haddr == w.end() || haddr == 0 {
            continue; // свободная строка оглавления
        }
        let header = r.document(haddr)?;
        let name = entry_name(&header)?;
        let data = if daddr == w.end() {
            Cow::Borrowed(&[][..])
        } else {
            r.document(daddr).with_context(|| name.clone())?
        };
        entries.push(Entry { name, header, data });
    }
    Ok(Container {
        width: w,
        header: buf[..w.file_header()].to_vec(),
        entries,
        end: r.end,
    })
}

fn block_head(w: Width, doc: u64, size: u64) -> String {
    let end = w.end();
    match w {
        Width::W32 => format!("\r\n{doc:08x} {size:08x} {end:08x} \r\n"),
        Width::W64 => format!("\r\n{doc:016x} {size:016x} {end:016x} \r\n"),
    }
}

/// Пишет каждый документ одним блоком. Короткие данные дополняются нулями до страницы.
pub fn write(c: &Container, out: &mut impl Write) -> Result<()> {
    let w = c.width;
    let hl = w.block_header() as u64;
    let toc_len = (c.entries.len() * 3 * w.addr()) as u64;
    let toc_size = toc_len.max(PAGE);
    let mut at = w.file_header() as u64 + hl + toc_size;
    let mut toc = Vec::with_capacity(toc_size as usize);
    for e in &c.entries {
        let data_at = at + hl + e.header.len() as u64;
        w.push(&mut toc, at);
        w.push(&mut toc, data_at);
        w.push(&mut toc, w.end());
        at = data_at + hl + (e.data.len() as u64).max(PAGE);
    }
    ensure!(
        w == Width::W64 || at < w.end(),
        "контейнер больше 2 ГБ не помещается в 32-битный формат"
    );
    toc.resize(toc_size as usize, 0);
    out.write_all(&c.header)?;
    out.write_all(block_head(w, toc_len, toc_size).as_bytes())?;
    out.write_all(&toc)?;
    let zeros = [0u8; PAGE as usize];
    for e in &c.entries {
        let (hs, ds) = (e.header.len() as u64, e.data.len() as u64);
        out.write_all(block_head(w, hs, hs).as_bytes())?;
        out.write_all(&e.header)?;
        out.write_all(block_head(w, ds, ds.max(PAGE)).as_bytes())?;
        out.write_all(&e.data)?;
        out.write_all(&zeros[..PAGE.saturating_sub(ds) as usize])?;
    }
    Ok(())
}

pub fn to_vec(c: &Container) -> Result<Vec<u8>> {
    let mut v = Vec::new();
    write(c, &mut v)?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(width: Width) -> Container<'static> {
        let mut header = vec![0xff; if width == Width::W64 { 8 } else { 3 }];
        if width == Width::W32 {
            header.push(0x7f);
        }
        header.resize(width.file_header(), 0);
        let entry = |name: &str, data: Vec<u8>| {
            let mut h = vec![1u8; 20];
            h.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            h.extend([0; 4]);
            Entry {
                name: name.into(),
                header: h.into(),
                data: data.into(),
            }
        };
        let entries = vec![entry("пусто", vec![]), entry("a", vec![1, 2, 3]), entry("big", vec![9; 70_000])];
        Container {
            width,
            header,
            entries,
            end: 0,
        }
    }

    #[test]
    fn round_trip_both_widths() {
        for w in [Width::W32, Width::W64] {
            let bytes = to_vec(&sample(w)).unwrap();
            let back = read(&bytes).unwrap();
            assert_eq!(back.end, bytes.len());
            for (a, b) in sample(w).entries.iter().zip(&back.entries) {
                assert_eq!((&a.name, &a.header, &a.data), (&b.name, &b.header, &b.data));
            }
        }
    }

    #[test]
    fn header_only_container_is_empty() {
        let mut b = vec![0xff; 8];
        b.extend([0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        let c = read(&b).unwrap();
        assert!(c.entries.is_empty() && c.end == b.len());
    }

    #[test]
    fn document_split_into_blocks() {
        let mut b = vec![0xff, 0xff, 0xff, 0x7f, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let mut h = vec![0u8; 20];
        h.extend(b"x\0\0\0");
        let first = 16 + 31 + 12;
        let hdr_at = first as u32;
        let d1 = hdr_at + 31 + h.len() as u32;
        let d2 = d1 + 31 + 4;
        b.extend(b"\r\n0000000c 0000000c 7fffffff \r\n");
        for v in [hdr_at, d1, 0x7fff_ffff] {
            b.extend(v.to_le_bytes());
        }
        b.extend(format!("\r\n{0:08x} {0:08x} 7fffffff \r\n", h.len()).bytes());
        b.extend(&h);
        b.extend(format!("\r\n00000006 00000004 {d2:08x} \r\nabcd").bytes());
        b.extend(b"\r\n00000000 00000004 7fffffff \r\nefZZ");
        assert_eq!(&*read(&b).unwrap().entries[0].data, b"abcdef");
    }

    #[test]
    fn damaged_input_is_error_not_panic() {
        let bytes = to_vec(&sample(Width::W32)).unwrap();
        for cut in [0, 3, 15, 16, 40, 47, 600, bytes.len() - 1] {
            assert!(read(&bytes[..cut]).is_err(), "обрезка до {cut}");
        }
        for i in 0..700 {
            let mut b = bytes.clone();
            b[i] ^= 0x55;
            let _ = read(&b);
        }
    }
}
