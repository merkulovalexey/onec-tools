//! Обновление конфигурации базы данных средствами платформы: проверка, копия, загрузка, применение, сверка.
//!
//! В таблицы базы утилита сама не пишет. Если обновление не прошло, она возвращает базу к прежней
//! конфигурации и проверяет это повторной выгрузкой.
use crate::cffile::{map, plain, sha256_file, CfFile};
use crate::compare::{compare, Changes};
use crate::meta::{object_id, Model};
use crate::platform::{Engine, Failure, Infobase, Mode, Target};
use crate::{config, dir, scan};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub struct Options {
    pub engine: Engine,
    pub program: PathBuf,
    pub connection: Vec<String>,
    pub password: Option<String>,
    pub timeout: Duration,
    pub restructure: bool,
    pub dry_run: bool,
}

/// Чем файл отличается от того, что сейчас в базе.
#[derive(Serialize, Deserialize, Clone)]
pub struct Report {
    pub name: String,
    pub extension: bool,
    pub sha256: String,
    pub old_version: Option<String>,
    pub new_version: Option<String>,
    /// Отпечаток конфигурации БД; None — расширения в базе нет.
    pub installed: Option<String>,
    pub changes: Vec<Change>,
    /// Отличия, которые могут изменить структуру БД.
    pub structural: Vec<String>,
    /// Объекты и реквизиты, данные которых пропадут.
    pub lost: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Change {
    pub change: char,
    pub path: String,
}

impl Report {
    pub fn same(&self) -> bool {
        self.installed.is_some() && self.changes.is_empty()
    }

    pub fn print(&self) {
        let v = |v: &Option<String>| v.clone().unwrap_or("не указана".into());
        if self.installed.is_none() {
            println!("+ новое расширение {}, версия {}", self.name, v(&self.new_version));
            return;
        }
        println!("{}: {} → {}", self.name, v(&self.old_version), v(&self.new_version));
        self.changes.iter().for_each(|c| println!("{} {}", c.change, c.path));
        println!("Отличий: {}", self.changes.len());
        if self.same() {
            println!("База уже обновлена");
        }
        if !self.structural.is_empty() {
            println!("Могут изменить структуру БД:");
            self.structural.iter().for_each(|s| println!("  {s}"));
        }
        if !self.lost.is_empty() {
            println!("ПРОПАДУТ ДАННЫЕ:");
            self.lost.iter().for_each(|s| println!("  {s}"));
        }
    }
}

fn compare_files(a: &Path, b: &Path) -> Result<Changes> {
    let (ab, bb) = (map(a)?, map(b)?);
    let mut c = compare(&CfFile::parse(&ab)?, &CfFile::parse(&bb)?, false)?;
    c.remove("deleted"); // платформа убирает эту запись при загрузке
    Ok(c)
}

/// Каталоги объектов, у которых нет таблиц в БД.
const NO_TABLES: &[&str] = &[
    "CommandGroups",
    "CommonCommands",
    "CommonForms",
    "CommonModules",
    "CommonPictures",
    "CommonTemplates",
    "DataProcessors",
    "EventSubscriptions",
    "FilterCriteria",
    "FunctionalOptions",
    "FunctionalOptionsParameters",
    "HTTPServices",
    "Interfaces",
    "Languages",
    "Reports",
    "Roles",
    "ScheduledJobs",
    "SessionParameters",
    "SettingsStorages",
    "StyleItems",
    "Styles",
    "Subsystems",
    "WebServices",
    "WSReferences",
    "XDTOPackages",
];

/// Отличия, которые могут изменить структуру БД. Точно это знает только платформа, поэтому
/// в сомнительных случаях отличие попадает в список.
fn structural(old: &CfFile, new: &CfFile, changes: &Changes) -> Result<Vec<String>> {
    // Свойства расширения таблиц не создают: их дают только объекты, а они перечислены отдельно.
    // У основной конфигурации от свойств (например, режима совместимости) зависит и структура БД.
    let harmless = new.is_extension() || same_but_version(old, new)?;
    let safe = |label: &str| {
        let mut parts = label.split('/');
        label.ends_with(".bsl")
            || (label == "Configuration" && harmless)
            || parts.next().is_some_and(|d| NO_TABLES.contains(&d))
            || parts.nth(1).is_some_and(|d| matches!(d, "Forms" | "Templates" | "Commands"))
    };
    Ok(changes.keys().filter(|l| !safe(l)).cloned().collect())
}

/// Свойства самой конфигурации отличаются только номером версии и списком объектов. Добавленные
/// и удалённые объекты в `changes` перечислены отдельно, там и видно, есть ли у них таблицы.
fn same_but_version(old: &CfFile, new: &CfFile) -> Result<bool> {
    let (was, now) = (old.index(), new.index());
    let read = |cf: &CfFile| -> Result<(Option<String>, Vec<String>)> {
        let m = Model::build(cf)?;
        let own = cf.main.entries.iter().filter(|e| m.label(&e.name) == "Configuration");
        let common = |id: &str| was.contains_key(id) == now.contains_key(id);
        let texts = own.map(|e| Ok(filter_lists(&String::from_utf8_lossy(&plain(&e.data)?.0), common)));
        let texts = texts.collect::<Result<_>>()?;
        Ok((m.config_version, texts))
    };
    let ((Some(v1), a), (Some(v2), b)) = (read(old)?, read(new)?) else {
        return Ok(false);
    };
    let (v1, v2) = (format!("\"{v1}\""), format!("\"{v2}\""));
    Ok(a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.replace(&v1, &v2) == *b))
}

/// Оставляет в списках объектов `{<класс>,<количество>,<объект>,…}` только те, для которых `keep` истинно.
fn filter_lists(s: &str, keep: impl Fn(&str) -> bool) -> String {
    let (mut out, mut copied) = (String::with_capacity(s.len()), 0);
    for p in scan::braces(s) {
        let Some(len) = s[p + 1..].find(['{', '}', '"']) else { break };
        let end = p + 1 + len;
        let mut items = s[p + 1..end].split(',').map(str::trim);
        let (Some(class), Some(count)) = (items.next(), items.next()) else {
            continue;
        };
        let ids: Vec<&str> = items.collect();
        let list = scan::is_guid(class) && count.parse() == Ok(ids.len()) && ids.iter().all(|i| scan::is_guid(i));
        if !list || !s[end..].starts_with('}') {
            continue;
        }
        let kept: Vec<&str> = ids.into_iter().filter(|i| keep(i)).collect();
        out.push_str(&s[copied..=p]);
        out.push_str(&[&[class], &kept[..]].concat().join(","));
        copied = end;
    }
    out.push_str(&s[copied..]);
    out
}

/// Удалённые объекты с таблицами и удалённые реквизиты изменённых объектов. Сужение типа реквизита
/// (например, строка стала короче) сюда не попадает: по внутреннему формату его надёжно не определить.
fn lost(old: &CfFile, new: &CfFile, changes: &Changes, structural: &[String]) -> Result<Vec<String>> {
    let model = Model::build(old)?;
    let index = new.index();
    let fields = |cf: &CfFile, i: usize| -> Result<Vec<(String, String)>> {
        let data = plain(&cf.main.entries[i].data)?.0;
        let s = String::from_utf8_lossy(&data);
        let named = scan::braces(&s).filter_map(|p| {
            let r = &s[p + 1..];
            let id = object_id(r)?;
            let (name, _) = scan::string_at(r.get(40..)?.strip_prefix("},")?.trim_start())?;
            Some((id.to_string(), name))
        });
        Ok(named.collect())
    };
    let mut out = Vec::new();
    for (i, e) in old.main.entries.iter().enumerate().filter(|(_, e)| scan::is_guid(&e.name)) {
        let label = model.label(&e.name);
        if !structural.contains(&label) {
            continue;
        }
        match (changes.get(&label), index.get(e.name.as_str())) {
            (Some(('-', _)), _) => out.push(label),
            (Some(('~', _)), Some(&j)) => {
                let left = fields(new, j)?;
                let gone = fields(old, i)?.into_iter().filter(|(id, _)| {
                    // Формы, макеты и команды описаны так же, но данных в БД у них нет.
                    !model.paths.contains_key(id) && !left.iter().any(|(l, _)| l == id)
                });
                out.extend(gone.map(|(_, name)| format!("{label}: {name}")));
            }
            _ => {}
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Возвращает базу к прежней конфигурации и проверяет, что в ней осталось.
fn rollback(target: &Target, before: Option<&Path>, dir: &Path) -> Result<()> {
    let Some(before) = before else {
        if target.installed()? {
            target.delete_extension()?;
        }
        ensure!(!target.installed()?, "расширение осталось в базе");
        return Ok(());
    };
    target.reset()?;
    for (db, file) in [(true, "rollback-db"), (false, "rollback-main")] {
        let now = dir.join(file).with_extension(target.suffix());
        target.save(db, &now)?;
        let left = compare_files(before, &now)?;
        ensure!(left.is_empty(), "после отката конфигурация отличается от копии: {}", now.display());
        fs::remove_file(now)?;
    }
    Ok(())
}

/// Сравнивает файл с базой, ничего в ней не меняя. Прежнюю конфигурацию БД оставляет в `dir`.
pub fn inspect(ib: &Infobase, file: &Path, dir: &Path) -> Result<(Report, Option<PathBuf>)> {
    let buf = map(file)?;
    let cf = CfFile::parse(&buf)?;
    let bad = cf.damage()?;
    ensure!(bad.is_empty(), "файл повреждён:\n{}", bad.join("\n"));
    let model = Model::build(&cf)?;
    ensure!(!model.config_name.is_empty(), "в файле нет конфигурации");
    let target = Target {
        ib,
        extension: cf.is_extension().then(|| model.config_name.clone()),
    };
    let mut report = Report {
        name: model.config_name.clone(),
        extension: cf.is_extension(),
        sha256: sha256_file(file)?,
        old_version: None,
        new_version: model.config_version.clone(),
        installed: None,
        changes: Vec::new(),
        structural: vec!["новое расширение".into()],
        lost: Vec::new(),
    };
    if !target.installed()? {
        return Ok((report, None));
    }
    let before = dir.join("before").with_extension(target.suffix());
    target
        .save(true, &before)
        .context("не выгрузить конфигурацию БД (если расширение загружено, но ни разу не применено, сначала удалите его)")?;
    let main = dir.join("main").with_extension(target.suffix());
    target.save(false, &main)?;
    ensure!(
        compare_files(&before, &main)?.is_empty(),
        "в базе есть непримененные изменения конфигурации, загрузка их затрёт. \
         Примените их или отмените в Конфигураторе. Они сохранены в {}",
        main.display()
    );
    fs::remove_file(main)?;
    let old = map(&before)?;
    let old = CfFile::parse(&old)?;
    let was = Model::build(&old)?;
    // Новая база содержит заготовку без объектов: её можно заменить любой конфигурацией.
    ensure!(
        old.main.entries.is_empty() || was.config_name == model.config_name,
        "в базе конфигурация «{}», а в файле «{}»",
        was.config_name,
        model.config_name
    );
    let changes = compare_files(&before, file)?;
    report.old_version = was.config_version;
    report.installed = Some(old.fingerprint()?);
    report.structural = structural(&old, &cf, &changes)?;
    report.lost = lost(&old, &cf, &changes, &report.structural)?;
    report.changes = changes.into_iter().map(|(path, (change, _))| Change { change, path }).collect();
    Ok((report, Some(before)))
}

/// Загружает файл и обновляет базу. Ошибка с кодом `UNKNOWN` значит, что откат не подтверждён.
pub fn install(ib: &Infobase, report: &Report, file: &Path, before: Option<&Path>, dir: &Path, mode: Mode) -> Result<()> {
    let target = Target {
        ib,
        extension: report.extension.then(|| report.name.clone()),
    };
    let Err(e) = update(&target, file, dir, mode) else {
        println!("{}: конфигурация БД обновлена и совпадает с файлом", report.name);
        return Ok(());
    };
    println!("Обновление не прошло, возвращаю прежнюю конфигурацию…");
    Err(match rollback(&target, before, dir) {
        Ok(()) => Failure {
            code: Failure::code_of(&e),
            error: e.context("обновление отменено, в базе прежняя конфигурация"),
        },
        Err(r) => Failure {
            code: Failure::UNKNOWN,
            error: anyhow!(
                "обновление не прошло: {e:#}\nОткат тоже не прошёл: {r:#}\n\
                 Проверьте базу, прежде чем пускать пользователей. Прежняя конфигурация, если она была, — в {}",
                dir.display()
            ),
        },
    }
    .into())
}

pub fn apply(file: &Path, backup: &Path, opt: Options) -> Result<()> {
    if !opt.dry_run {
        config::ensure_allowed(config::connection_name(&opt.connection).as_deref())?;
    }
    // У платформы свой рабочий каталог, поэтому все пути передаём полными.
    // fs::canonicalize не подходит: в Windows он возвращает `\\?\C:\…`, а платформа таких путей может не понять.
    let file = std::path::absolute(file).with_context(|| file.display().to_string())?;
    dir::prepare(backup)?;
    let dir = std::path::absolute(backup)?;
    let ib = Infobase {
        engine: opt.engine,
        program: opt.program,
        connection: opt.connection,
        password: opt.password,
        timeout: opt.timeout,
        logs: dir.clone(),
    };
    let (report, before) = inspect(&ib, &file, &dir)?;
    let before = before.as_deref();
    report.print();
    if opt.dry_run || report.same() {
        return discard(before);
    }
    if ib.engine == Engine::Designer && !opt.restructure && !report.structural.is_empty() {
        discard(before)?;
        bail!(Failure::consent(anyhow!(
            "Конфигуратор изменит структуру БД без вопросов. Проверьте список, сделайте копию базы \
             и повторите с --restructure. База не изменена"
        )));
    }
    let mode = if opt.restructure { Mode::Restructure } else { Mode::Plain };
    if let Err(e) = install(&ib, &report, &file, before, &dir, mode) {
        if Failure::code_of(&e) != Failure::UNKNOWN {
            discard(before)?;
        }
        if Failure::code_of(&e) == Failure::CONSENT {
            println!("Проверьте список, сделайте копию базы и повторите с --restructure");
        }
        return Err(e);
    }
    if let Some(b) = before {
        println!("Прежняя конфигурация: {}", b.display());
    }
    Ok(())
}

/// База не изменилась — копия не нужна, и каталог можно указать снова.
fn discard(before: Option<&Path>) -> Result<()> {
    Ok(before.map_or(Ok(()), fs::remove_file)?)
}

fn update(target: &Target, file: &Path, dir: &Path, mode: Mode) -> Result<()> {
    target.load(file)?;
    println!("{}", target.update(mode)?);
    let after = dir.join("after").with_extension(target.suffix());
    target.save(true, &after)?;
    let left = compare_files(file, &after)?;
    // Конфигуратор в этом случае сообщает об успехе, хотя базу не обновил.
    ensure!(
        left.is_empty() || mode != Mode::Dynamic,
        "платформа не смогла обновить базу динамически: нужно обновление с завершением сеансов"
    );
    ensure!(
        left.is_empty(),
        "после обновления конфигурация БД отличается от файла: {}",
        left.keys().cloned().collect::<Vec<_>>().join(", ")
    );
    fs::remove_file(after)?;
    Ok(())
}
