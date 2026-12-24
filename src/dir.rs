//! Разборка на внутренние файлы и обратная сборка. Манифест хранит всё, чего нет в самих файлах.
use crate::cffile::{plain, CfFile};
use crate::container::{self, Container, Entry, Width};
use crate::deflate;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub const MANIFEST: &str = "_v8tool.json";
const STUB: &str = "_stub.bin";

#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    wide: bool,
    header: String,
    stub: bool,
    entries: Vec<Item>,
}

#[derive(Serialize, Deserialize)]
struct Item {
    name: String,
    header: String,
    packed: bool,
    /// SHA-1 распакованных данных: по нему pack видит изменённые записи.
    sha1: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nested: Option<Nested>,
}

#[derive(Serialize, Deserialize)]
struct Nested {
    header: String,
    entries: Vec<(String, String)>,
}

fn sha(b: &[u8]) -> String {
    STANDARD.encode(Sha1::digest(b))
}

/// Имена берутся из чужого файла: не дать им выйти за пределы каталога.
fn safe(name: &str) -> Result<&str> {
    let bad = name.is_empty() || name.starts_with('_') || name == "." || name == ".." || name.contains(['/', '\\', ':', '\0']);
    ensure!(!bad, "недопустимое имя записи {name:?}");
    Ok(name)
}

fn unique<'a>(names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut seen = HashSet::new();
    for n in names {
        ensure!(
            seen.insert(safe(n)?.to_lowercase()),
            "имена записей {n:?} совпадают без учёта регистра"
        );
    }
    Ok(())
}

/// Каталог должен быть пустым или не существовать.
pub fn prepare(out: &Path) -> Result<()> {
    if out.exists() && fs::read_dir(out)?.next().is_some() {
        bail!("каталог {} не пуст", out.display());
    }
    fs::create_dir_all(out).with_context(|| format!("не создать {}", out.display()))
}

pub fn unpack(cf: &CfFile, out: &Path) -> Result<usize> {
    unique(cf.main.entries.iter().map(|e| e.name.as_str()))?;
    prepare(out)?;
    let one = |e: &Entry| -> Result<Item> {
        let (data, packed) = plain(&e.data)?;
        let path = out.join(&e.name);
        let mut nested = None;
        // Раскрываем вложенный контейнер, только если он собирается обратно байт в байт.
        if let Ok(c) = container::read(&data) {
            if container::to_vec(&c)? == *data && unique(c.entries.iter().map(|e| e.name.as_str())).is_ok() {
                fs::create_dir(&path)?;
                for p in &c.entries {
                    fs::write(path.join(&p.name), &p.data)?;
                }
                let entries = c.entries.iter().map(|p| (p.name.clone(), STANDARD.encode(&p.header))).collect();
                nested = Some(Nested {
                    header: STANDARD.encode(&c.header),
                    entries,
                });
            }
        }
        if nested.is_none() {
            fs::write(&path, &data)?;
        }
        Ok(Item {
            name: e.name.clone(),
            header: STANDARD.encode(&e.header),
            packed,
            sha1: sha(&data),
            nested,
        })
    };
    let entries: Vec<Item> = cf
        .main
        .entries
        .par_iter()
        .map(|e| one(e).with_context(|| e.name.clone()))
        .collect::<Result<_>>()?;
    if !cf.stub.is_empty() {
        fs::write(out.join(STUB), &cf.stub)?;
    }
    let n = entries.len();
    let wide = cf.main.width == Width::W64;
    let m = Manifest {
        version: 1,
        wide,
        header: STANDARD.encode(&cf.main.header),
        stub: !cf.stub.is_empty(),
        entries,
    };
    fs::write(out.join(MANIFEST), serde_json::to_vec_pretty(&m)?)?;
    Ok(n)
}

/// Собирает файл; возвращает имена изменённых записей.
pub fn pack(src: &Path, out: &Path) -> Result<Vec<String>> {
    let raw = fs::read(src.join(MANIFEST)).with_context(|| format!("в {} нет {MANIFEST}", src.display()))?;
    let m: Manifest = serde_json::from_slice(&raw).context(MANIFEST)?;
    ensure!(m.version == 1, "неизвестная версия манифеста {}", m.version);
    unique(m.entries.iter().map(|e| e.name.as_str()))?;
    let one = |it: &Item| -> Result<(Entry<'static>, bool)> {
        let path = src.join(&it.name);
        let data = match &it.nested {
            None => fs::read(&path)?,
            Some(n) => {
                unique(n.entries.iter().map(|e| e.0.as_str()))?;
                let header = STANDARD.decode(&n.header)?;
                let part = |(name, header): &(String, String)| -> Result<Entry<'static>> {
                    let data = fs::read(path.join(name)).with_context(|| name.clone())?;
                    Ok(Entry {
                        name: name.clone(),
                        header: STANDARD.decode(header)?.into(),
                        data: data.into(),
                    })
                };
                let width = Width::detect(&[&header[..], &[0; 20]].concat()).context("заголовок вложенного контейнера")?;
                let entries = n.entries.iter().map(part).collect::<Result<_>>()?;
                container::to_vec(&Container {
                    width,
                    header,
                    entries,
                    end: 0,
                })?
            }
        };
        let changed = sha(&data) != it.sha1;
        let data = if it.packed { deflate::deflate(&data)? } else { data };
        Ok((
            Entry {
                name: it.name.clone(),
                header: STANDARD.decode(&it.header)?.into(),
                data: data.into(),
            },
            changed,
        ))
    };
    let done: Vec<_> = m
        .entries
        .par_iter()
        .map(|e| one(e).with_context(|| e.name.clone()))
        .collect::<Result<_>>()?;
    let changed: Vec<String> = done
        .iter()
        .filter(|(e, c)| *c && e.name != "configinfo" && e.name != "versions")
        .map(|(e, _)| e.name.clone())
        .collect();
    let known: HashSet<&str> = m
        .entries
        .iter()
        .map(|e| e.name.as_str())
        .chain([MANIFEST, STUB, ".DS_Store"])
        .collect();
    for f in fs::read_dir(src)? {
        let name = f?.file_name();
        ensure!(
            name.to_str().is_some_and(|n| known.contains(n)),
            "{name:?} нет в манифесте: добавление записей не поддерживается"
        );
    }
    let stub = if m.stub { fs::read(src.join(STUB))? } else { vec![] };
    let width = if m.wide { Width::W64 } else { Width::W32 };
    let entries: Vec<Entry> = done.into_iter().map(|(e, _)| e).collect();
    let map: HashMap<String, Vec<u8>> = changed
        .iter()
        .map(|n| (n.clone(), entries.iter().find(|e| e.name == *n).unwrap().data.to_vec()))
        .collect();
    let main = Container {
        width,
        header: STANDARD.decode(&m.header)?,
        entries,
        end: 0,
    };
    let mut cf = CfFile {
        stub: Cow::Owned(stub),
        main,
    };
    cf.replace(map)?;
    cf.save(out)?;
    Ok(changed)
}
