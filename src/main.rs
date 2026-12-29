use anyhow::{bail, ensure, Context, Result};
use clap::{Args, Parser, Subcommand};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;
use v8tool::cffile::{map, CfFile, BOM};
use v8tool::compare::compare;
use v8tool::config::Config;
use v8tool::meta::{with_text, Model, Module, ORPHANS};
use v8tool::platform::{Engine, Failure};
use v8tool::rac::{bases, TempRas};
use v8tool::{apply, build, container::Width, deploy, dir};

/// Разборка, сравнение и пересборка .cf/.cfe без платформы 1С.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Сведения о файле: вид, имя, версия, число записей и модулей
    Info {
        file: PathBuf,
        /// Только вид, имя и версия
        #[arg(long)]
        json: bool,
    },
    /// Проверить целостность: структура, распаковка всех записей, хеши configinfo
    Verify { file: PathBuf },
    /// Выгрузить модули .bsl в каталоги, как в XML-выгрузке платформы
    Modules { file: PathBuf, out: PathBuf },
    /// Сравнить два файла. Код выхода 1, если есть отличия
    Diff {
        old: PathBuf,
        new: PathBuf,
        /// Показать построчные отличия модулей
        #[arg(short, long)]
        text: bool,
    },
    /// Заменить модули в готовом файле текстами из каталога исходников
    Patch {
        file: PathBuf,
        /// Каталог XML-исходников или результат `modules`
        #[arg(long)]
        from: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Только показать, что изменится
        #[arg(long)]
        dry_run: bool,
    },
    /// Разобрать на внутренние файлы
    Unpack { file: PathBuf, out: PathBuf },
    /// Собрать из каталога, полученного `unpack`
    Pack { dir: PathBuf, out: PathBuf },
    /// Загрузить файл в информационную базу и обновить конфигурацию БД (нужна платформа 1С)
    Apply {
        file: PathBuf,
        /// Новый или пустой каталог для копии прежней конфигурации БД
        #[arg(long)]
        backup: PathBuf,
        /// Путь к ibcmd
        #[arg(long, default_value = "ibcmd")]
        ibcmd: PathBuf,
        /// Работать через Конфигуратор: путь к 1cv8. Нужен для серверных баз
        #[arg(long, conflicts_with = "ibcmd")]
        designer: Option<PathBuf>,
        /// Предел в минутах для одного вызова платформы, кроме самого обновления БД
        #[arg(long, default_value_t = 30)]
        timeout: u64,
        /// Разрешить изменение структуры БД. Данные удалённых объектов и реквизитов пропадут
        #[arg(long)]
        restructure: bool,
        /// Только показать отличия от базы, ничего в ней не меняя
        #[arg(long)]
        dry_run: bool,
        /// Подключение. ibcmd: --db-path=… --user=…; Конфигуратор: /S сервер\база /N имя. Пароль — в V8TOOL_PASSWORD
        #[arg(last = true, required = true)]
        connection: Vec<String>,
    },
    /// Собрать .cf/.cfe из XML-исходников (нужна платформа 1С, лицензия не нужна)
    Build {
        /// Каталог с Configuration.xml
        #[arg(long)]
        src: PathBuf,
        /// Конфигурация, которую дополняет расширение: .cf или каталог XML
        #[arg(long)]
        base: Option<PathBuf>,
        #[arg(long)]
        out: PathBuf,
        #[command(flatten)]
        tools: Tools,
    },
    /// Проверить синтаксис модулей Конфигуратором (нужна лицензия). Код выхода 1, если есть ошибки
    Check {
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Конфигурация, которую дополняют расширения: .cf или каталог XML
        #[arg(long)]
        base: Option<PathBuf>,
        /// Режимы /CheckModules через запятую
        #[arg(long, value_delimiter = ',', default_value = "ThinClient,Server")]
        modes: Vec<String>,
        /// Путь к 1cv8
        #[arg(long, env = "V8TOOL_DESIGNER")]
        designer: PathBuf,
        #[command(flatten)]
        tools: Tools,
        #[arg(long)]
        json: bool,
    },
    /// Показать, что изменится в базе. Коды: 0 — ничего, 3 — есть отличия, 4 — нужно согласие
    Plan {
        #[command(flatten)]
        at: At,
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// Записать план в файл
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        json: bool,
    },
    /// Обновить базу по настройкам в процессе, который переживает задание CI
    Deploy {
        #[command(flatten)]
        at: At,
        #[arg(required = true)]
        files: Vec<PathBuf>,
        /// План от `plan`. Если база с тех пор изменилась, обновления не будет
        #[arg(long)]
        plan: Option<PathBuf>,
        /// Согласиться на изменение структуры БД, показанное в плане
        #[arg(long, requires = "plan")]
        approve_restructure: bool,
        /// Не делать копию базы, даже если меняется структура БД
        #[arg(long)]
        no_backup: bool,
        /// Обновить динамически, не завершая сеансы. Только если структура БД не меняется
        #[arg(long, conflicts_with = "approve_restructure")]
        dynamic: bool,
    },
    /// Показать идущее или последнее обновление базы. Код 5 — нужна проверка базы
    Status {
        #[command(flatten)]
        at: At,
        #[arg(long)]
        json: bool,
        /// Дождаться конца идущего обновления, показывая его журнал, и вернуть его код
        #[arg(long, conflicts_with_all = ["json", "resolved"])]
        follow: bool,
        /// База проверена: вернуть запреты сеансов и разрешить новые обновления
        #[arg(long)]
        resolved: bool,
    },
    /// Проверить файл настроек и показать его в JSON
    Config {
        #[arg(long, default_value = "v8tool.yml")]
        config: PathBuf,
    },
    /// Перечислить базы кластера серверов 1С. Пароль администратора кластера — в V8TOOL_CLUSTER_PASSWORD
    Bases {
        /// Путь к rac; ras ищется рядом с ним
        #[arg(long, env = "V8TOOL_RAC")]
        rac: PathBuf,
        /// Агент сервера 1С: ras для него запускается на время команды
        #[arg(long, default_value = "localhost:1540")]
        agent: String,
        /// Уже работающий ras вместо временного
        #[arg(long, conflicts_with = "agent")]
        ras: Option<String>,
        #[arg(long)]
        cluster_user: Option<String>,
        #[arg(long)]
        json: bool,
    },
    #[command(name = "__launch", hide = true)]
    Launch { slot: PathBuf, id: String },
    #[command(name = "__worker", hide = true)]
    Worker { slot: PathBuf, id: String },
}

/// Платформа для `build` и `check`.
#[derive(Args)]
struct Tools {
    /// Путь к ibcmd
    #[arg(long, env = "V8TOOL_IBCMD", default_value = "ibcmd")]
    ibcmd: PathBuf,
    /// Предел в минутах для одного вызова платформы
    #[arg(long, default_value_t = 30)]
    timeout: u64,
}

/// База из файла настроек.
#[derive(Args)]
struct At {
    #[arg(long, default_value = "v8tool.yml")]
    config: PathBuf,
    /// Имя базы в настройках
    #[arg(long)]
    target: String,
}

fn main() -> ExitCode {
    // Rust игнорирует SIGPIPE, и `v8tool … | head` падал бы с паникой; возвращаем обычное поведение.
    #[cfg(unix)]
    {
        extern "C" {
            fn signal(sig: i32, handler: usize) -> usize;
        }
        // SAFETY: SIGPIPE = 13, SIG_DFL = 0 на Linux и macOS; потоков ещё нет.
        unsafe { signal(13, 0) };
    }
    match run(Cli::parse().cmd) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            eprintln!("Ошибка: {e:#}");
            ExitCode::from(Failure::code_of(&e))
        }
    }
}

/// Код выхода: 0 — всё в порядке, 1 — есть отличия или ошибки в файле, остальные — у `plan` и `deploy`.
fn run(cmd: Cmd) -> Result<u8> {
    let ok = match cmd {
        Cmd::Info { file, json } => info(&file, json)?,
        Cmd::Verify { file } => verify(&file)?,
        Cmd::Modules { file, out } => modules(&file, &out)?,
        Cmd::Diff { old, new, text } => diff(&old, &new, text)?,
        Cmd::Patch { file, from, out, dry_run } => patch(&file, &from, &out, dry_run)?,
        Cmd::Unpack { file, out } => {
            let buf = map(&file)?;
            println!("Записей: {}", dir::unpack(&CfFile::parse(&buf)?, &out)?);
            true
        }
        Cmd::Pack { dir, out } => {
            let changed = dir::pack(&dir, &out)?;
            println!("Изменено записей: {}", changed.len());
            changed.iter().for_each(|n| println!("  {n}"));
            true
        }
        Cmd::Apply {
            file,
            backup,
            ibcmd,
            designer,
            timeout,
            restructure,
            dry_run,
            connection,
        } => {
            let (engine, program) = designer.map_or((Engine::Ibcmd, ibcmd), |d| (Engine::Designer, d));
            let opt = apply::Options {
                engine,
                program,
                connection,
                password: std::env::var("V8TOOL_PASSWORD").ok().filter(|p| !p.is_empty()),
                timeout: Duration::from_secs(timeout * 60),
                restructure,
                dry_run,
            };
            apply::apply(&file, &backup, opt)?;
            true
        }
        Cmd::Build { src, base, out, tools } => {
            build::build(&src, base.as_deref(), &out, &tools.ibcmd, Duration::from_secs(tools.timeout * 60))?;
            true
        }
        Cmd::Check {
            files,
            base,
            modes,
            designer,
            tools,
            json,
        } => {
            let modes: Vec<_> = modes.iter().map(|m| format!("-{}", m.trim_start_matches('-'))).collect();
            let limit = Duration::from_secs(tools.timeout * 60);
            let found = build::check(&files, base.as_deref(), &modes, &tools.ibcmd, &designer, limit)?;
            if json {
                println!("{}", serde_json::json!({ "format": 1, "problems": found }));
            } else {
                for p in &found {
                    println!("{}({},{}): {}", p.module, p.line, p.column, p.message);
                }
                println!("Ошибок: {}", found.len());
            }
            found.is_empty()
        }
        Cmd::Plan { at, files, out, json } => return deploy::plan(&at.config, &at.target, &files, out.as_deref(), json),
        Cmd::Deploy {
            at,
            files,
            plan,
            approve_restructure,
            no_backup,
            dynamic,
        } => {
            return deploy::deploy(deploy::Request {
                config: &at.config,
                target: &at.target,
                files: &files,
                plan: plan.as_deref(),
                approve: approve_restructure,
                no_backup,
                dynamic,
            })
        }
        Cmd::Status { at, follow: true, .. } => return deploy::join(&at.config, &at.target),
        Cmd::Status { at, json, resolved, .. } => return deploy::status(&at.config, &at.target, json, resolved),
        Cmd::Config { config } => {
            println!("{}", Config::json(&config)?);
            true
        }
        Cmd::Bases {
            rac,
            agent,
            ras,
            cluster_user,
            json,
        } => {
            let temp = ras.is_none().then(|| TempRas::start(&rac, &agent)).transpose()?;
            let ras = temp.as_ref().map_or(ras.as_deref().unwrap_or_default(), |t| &t.address);
            let found = bases(&rac, ras, cluster_user.as_deref())?;
            if json {
                println!("{}", serde_json::json!({ "format": 1, "bases": found }));
            } else {
                found.iter().for_each(|b| println!("{}\t{}", b.name, b.description));
            }
            true
        }
        Cmd::Launch { slot, id } => return deploy::detach::launcher(&slot, &id),
        Cmd::Worker { slot, id } => return deploy::worker(&slot, &id),
    };
    Ok(!ok as u8)
}

fn info(file: &Path, json: bool) -> Result<bool> {
    let buf = map(file)?;
    let cf = CfFile::parse(&buf)?;
    let model = Model::build(&cf)?;
    if json {
        println!(
            "{}",
            serde_json::json!({
                "format": 1,
                "kind": if cf.is_extension() { "extension" } else { "configuration" },
                "name": model.config_name,
                "version": model.config_version,
            })
        );
        return Ok(true);
    }
    let (mods, closed) = model.modules(&cf)?;
    println!(
        "Вид:        {}",
        if cf.is_extension() {
            "расширение"
        } else {
            "конфигурация"
        }
    );
    println!("Имя:        {}", model.config_name);
    println!("Версия:     {}", model.config_version.as_deref().unwrap_or("не указана"));
    println!(
        "Контейнер:  {}",
        if cf.main.width == Width::W64 {
            "64-битный"
        } else {
            "32-битный"
        }
    );
    println!("Записей:    {}", cf.main.entries.len());
    println!("Модулей:    {}", mods.len());
    println!("Без текста: {}", closed.len());
    Ok(true)
}

fn verify(file: &Path) -> Result<bool> {
    let buf = map(file)?;
    let cf = CfFile::parse(&buf)?;
    let bad = cf.damage()?;
    println!("Записей: {}", cf.main.entries.len());
    println!(
        "Хеши:    {}",
        if cf.is_extension() {
            "проверены по configinfo"
        } else {
            "в .cf не хранятся"
        }
    );
    bad.iter().for_each(|b| println!("  {b}"));
    println!(
        "{}",
        if bad.is_empty() {
            "Файл цел"
        } else {
            "Есть ошибки"
        }
    );
    Ok(bad.is_empty())
}

fn orphan(m: &Module) -> bool {
    m.path.starts_with(ORPHANS)
}

fn modules(file: &Path, out: &Path) -> Result<bool> {
    let buf = map(file)?;
    let cf = CfFile::parse(&buf)?;
    let (mods, closed) = Model::build(&cf)?.modules(&cf)?;
    for m in &mods {
        // Имена объектов приходят из файла: в пути допустимы только обычные компоненты.
        let ok = m
            .path
            .split('/')
            .all(|p| !p.is_empty() && p != "." && p != ".." && !p.contains(['\\', ':', '\0']));
        ensure!(ok, "недопустимый путь модуля {:?}", m.path);
    }
    if let Some(w) = mods.windows(2).find(|w| w[0].path == w[1].path) {
        bail!("два модуля с одним путём: {}", w[0].path);
    }
    dir::prepare(out)?;
    mods.par_iter().try_for_each(|m| -> Result<()> {
        let p = out.join(&m.path);
        fs::create_dir_all(p.parent().unwrap())?;
        fs::write(&p, [BOM, &m.text].concat()).with_context(|| p.display().to_string())
    })?;
    println!("Модулей: {}", mods.len());
    let orphans = mods.iter().filter(|m| orphan(m)).count();
    if orphans > 0 {
        println!("  из них без владельца в метаданных: {orphans} (каталог {ORPHANS})");
    }
    for c in &closed {
        println!("  без исходного текста: {c}");
    }
    Ok(true)
}

fn diff(old: &Path, new: &Path, text: bool) -> Result<bool> {
    let (ab, bb) = (map(old)?, map(new)?);
    let lines = compare(&CfFile::parse(&ab)?, &CfFile::parse(&bb)?, text)?;
    for (path, (mark, body)) in &lines {
        println!("{mark} {path}");
        print!("{body}");
    }
    println!("Отличий: {}", lines.len());
    Ok(lines.is_empty())
}

fn find_bsl(root: &Path, at: &Path, out: &mut BTreeMap<String, PathBuf>) -> Result<()> {
    for e in fs::read_dir(at).with_context(|| at.display().to_string())? {
        let e = e?;
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if e.file_type()?.is_dir() {
            find_bsl(root, &p, out)?;
        } else if p.extension().is_some_and(|x| x == "bsl") {
            let rel = p.strip_prefix(root)?;
            let key: Vec<_> = rel.iter().map(|c| c.to_string_lossy()).collect();
            out.insert(key.join("/"), p.clone());
        }
    }
    Ok(())
}

fn patch(file: &Path, from: &Path, out: &Path, dry_run: bool) -> Result<bool> {
    if out.exists() && fs::canonicalize(out)? == fs::canonicalize(file)? {
        bail!("--out совпадает с исходным файлом");
    }
    let buf = map(file)?;
    let mut cf = CfFile::parse(&buf)?;
    let (mods, _) = Model::build(&cf)?.modules(&cf)?;
    let mut src = BTreeMap::new();
    find_bsl(from, from, &mut src)?;
    ensure!(!src.is_empty(), "в {} нет файлов .bsl", from.display());

    let (mut changes, mut missing) = (HashMap::new(), Vec::new());
    for m in &mods {
        let Some(p) = src.remove(&m.path) else {
            if orphan(m) {
                continue;
            }
            missing.push(&m.path);
            continue;
        };
        let raw = fs::read_to_string(&p).with_context(|| format!("{}: нужен UTF-8", p.display()))?;
        let new = raw.trim_start_matches(BOM);
        if new != m.text {
            println!("~ {}", m.path);
            let e = &cf.main.entries[m.entry];
            changes.insert(e.name.clone(), with_text(&e.data, m.kind, new)?);
        }
    }
    src.retain(|_, p| fs::read_to_string(p).map_or(true, |t| !t.trim_start_matches(BOM).is_empty()));
    if !src.is_empty() || !missing.is_empty() {
        src.keys().for_each(|p| eprintln!("+ {p}: нет в файле"));
        missing.iter().for_each(|p| eprintln!("- {p}: нет в исходниках"));
        bail!("состав модулей отличается — нужна сборка платформой (Конфигуратор или ibcmd)");
    }
    println!("Заменено модулей: {}", changes.len());
    if !dry_run {
        cf.replace(changes)?;
        cf.save(out)?;
    }
    Ok(true)
}
