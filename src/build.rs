//! Сборка `.cf`/`.cfe` из XML и проверка синтаксиса через временную файловую базу.
use crate::cffile::{map, sha256_file, CfFile};
use crate::meta::Model;
use crate::platform::{Engine, Infobase, Target};
use crate::state::write_json;
use anyhow::{bail, ensure, Context, Result};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Serialize)]
pub struct Manifest {
    format: u32,
    file: String,
    sha256: String,
    kind: &'static str,
    name: String,
    version: Option<String>,
    commit: Option<String>,
    /// В рабочем каталоге были незакоммиченные правки: по коммиту сборку не повторить.
    dirty: Option<bool>,
    pipeline: Option<String>,
    platform: String,
    base: Option<Base>,
}

#[derive(Serialize)]
struct Base {
    name: String,
    version: Option<String>,
    sha256: Option<String>,
}

/// Временная база рядом с результатом: этот каталог заведомо виден платформе, даже если она в контейнере.
struct Temp {
    dir: PathBuf,
}

impl Temp {
    fn new(near: &Path) -> Result<Temp> {
        let dir = std::path::absolute(near)?.join(format!(".v8tool-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).with_context(|| format!("не создать {}", dir.display()))?;
        Ok(Temp { dir })
    }
    fn db(&self) -> String {
        self.dir.join("db").display().to_string()
    }
    fn ibcmd(&self, program: &Path, timeout: Duration) -> Infobase {
        Infobase {
            engine: Engine::Ibcmd,
            program: program.to_path_buf(),
            connection: vec![
                format!("--db-path={}", self.db()),
                format!("--data={}", self.dir.join("data").display()),
            ],
            password: None,
            timeout,
            logs: self.dir.clone(),
        }
    }
    /// Создаёт базу и загружает в неё базовую конфигурацию: файл `.cf` или каталог XML.
    fn create(&self, ib: &Infobase, base: Option<&Path>) -> Result<()> {
        ib.ok(&["infobase", "create"], &[])?;
        if let Some(b) = base {
            eprintln!("Базовая конфигурация: {}", b.display());
            let b = std::path::absolute(b)?;
            ensure!(b.exists(), "нет {}", b.display());
            let word = if b.is_dir() { "import" } else { "load" };
            ib.ok(&["config", word], &[b.display().to_string()])?;
        }
        Ok(())
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        if let Err(e) = fs::remove_dir_all(&self.dir) {
            eprintln!("Не удалить временный каталог {}: {e}", self.dir.display());
        }
    }
}

/// Текст первого элемента `<tag>` в Configuration.xml. Имена объектов XML-сущностей не содержат.
fn tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = xml.split_once(&format!("<{tag}>"))?;
    rest.split_once(&format!("</{tag}>")).map(|(v, _)| v)
}

fn git(src: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git").arg("-C").arg(src).args(args).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn build(src: &Path, base: Option<&Path>, out: &Path, ibcmd: &Path, timeout: Duration) -> Result<()> {
    let head = src.join("Configuration.xml");
    let xml = fs::read_to_string(&head).with_context(|| format!("не прочитать {}", head.display()))?;
    let name = tag(&xml, "Name").with_context(|| format!("в {} нет имени", head.display()))?;
    let extension = xml.contains("<ConfigurationExtensionPurpose>");
    let ext = if extension { "cfe" } else { "cf" };
    ensure!(
        out.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)),
        "в {} {}, имя результата должно оканчиваться на .{ext}",
        src.display(),
        if extension {
            "расширение"
        } else {
            "конфигурация"
        }
    );
    ensure!(extension || base.is_none(), "--base нужен только расширению");
    let out = std::path::absolute(out)?;
    let parent = out.parent().context("у результата нет каталога")?;
    let temp = Temp::new(parent)?;
    let ib = temp.ibcmd(ibcmd, timeout);
    temp.create(&ib, base)?;
    let target = Target {
        ib: &ib,
        extension: extension.then(|| name.to_string()),
    };
    println!("Сборка: {name}");
    target.import(&std::path::absolute(src)?)?;
    let made = temp.dir.join("out").with_extension(ext);
    target.save(false, &made)?;

    // Платформа сохраняет файл сама; читаем его своим разбором, чтобы не выпустить повреждённый или чужой.
    let (made_name, version) = {
        let buf = map(&made)?;
        let cf = CfFile::parse(&buf)?;
        let bad = cf.damage()?;
        ensure!(bad.is_empty(), "платформа собрала повреждённый файл:\n{}", bad.join("\n"));
        let m = Model::build(&cf)?;
        ensure!(cf.is_extension() == extension, "платформа собрала файл другого вида");
        (m.config_name, m.config_version)
    };
    ensure!(made_name == name, "в исходниках {name}, а в собранном файле {made_name}");
    let base = match base {
        Some(b) if b.is_file() => {
            let buf = map(b)?;
            let m = Model::build(&CfFile::parse(&buf)?)?;
            Some(Base {
                name: m.config_name,
                version: m.config_version,
                sha256: Some(sha256_file(b)?),
            })
        }
        Some(b) => {
            let xml = fs::read_to_string(b.join("Configuration.xml"))?;
            Some(Base {
                name: tag(&xml, "Name").unwrap_or_default().into(),
                version: tag(&xml, "Version").map(String::from),
                sha256: None,
            })
        }
        None => None,
    };
    let env = |n: &str| std::env::var(n).ok().filter(|v| !v.is_empty());
    let manifest = Manifest {
        format: 1,
        file: out.file_name().unwrap_or_default().to_string_lossy().into(),
        sha256: sha256_file(&made)?,
        kind: if extension { "extension" } else { "configuration" },
        name: made_name,
        version: version.clone(),
        commit: env("CI_COMMIT_SHA").or_else(|| git(src, &["rev-parse", "HEAD"])),
        dirty: git(src, &["status", "--porcelain", "--", "."]).map(|s| !s.is_empty()),
        pipeline: env("CI_PIPELINE_ID"),
        platform: ib.version()?,
        base,
    };
    fs::rename(&made, &out).with_context(|| out.display().to_string())?;
    let mut path = out.clone().into_os_string();
    path.push(".json");
    write_json(Path::new(&path), &manifest)?;
    println!("Готово: {}, версия {}", out.display(), version.unwrap_or("не указана".into()));
    Ok(())
}

#[derive(Serialize)]
pub struct Problem {
    /// Имя модуля, как его пишет платформа.
    pub module: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// Строка Конфигуратора: `{Расширение ОбщийМодуль.Имя.Модуль(48,1)}: Текст`.
fn problems(output: &str) -> Vec<Problem> {
    let parse = |l: &str| {
        let (at, message) = l.trim().strip_prefix('{')?.split_once(")}:")?;
        let (module, pos) = at.rsplit_once('(')?;
        let (line, column) = pos.split_once(',')?;
        Some(Problem {
            module: module.into(),
            line: line.parse().ok()?,
            column: column.parse().ok()?,
            message: message.trim().into(),
        })
    };
    output.lines().filter_map(parse).collect()
}

/// Проверяет синтаксис модулей. Ничего не собирает; нужна лицензия на Конфигуратор.
pub fn check(
    files: &[PathBuf],
    base: Option<&Path>,
    modes: &[String],
    ibcmd: &Path,
    designer: &Path,
    timeout: Duration,
) -> Result<Vec<Problem>> {
    let first = std::path::absolute(files.first().context("не указан файл")?)?;
    let temp = Temp::new(first.parent().context("у файла нет каталога")?)?;
    let ib = temp.ibcmd(ibcmd, timeout);
    temp.create(&ib, base)?;
    let mut extensions = 0;
    for f in files {
        let (name, extension) = {
            let buf = map(f)?;
            let cf = CfFile::parse(&buf)?;
            (Model::build(&cf)?.config_name, cf.is_extension())
        };
        ensure!(
            extension || (files.len() == 1 && base.is_none()),
            "конфигурацию проверяйте отдельно от расширений"
        );
        extensions += extension as usize;
        eprintln!("Проверяю: {name}");
        let target = Target {
            ib: &ib,
            extension: extension.then_some(name),
        };
        target.load(&std::path::absolute(f)?)?;
    }
    let designer = Infobase {
        engine: Engine::Designer,
        program: designer.to_path_buf(),
        connection: vec!["/F".into(), temp.db()],
        password: None,
        timeout,
        logs: temp.dir.clone(),
    };
    let (ok, output) = Target::check_modules(&designer, modes, extensions > 0)?;
    let found = problems(&output);
    if !ok && found.is_empty() {
        bail!("/CheckModules: {output}");
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    #[test]
    fn check_modules_output() {
        let p = super::problems("\u{feff}\n{Тест ОбщийМодуль.А.Модуль(48,1)}: Ожидается имя (Проверка: Сервер)\nВсего: 1\n");
        assert_eq!(p.len(), 1);
        assert_eq!((&*p[0].module, p[0].line, p[0].column), ("Тест ОбщийМодуль.А.Модуль", 48, 1));
        assert!(super::problems("Синтаксических ошибок не обнаружено!").is_empty());
    }

    #[test]
    fn configuration_xml() {
        let xml = "<Properties><Name>Тест</Name><Version/></Properties>";
        assert_eq!((super::tag(xml, "Name"), super::tag(xml, "Version")), (Some("Тест"), None));
    }
}
