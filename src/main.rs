use anyhow::{bail, ensure, Context, Result};
use clap::{Parser, Subcommand};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use v8tool::cffile::{map, plain, CfFile, BOM};
use v8tool::meta::{with_text, Kind, Model, Module, ORPHANS};
use v8tool::{container::Width, dir};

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
    Info { file: PathBuf },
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
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("Ошибка: {e:#}");
            ExitCode::from(2)
        }
    }
}

fn run(cmd: Cmd) -> Result<bool> {
    match cmd {
        Cmd::Info { file } => info(&file),
        Cmd::Verify { file } => verify(&file),
        Cmd::Modules { file, out } => modules(&file, &out),
        Cmd::Diff { old, new, text } => diff(&old, &new, text),
        Cmd::Patch { file, from, out, dry_run } => patch(&file, &from, &out, dry_run),
        Cmd::Unpack { file, out } => {
            let buf = map(&file)?;
            println!("Записей: {}", dir::unpack(&CfFile::parse(&buf)?, &out)?);
            Ok(true)
        }
        Cmd::Pack { dir, out } => {
            let changed = dir::pack(&dir, &out)?;
            println!("Изменено записей: {}", changed.len());
            changed.iter().for_each(|n| println!("  {n}"));
            Ok(true)
        }
    }
}

fn info(file: &Path) -> Result<bool> {
    let buf = map(file)?;
    let cf = CfFile::parse(&buf)?;
    let model = Model::build(&cf)?;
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
    let mut bad: Vec<String> = cf
        .main
        .entries
        .par_iter()
        .filter_map(|e| plain(&e.data).err().map(|x| format!("{}: {x}", e.name)))
        .collect();
    let hashes = cf.check_hashes()?;
    println!("Записей: {}", cf.main.entries.len());
    println!(
        "Хеши:    {}",
        if hashes.is_some() {
            "проверены по configinfo"
        } else {
            "в .cf не хранятся"
        }
    );
    bad.extend(hashes.unwrap_or_default());
    bad.sort();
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
    let (a, b) = (CfFile::parse(&ab)?, CfFile::parse(&bb)?);
    let (ma, mb) = (Model::build(&a)?, Model::build(&b)?);
    let (ta, tb) = (ma.modules(&a)?.0, mb.modules(&b)?.0);
    let (ia, ib) = (a.index(), b.index());
    let mut lines: BTreeMap<String, (char, String)> = BTreeMap::new();

    let olds: HashMap<&str, &str> = ta.iter().map(|m| (m.path.as_str(), m.text.as_str())).collect();
    let news: HashMap<&str, &str> = tb.iter().map(|m| (m.path.as_str(), m.text.as_str())).collect();
    for m in &tb {
        match olds.get(m.path.as_str()) {
            None => drop(lines.insert(m.path.clone(), ('+', String::new()))),
            Some(o) if *o != m.text => {
                let body = if text {
                    let d = similar::TextDiff::from_lines(*o, m.text.as_str());
                    d.unified_diff().context_radius(3).to_string().replace('\r', "")
                } else {
                    String::new()
                };
                lines.insert(m.path.clone(), ('~', body));
            }
            _ => {}
        }
    }
    for m in ta.iter().filter(|m| !news.contains_key(m.path.as_str())) {
        lines.insert(m.path.clone(), ('-', String::new()));
    }

    // Остальные записи: свойства объектов, макеты, формы без модуля. Модули уже показаны выше.
    let pure = |ms: &[Module], cf: &CfFile| -> std::collections::HashSet<String> {
        ms.iter()
            .filter(|m| matches!(m.kind, Kind::Text | Kind::Raw))
            .map(|m| cf.main.entries[m.entry].name.clone())
            .collect()
    };
    let (pa, pb) = (pure(&ta, &a), pure(&tb, &b));
    let form_texts = |ms: &[Module]| -> HashMap<usize, String> {
        ms.iter()
            .filter(|m| matches!(m.kind, Kind::ManagedForm | Kind::OrdinaryForm))
            .map(|m| (m.entry, m.text.clone()))
            .collect()
    };
    let (fa, fb) = (form_texts(&ta), form_texts(&tb));
    for (name, &j) in &ib {
        if matches!(*name, "configinfo" | "versions" | "version") || pb.contains(*name) {
            continue;
        }
        let label = mb.label(name);
        let Some(&i) = ia.get(name) else {
            lines.insert(label, ('+', String::new()));
            continue;
        };
        let (da, db) = (&a.main.entries[i].data, &b.main.entries[j].data);
        if da == db {
            continue;
        }
        // В записи формы лежит и модуль: сравниваем её с одинаковым текстом модуля.
        if let (Some(old_text), Some(m)) = (fa.get(&i), tb.iter().find(|m| m.entry == j && fb.contains_key(&j))) {
            if with_text(da, m.kind, old_text)? == with_text(db, m.kind, old_text)? {
                continue;
            }
        }
        if plain(da)?.0 != plain(db)?.0 {
            lines.insert(label, ('~', String::new()));
        }
    }
    for name in ia.keys().filter(|n| !ib.contains_key(**n) && !pa.contains(**n)) {
        lines.insert(ma.label(name), ('-', String::new()));
    }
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
