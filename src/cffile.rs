//! Файл .cf/.cfe целиком: необязательная 32-битная заглушка перед 64-битным контейнером и сжатые записи.
use crate::container::{self, Container, Entry, Width};
use crate::{deflate, scan};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rayon::prelude::*;
use sha1::{Digest, Sha1};
use sha2::Sha256;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

pub const BOM: &str = "\u{feff}";

pub struct CfFile<'a> {
    /// Байты перед основным контейнером (.cf с 64-битным хранилищем: заглушка для старых платформ).
    pub stub: Cow<'a, [u8]>,
    pub main: Container<'a>,
}

pub fn map(path: &Path) -> Result<memmap2::Mmap> {
    let f = File::open(path).with_context(|| format!("не открыть {}", path.display()))?;
    // SAFETY: файл только читается; изменение другим процессом во время работы не поддерживается.
    unsafe { memmap2::Mmap::map(&f) }.with_context(|| format!("не прочитать {}", path.display()))
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn sha256_file(path: &Path) -> Result<String> {
    Ok(hex(&Sha256::digest(&map(path)?[..])))
}

pub fn sha1_base64(b: &[u8]) -> String {
    STANDARD.encode(Sha1::digest(b))
}

impl<'a> CfFile<'a> {
    pub fn parse(buf: &'a [u8]) -> Result<Self> {
        let first = container::read(buf)?;
        let tail = &buf[first.end..];
        let (stub, main) = if Width::detect(tail) == Some(Width::W64) {
            (&buf[..first.end], container::read(tail).context("64-битный контейнер")?)
        } else {
            (&buf[..0], first)
        };
        let mut seen = HashSet::new();
        for e in &main.entries {
            ensure!(seen.insert(e.name.as_str()), "запись {} встречается дважды", e.name);
        }
        Ok(CfFile {
            stub: Cow::Borrowed(stub),
            main,
        })
    }

    pub fn index(&self) -> HashMap<&str, usize> {
        self.main.entries.iter().enumerate().map(|(i, e)| (e.name.as_str(), i)).collect()
    }

    pub fn entry(&self, name: &str) -> Option<&Entry<'a>> {
        self.main.entries.iter().find(|e| e.name == name)
    }

    pub fn text(&self, name: &str) -> Result<Option<String>> {
        self.entry(name)
            .map(|e| Ok(String::from_utf8(plain(&e.data)?.0.into_owned())?))
            .transpose()
    }

    /// Расширение хранит хеши записей в configinfo, конфигурация — версии записей в versions.
    pub fn is_extension(&self) -> bool {
        self.entry("configinfo").is_some()
    }

    /// Заменяет записи (уже сжатые данные) и обновляет служебные индексы.
    pub fn replace(&mut self, changes: HashMap<String, Vec<u8>>) -> Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let mut left = changes.len();
        let mut hashes = HashMap::new();
        for e in &mut self.main.entries {
            if let Some(d) = changes.get(&e.name) {
                hashes.insert(e.name.clone(), sha1_base64(d));
                e.data = Cow::Owned(d.clone());
                left -= 1;
            }
        }
        ensure!(left == 0, "в файле нет части заменяемых записей");
        let guid = || uuid::Uuid::new_v4().to_string();
        self.rewrite("configinfo", |name, _| hashes.get(name).cloned())?;
        self.rewrite("versions", |name, _| (name.is_empty() || hashes.contains_key(name)).then(guid))?;
        Ok(())
    }

    fn rewrite(&mut self, name: &str, f: impl FnMut(&str, &str) -> Option<String>) -> Result<()> {
        let Some(old) = self.text(name)? else { return Ok(()) };
        let new = scan::rewrite_pairs(&old, f);
        let e = self.main.entries.iter_mut().find(|e| e.name == name).unwrap();
        e.data = Cow::Owned(deflate::deflate(new.as_bytes())?);
        Ok(())
    }

    /// Сверяет SHA-1 записей с configinfo. None — индекса с хешами нет (.cf).
    pub fn check_hashes(&self) -> Result<Option<Vec<String>>> {
        let Some(info) = self.text("configinfo")? else { return Ok(None) };
        let index = self.index();
        let (mut bad, mut listed) = (Vec::new(), HashSet::new());
        scan::rewrite_pairs(&info, |name, hash| {
            listed.insert(name.to_string());
            match index.get(name) {
                None => bad.push(format!("{name}: есть в configinfo, нет в файле")),
                Some(&i) if sha1_base64(&self.main.entries[i].data) != hash => bad.push(format!("{name}: хеш не совпадает")),
                _ => {}
            }
            None
        });
        bad.extend(
            index
                .keys()
                .filter(|n| **n != "configinfo" && !listed.contains(**n))
                .map(|n| format!("{n}: нет в configinfo")),
        );
        Ok(Some(bad))
    }

    /// Все повреждения: записи, которые не распаковываются, и расхождения с configinfo.
    pub fn damage(&self) -> Result<Vec<String>> {
        let mut bad: Vec<String> = self
            .main
            .entries
            .par_iter()
            .filter_map(|e| plain(&e.data).err().map(|x| format!("{}: {x}", e.name)))
            .collect();
        bad.extend(self.check_hashes()?.unwrap_or_default());
        bad.sort();
        Ok(bad)
    }

    /// Отпечаток содержимого: не зависит от сжатия, порядка записей и служебных индексов.
    pub fn fingerprint(&self) -> Result<String> {
        let service = ["configinfo", "versions", "version", "deleted"];
        let entries: Vec<_> = self.main.entries.iter().filter(|e| !service.contains(&e.name.as_str())).collect();
        let mut hashes: Vec<(&str, [u8; 32])> = entries
            .par_iter()
            .map(|e| Ok((e.name.as_str(), Sha256::digest(&content(&e.data)?).into())))
            .collect::<Result<_>>()?;
        hashes.sort();
        let mut all = Sha256::new();
        for (name, hash) in hashes {
            all.update(name.as_bytes());
            all.update([0]);
            all.update(hash);
        }
        Ok(hex(&all.finalize()))
    }

    /// Пишет во временный файл рядом и переименовывает: прерванная запись не оставит испорченный результат.
    pub fn save(&self, out: &Path) -> Result<()> {
        let mut tmp = out.as_os_str().to_owned();
        tmp.push(format!(".{}.tmp", std::process::id()));
        let tmp = Path::new(&tmp);
        let write = || -> Result<()> {
            let mut w = BufWriter::with_capacity(1 << 20, File::create(tmp).with_context(|| format!("не создать {}", tmp.display()))?);
            w.write_all(&self.stub)?;
            container::write(&self.main, &mut w)?;
            w.flush()?;
            Ok(())
        };
        let r = write().and_then(|_| Ok(std::fs::rename(tmp, out)?));
        if r.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        r
    }
}

/// Содержимое записи для сравнения. Во вложенном контейнере платформа хранит даты, а хвосты страниц
/// заполняет случайным содержимым памяти, поэтому две сборки одних исходников побайтно не совпадают.
pub fn content(data: &[u8]) -> Result<Cow<'_, [u8]>> {
    let data = plain(data)?.0;
    if !container::is_container(&data) {
        return Ok(data);
    }
    let Ok(c) = container::read(&data) else { return Ok(data) };
    let mut out = Vec::with_capacity(data.len());
    for e in &c.entries {
        out.extend_from_slice(e.name.as_bytes());
        out.push(0);
        out.extend((e.data.len() as u64).to_le_bytes());
        out.extend_from_slice(&e.data);
    }
    Ok(Cow::Owned(out))
}

/// Распакованные данные записи и признак «была сжата».
pub fn plain<'b>(data: &'b [u8]) -> Result<(Cow<'b, [u8]>, bool)> {
    if data.is_empty() || container::is_container(data) || data.starts_with(BOM.as_bytes()) {
        return Ok((Cow::Borrowed(data), false));
    }
    match deflate::inflate(data) {
        Ok(v) => Ok((Cow::Owned(v), true)),
        Err(e) => bail!("запись не распаковывается: {e}"),
    }
}
