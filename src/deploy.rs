//! Выкладка по настройкам: план, обновление в отдельном процессе, состояние.
//!
//! Обрывать обновление БД нельзя, а CI при отмене задания убивает его процессы. Поэтому `deploy` готовит
//! задание, запускает независимый процесс и только показывает его журнал.
use crate::apply::{inspect, install, Report};
use crate::cffile::{hex, map, sha256_file, CfFile};
use crate::config::{ensure_allowed, Backup, Config, Platform, Restructure, Target};
use crate::meta::Model;
use crate::platform::{Engine, Failure, Infobase, Mode};
use crate::rac::{Access, Rac};
use crate::state::{now, write_json, Slot, State};
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

const FORMAT: u32 = 1;
/// Сколько последних запусков хранить вместе с прежними конфигурациями.
const KEEP_RUNS: usize = 10;

#[derive(Serialize, Deserialize)]
pub struct Plan {
    pub format: u32,
    pub target: String,
    pub base: String,
    pub created: String,
    /// Код выхода команды `plan`: 0, 3 или 4.
    pub code: u8,
    pub items: Vec<Report>,
}

/// Задание для отдельного процесса. Паролей здесь нет: они переходят через окружение.
#[derive(Serialize, Deserialize)]
struct Job {
    id: String,
    key: String,
    name: String,
    target: Target,
    platform: Platform,
    /// Каталог настроек: в нём запускаются обработчики.
    home: PathBuf,
    files: Vec<PathBuf>,
    plan: Option<Plan>,
    approve: bool,
    no_backup: bool,
    dynamic: bool,
}

/// Проверяет, что все файлы описаны в настройках, и ставит их в порядок установки.
fn ordered(target: &Target, files: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let mut out: Vec<(usize, PathBuf)> = Vec::new();
    for f in files {
        let buf = map(f)?;
        let name = Model::build(&CfFile::parse(&buf).with_context(|| f.display().to_string())?)?.config_name;
        let at = target.files.iter().position(|n| *n == name);
        let at = at.with_context(|| format!("{}: «{name}» нет в списке files этой базы", f.display()))?;
        ensure!(out.iter().all(|(i, _)| *i != at), "«{name}» указан дважды");
        out.push((at, std::path::absolute(f)?));
    }
    out.sort();
    Ok(out.into_iter().map(|(_, f)| f).collect())
}

/// Подключение к базе. Если сеансы уже запрещены с кодом разрешения, входит с этим кодом.
fn open<'a>(target: &'a Target, platform: &Platform, logs: &Path) -> Result<(Infobase, Option<(Rac<'a>, Access)>)> {
    let mut ib = target.infobase(platform, logs, &logs.join("data"))?;
    let rac = match Rac::connect(platform.rac.as_deref(), target)? {
        Some(rac) => {
            let access = rac.access()?;
            if access["sessions-deny"] == "on" && !access["permission-code"].is_empty() {
                ib.connection.extend(["/UC".into(), access["permission-code"].clone()]);
            }
            Some((rac, access))
        }
        None => None,
    };
    Ok((ib, rac))
}

fn code(items: &[Report], restructure: Restructure) -> u8 {
    let mut changed = items.iter().filter(|r| !r.same()).peekable();
    if changed.peek().is_none() {
        0
    } else if restructure != Restructure::Allow && changed.any(|r| !r.structural.is_empty()) {
        Failure::CONSENT
    } else {
        3
    }
}

/// Сколько ждать блокировку, прежде чем считать базу занятой.
const BRIEF: Duration = Duration::from_secs(1);

pub fn plan(config: &Path, name: &str, files: &[PathBuf], out: Option<&Path>, json: bool) -> Result<u8> {
    let config = Config::load(config)?;
    let target = config.target(name)?;
    let files = ordered(target, files)?;
    let base = target.name();
    let slot = Slot::open(&base)?;
    let _lock = slot
        .lock(BRIEF)?
        .with_context(|| format!("база {base} занята другой командой v8tool"))?;
    let work = slot.dir.join("plan");
    if work.exists() {
        fs::remove_dir_all(&work)?;
    }
    fs::create_dir(&work)?;
    let (ib, _) = open(target, &config.platform, &work)?;
    let mut items = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let dir = work.join(i.to_string());
        fs::create_dir(&dir)?;
        let (report, _) = inspect(&ib, f, &dir)?;
        if !json {
            report.print();
        }
        items.push(report);
    }
    fs::remove_dir_all(&work)?;
    let plan = Plan {
        format: FORMAT,
        target: name.into(),
        base,
        created: now(),
        code: code(&items, target.restructure),
        items,
    };
    if let Some(p) = out {
        write_json(p, &plan)?;
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&plan)?);
    } else if plan.code == Failure::CONSENT {
        println!("Структура БД может измениться: нужно согласие");
    }
    Ok(plan.code)
}

pub struct Request<'a> {
    pub config: &'a Path,
    pub target: &'a str,
    pub files: &'a [PathBuf],
    pub plan: Option<&'a Path>,
    pub approve: bool,
    pub no_backup: bool,
    pub dynamic: bool,
}

pub fn deploy(r: Request) -> Result<u8> {
    let config = Config::load(r.config)?;
    let target = config.target(r.target)?;
    let base = target.name();
    ensure_allowed(Some(&base))?;
    let files = ordered(target, r.files)?;
    let hashes = files.iter().map(|f| sha256_file(f)).collect::<Result<Vec<_>>>()?;
    let plan = r.plan.map(|p| read_plan(p, &base, &hashes)).transpose()?;
    let key = hex(&Sha256::digest(format!("{hashes:?} {} {} {}", r.approve, r.no_backup, r.dynamic)));

    let slot = Slot::open(&base)?;
    let mut lock = slot.try_lock()?;
    if lock.is_none() {
        if let Some(s) = slot.state()?.filter(|s| s.job == key && s.code.is_none()) {
            println!("Это обновление уже идёт, присоединяюсь");
            return follow(&slot, &s.id);
        }
        lock = slot.lock(BRIEF)?;
    }
    let Some(lock) = lock else {
        match slot.state()? {
            Some(s) if s.code.is_none() => bail!("базу {base} уже обновляет другое задание ({})", s.id),
            _ => bail!("база {base} занята другой командой v8tool"),
        }
    };
    if let Some(s) = slot.state()?.filter(State::needs_human) {
        return Err(Failure {
            code: Failure::UNKNOWN,
            error: anyhow!(
                "прошлое обновление ({}) не завершено, шаг «{}». Проверьте базу, затем выполните \
                 v8tool status --target {} --resolved",
                s.id,
                s.step,
                r.target
            ),
        }
        .into());
    }
    target.ensure_window()?;

    let id = format!(
        "{}-{}",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    );
    let run = slot.run_dir(&id);
    fs::create_dir_all(&run)?;
    // Задание CI может закончиться раньше обновления, а его каталог — быть очищен.
    let mut copies = Vec::new();
    for (i, f) in files.iter().enumerate() {
        let to = run.join(format!("new-{i}")).with_extension(f.extension().unwrap_or_default());
        fs::copy(f, &to).with_context(|| format!("не скопировать {} в {}", f.display(), run.display()))?;
        ensure!(sha256_file(&to)? == hashes[i], "{} изменился во время копирования", f.display());
        copies.push(to);
    }
    let home = std::path::absolute(r.config)?;
    let job = Job {
        id: id.clone(),
        key,
        name: r.target.into(),
        target: target.clone(),
        platform: config.platform.clone(),
        home: home.parent().context("у настроек нет каталога")?.into(),
        files: copies,
        plan,
        approve: r.approve,
        no_backup: r.no_backup,
        dynamic: r.dynamic,
    };
    write_json(&run.join("job.json"), &job)?;
    File::create(run.join("log.txt"))?;
    drop(lock);
    detach::launch(&slot.dir, &id)?;
    println!("Обновление {id} идёт в отдельном процессе: остановка этой команды его не прервёт");
    follow(&slot, &id)
}

fn read_plan(path: &Path, base: &str, hashes: &[String]) -> Result<Plan> {
    let text = fs::read(path).with_context(|| format!("не прочитать {}", path.display()))?;
    let mut plan: Plan = serde_json::from_slice(&text).with_context(|| path.display().to_string())?;
    ensure!(plan.format == FORMAT, "план другого формата: {}", plan.format);
    ensure!(plan.base == base, "план составлен для базы {}, а не {base}", plan.base);
    // Обновить можно и часть того, что показано в плане.
    let find = |h: &String| plan.items.iter().find(|i| i.sha256 == *h).cloned();
    plan.items = hashes
        .iter()
        .map(find)
        .collect::<Option<_>>()
        .context("план составлен для других файлов")?;
    Ok(plan)
}

/// Показывает журнал запуска, пока тот не закончится, и возвращает его код выхода.
fn follow(slot: &Slot, id: &str) -> Result<u8> {
    let run = slot.run_dir(id);
    let mut log = File::open(run.join("log.txt"))?;
    let mut shown = 0;
    let mut show = || -> Result<()> {
        log.seek(SeekFrom::Start(shown))?;
        let mut b = Vec::new();
        log.read_to_end(&mut b)?;
        // Только целые строки: консоль Windows не принимает половину буквы.
        let end = b.iter().rposition(|c| *c == b'\n').map_or(0, |p| p + 1);
        shown += end as u64;
        let mut out = std::io::stdout();
        out.write_all(&b[..end])?;
        Ok(out.flush()?)
    };
    let start = Instant::now();
    loop {
        // Состояние читаем до журнала, иначе можно потерять его последние строки.
        let state = slot.run_state(id)?;
        show()?;
        if let Some(code) = state.as_ref().and_then(|s| s.code) {
            return Ok(code);
        }
        if (state.is_some() || start.elapsed() > Duration::from_secs(30)) && slot.try_lock()?.is_some() {
            // Блокировка свободна, а кода нет: процесс убит. Он мог успеть закончить между проверками.
            let state = slot.run_state(id)?;
            show()?;
            return match state {
                Some(State { code: Some(c), .. }) => Ok(c),
                Some(s) if s.needs_human() => Err(Failure {
                    code: Failure::UNKNOWN,
                    error: anyhow!("обновление {id} прервано на шаге «{}», проверьте базу", s.step),
                }
                .into()),
                _ => bail!("обновление {id} прервано до изменения базы"),
            };
        }
        sleep(Duration::from_millis(300));
    }
}

/// Идущее обновление: журнал — стандартный вывод, состояние — на диске.
struct Worker {
    slot: Slot,
    state: State,
}

impl Worker {
    fn step(&mut self, name: &str) -> Result<()> {
        println!("[{}] {name}", chrono::Local::now().format("%H:%M:%S"));
        self.state.step = name.into();
        self.state.step_started = now();
        self.slot.save(&self.state)
    }

    fn run(&mut self, job: &Job, run: &Path) -> Result<()> {
        let target = &job.target;
        self.step("Сравнение с базой")?;
        let (mut ib, mut rac) = open(target, &job.platform, run)?;
        let mut changed = Vec::new();
        for (i, f) in job.files.iter().enumerate() {
            let dir = run.join(format!("compare-{i}"));
            fs::create_dir(&dir)?;
            let (report, before) = inspect(&ib, f, &dir)?;
            report.print();
            // Повтор уже выполненного задания — не ошибка, хотя база с момента плана и изменилась.
            if let Some(p) = job.plan.as_ref().filter(|_| !report.same()) {
                ensure!(
                    p.items[i].installed == report.installed,
                    "{}: база изменилась после составления плана, составьте новый",
                    report.name
                );
            }
            // Перед установкой база сравнивается ещё раз, и копия снимается заново.
            before.map_or(Ok(()), fs::remove_file)?;
            if !report.same() {
                changed.push((i, f, report));
            }
        }
        if changed.is_empty() {
            println!("Обновлять нечего");
            return Ok(());
        }
        let structural = changed.iter().any(|(_, _, r)| !r.structural.is_empty());
        ensure!(
            !structural || !job.dynamic,
            "структура БД может измениться, динамически так не обновить: нужно обновление с завершением сеансов. База не изменена"
        );
        let consent = |s: &str| Err(Failure::consent(anyhow!("{s}. База не изменена")).into());
        if structural && target.restructure == Restructure::Deny {
            return consent("структура БД может измениться, а настройки это запрещают (restructure: deny)");
        }
        if structural && target.restructure == Restructure::Ask && !job.approve {
            return consent("структура БД может измениться: проверьте план и повторите с --plan и --approve-restructure");
        }
        let restructure = target.restructure == Restructure::Allow || (job.approve && target.restructure == Restructure::Ask);
        let mode = match (job.dynamic, restructure) {
            (true, _) => Mode::Dynamic,
            (_, true) => Mode::Restructure,
            _ => Mode::Plain,
        };
        ensure!(
            !structural || job.no_backup || target.backup.is_some(),
            "структура БД может измениться, а копия базы (backup) не настроена. Настройте её или повторите с --no-backup"
        );
        let mut backup = target.backup.as_ref().filter(|b| !job.no_backup && (structural || b.always));
        if job.dynamic && backup.is_some_and(|b| b.dt.is_some()) {
            println!("Выгрузка в .dt пропущена: она требует монопольного доступа, а обновление идёт без завершения сеансов");
            backup = None;
        }
        let names: Vec<_> = changed.iter().map(|(_, _, r)| r.name.as_str()).collect();
        let hook = |command: &str| hook(command, job, run, &names.join("\n"), structural);

        if let Some((rac, access)) = rac.as_ref().filter(|_| !job.dynamic) {
            rac.ensure_free()?;
            self.state.access = Some(access.clone());
            self.step("Запрет сеансов и регламентных заданий")?;
            let code = uuid::Uuid::new_v4().simple().to_string();
            if ib.engine == Engine::Designer {
                ib.connection
                    .truncate(ib.connection.iter().position(|a| a == "/UC").unwrap_or(ib.connection.len()));
                ib.connection.extend(["/UC".into(), code.clone()]);
            }
            if let Err(e) = rac.lock(&code) {
                return self.unlock(Err(e), Some(rac));
            }
        }
        let mut result = Ok(());
        if let Some(b) = backup {
            self.step("Копия базы")?;
            result = match &b.command {
                Some(c) => hook(c),
                None => self.dump(&ib, b),
            }
            .context("копия не сделана, база не изменена");
        }
        if result.is_ok() {
            self.state.touched = true;
            result = self.install(&ib, run, &changed, mode);
        }
        if result.is_ok() {
            for h in &target.after {
                self.step("Действия после обновления")?;
                if let Err(e) = hook(&h.command) {
                    println!("{e:#}");
                    result = Err(Failure {
                        code: Failure::UNFINISHED,
                        error: anyhow!("база обновлена, но не все действия после обновления выполнены"),
                    }
                    .into());
                }
            }
        }
        self.unlock(result, rac.take().map(|(r, _)| r).as_ref())
    }

    fn dump(&mut self, ib: &Infobase, b: &Backup) -> Result<()> {
        let dir = b.dt.as_ref().context("backup.dt не задан")?;
        fs::create_dir_all(dir).with_context(|| format!("не создать {}", dir.display()))?;
        // Полное имя базы бывает путём: для файла берём последнюю часть.
        let name = self.state.base.rsplit(['\\', '/']).next().unwrap_or_default();
        let to = dir.join(format!("{name}-{}.dt", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        ib.dump(&to)?;
        println!("Копия: {}, {} МБ", to.display(), fs::metadata(&to)?.len().div_ceil(1 << 20));
        self.state.backup = Some(to);
        Ok(())
    }

    fn install(&mut self, ib: &Infobase, run: &Path, changed: &[(usize, &PathBuf, Report)], mode: Mode) -> Result<()> {
        for (i, file, seen) in changed {
            self.step(&format!("Установка: {}", seen.name))?;
            let dir = run.join(format!("install-{i}"));
            fs::create_dir(&dir)?;
            let done = inspect(ib, file, &dir).and_then(|(report, before)| {
                ensure!(
                    report.installed == seen.installed,
                    "{}: база изменилась во время обновления",
                    seen.name
                );
                install(ib, &report, file, before.as_deref(), &dir, mode)
            });
            if let Err(e) = done {
                if !self.state.installed.is_empty() {
                    println!("До ошибки установлены: {}", self.state.installed.join(", "));
                }
                return Err(e);
            }
            self.state.installed.push(seen.name.clone());
        }
        Ok(())
    }

    /// Возвращает прежние запреты. Если состояние базы неизвестно, оставляет её закрытой.
    fn unlock(&mut self, result: Result<()>, rac: Option<&Rac>) -> Result<()> {
        let (Some(rac), Some(access)) = (rac, self.state.access.clone()) else {
            return result;
        };
        if result.as_ref().is_err_and(|e| Failure::code_of(e) == Failure::UNKNOWN) {
            println!("Сеансы и регламентные задания остаются запрещёнными");
            return result;
        }
        self.step("Возврат прежних запретов сеансов и заданий")?;
        match rac.restore(&access) {
            Ok(()) => {
                self.state.access = None;
                result
            }
            Err(e) => Err(Failure {
                code: Failure::UNFINISHED,
                error: match result {
                    Ok(()) => anyhow!("база обновлена, но прежние запреты сеансов не возвращены: {e:#}"),
                    Err(first) => anyhow!("{first:#}\nПрежние запреты сеансов не возвращены: {e:#}"),
                },
            }
            .into()),
        }
    }
}

fn hook(command: &str, job: &Job, run: &Path, names: &str, structural: bool) -> Result<()> {
    println!("$ {command}");
    let status = detach::shell(command)
        .current_dir(&job.home)
        .env("V8TOOL_TARGET", &job.name)
        .env("V8TOOL_CONNECTION", job.target.name())
        .env("V8TOOL_FILES", names)
        .env("V8TOOL_RUN_DIR", run)
        .env("V8TOOL_STRUCTURAL", if structural { "1" } else { "0" })
        .stdin(Stdio::null())
        .status()
        .with_context(|| format!("не запустить обработчик в {}", job.home.display()))?;
    ensure!(status.success(), "обработчик «{command}» завершился с ошибкой: {status}");
    Ok(())
}

/// Тело отдельного процесса.
pub fn worker(dir: &Path, id: &str) -> Result<u8> {
    detach::own_session();
    let slot = Slot { dir: dir.to_path_buf() };
    let run = slot.run_dir(id);
    let job: Job = serde_json::from_slice(&fs::read(run.join("job.json"))?)?;
    let state = State {
        format: FORMAT,
        id: id.into(),
        job: job.key.clone(),
        target: job.name.clone(),
        base: job.target.name(),
        pid: std::process::id(),
        started: now(),
        ..State::default()
    };
    let Some(_lock) = slot.lock(Duration::from_secs(5))? else {
        println!("Ошибка: базу занял другой запуск v8tool");
        slot.save_run(&State {
            code: Some(2),
            finished: Some(now()),
            ..state
        })?;
        return Ok(2);
    };
    let mut w = Worker { slot, state };
    let result = w.run(&job, &run);
    let code = result.as_ref().map_or_else(Failure::code_of, |_| 0);
    match &result {
        Ok(()) => println!("Готово"),
        Err(e) => println!("Ошибка: {e:#}"),
    }
    w.state.error = result.err().map(|e| format!("{e:#}"));
    w.state.code = Some(code);
    w.state.finished = Some(now());
    w.slot.save(&w.state)?;
    if code != Failure::UNKNOWN {
        // Копии новых файлов больше не нужны, прежние конфигурации остаются в install-*.
        job.files.iter().for_each(|f| _ = fs::remove_file(f));
    }
    _ = prune(&w.slot);
    Ok(code)
}

fn prune(slot: &Slot) -> Result<()> {
    let mut runs: Vec<_> = fs::read_dir(slot.dir.join("runs"))?.map(|e| Ok(e?.path())).collect::<Result<_>>()?;
    runs.sort(); // имя начинается со времени запуска
    for old in runs.iter().rev().skip(KEEP_RUNS) {
        fs::remove_dir_all(old)?;
    }
    Ok(())
}

/// Показывает журнал идущего обновления до конца или журнал последнего. Код — как у самого обновления.
pub fn join(config: &Path, name: &str) -> Result<u8> {
    let config = Config::load(config)?;
    let slot = Slot::open(&config.target(name)?.name())?;
    let s = slot.state()?.context("обновлений этой базы с этой машины не было")?;
    follow(&slot, &s.id)
}

pub fn status(config: &Path, name: &str, json: bool, resolved: bool) -> Result<u8> {
    let config = Config::load(config)?;
    let target = config.target(name)?;
    let slot = Slot::open(&target.name())?;
    let lock = slot.lock(Duration::from_millis(300))?;
    let Some(mut s) = slot.state()? else {
        if json {
            println!("null");
        } else {
            println!("Обновлений этой базы с этой машины не было");
        }
        return Ok(0);
    };
    let running = lock.is_none() && s.code.is_none();
    if resolved {
        ensure!(lock.is_some(), "база занята: обновление ещё идёт");
        ensure!(s.needs_human(), "последнее обновление завершено, отмечать нечего");
        ensure_allowed(Some(&target.name()))?;
        if let Some(access) = &s.access {
            let rac = Rac::connect(config.platform.rac.as_deref(), target)?;
            rac.context("в настройках больше нет sessions, прежние запреты не вернуть")?
                .restore(access)?;
            println!("Прежние запреты сеансов и заданий возвращены");
        }
        s.access = None;
        s.resolved = true;
        slot.save(&s)?;
    }
    let bad = !running && s.needs_human();
    if json {
        let mut v = serde_json::to_value(&s)?;
        v["running"] = running.into();
        v["needs_human"] = bad.into();
        v["run_dir"] = slot.run_dir(&s.id).display().to_string().into();
        println!("{}", serde_json::to_string_pretty(&v)?);
    } else {
        print!("{}", fs::read_to_string(slot.run_dir(&s.id).join("log.txt")).unwrap_or_default());
        println!("\nОбновление {} базы {}, начато {}", s.id, s.base, s.started);
        match s.code {
            _ if running => println!("Идёт, процесс {}, шаг «{}» с {}", s.pid, s.step, s.step_started),
            Some(c) => println!("Завершено {} с кодом {c}", s.finished.as_deref().unwrap_or("?")),
            None => println!("Прервано на шаге «{}»", s.step),
        }
        if bad {
            println!("Нужна проверка базы. После неё выполните эту команду с --resolved");
        }
    }
    Ok(if bad { Failure::UNKNOWN } else { 0 })
}

/// Запуск процесса, который переживёт задание CI.
pub mod detach {
    use super::*;

    /// Родитель запускает посредника и дожидается его, а посредник — рабочий процесс. Так у рабочего процесса
    /// нет живого предка из задания CI, и завершение дерева процессов до него не доходит.
    pub fn launch(slot: &Path, id: &str) -> Result<()> {
        #[cfg(windows)]
        win::keep_std_handles();
        let mut c = Command::new(std::env::current_exe()?);
        c.arg("__launch").arg(slot).arg(id);
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        ensure!(c.status()?.success(), "не запустить процесс обновления");
        Ok(())
    }

    pub fn launcher(slot: &Path, id: &str) -> Result<u8> {
        let run = Slot { dir: slot.to_path_buf() }.run_dir(id);
        let log = File::options().append(true).open(run.join("log.txt"))?;
        let mut c = Command::new(std::env::current_exe()?);
        c.arg("__worker").arg(slot).arg(id).current_dir(&run);
        c.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const NEW_GROUP: u32 = 0x200;
            const NO_WINDOW: u32 = 0x0800_0000;
            const BREAKAWAY: u32 = 0x0100_0000;
            if c.creation_flags(NEW_GROUP | NO_WINDOW | BREAKAWAY).spawn().is_ok() {
                return Ok(0);
            }
            // Объект задания Windows может запрещать выход из него.
            c.creation_flags(NEW_GROUP | NO_WINDOW);
        }
        c.spawn()?;
        Ok(0)
    }

    /// Своя сессия: сигналы группе процессов задания и закрытие терминала сюда не приходят.
    pub fn own_session() {
        #[cfg(unix)]
        {
            extern "C" {
                fn setsid() -> i32;
            }
            // SAFETY: функция без параметров; неудача значит, что процесс уже ведёт свою группу.
            unsafe { setsid() };
        }
    }

    pub fn shell(command: &str) -> Command {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new("cmd");
            // cmd разбирает кавычки по-своему, поэтому строку передаём без обработки.
            c.raw_arg(format!("/D /S /C \"{command}\""));
            c
        }
        #[cfg(not(windows))]
        {
            let mut c = Command::new("sh");
            c.args(["-c", command]);
            c
        }
    }

    #[cfg(windows)]
    mod win {
        use std::os::windows::io::AsRawHandle;

        #[link(name = "kernel32")]
        extern "system" {
            fn SetHandleInformation(h: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
        }

        /// Иначе рабочий процесс унаследует канал вывода задания, и CI будет ждать его закрытия.
        pub fn keep_std_handles() {
            let handles = [
                std::io::stdin().as_raw_handle(),
                std::io::stdout().as_raw_handle(),
                std::io::stderr().as_raw_handle(),
            ];
            for h in handles {
                // SAFETY: дескрипторы принадлежат процессу; для пустого вызов вернёт ошибку, и это не важно.
                unsafe { SetHandleInformation(h, 1, 0) };
            }
        }
    }
}
