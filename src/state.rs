//! Состояние выкладки на диске: переживает обрыв задания CI и перезагрузку машины.
use crate::cffile::hex;
use crate::platform::Failure;
use crate::rac::Access;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{env, io, io::Write};

/// Каталог одной базы: `lock` держит идущее обновление, `state.json` описывает последнее.
pub struct Slot {
    pub dir: PathBuf,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct State {
    pub format: u32,
    pub id: String,
    /// Отпечаток задания: повторный запуск с теми же файлами присоединяется к идущему.
    pub job: String,
    pub target: String,
    pub base: String,
    pub pid: u32,
    pub started: String,
    pub finished: Option<String>,
    pub step: String,
    pub step_started: String,
    /// Началась загрузка в базу: с этого момента обрыв требует проверки.
    pub touched: bool,
    pub installed: Vec<String>,
    /// Выгрузка базы, сделанная перед этим обновлением.
    #[serde(default)]
    pub backup: Option<PathBuf>,
    /// Запреты сеансов до обновления; None — их не меняли или уже вернули.
    pub access: Option<Access>,
    pub code: Option<u8>,
    pub error: Option<String>,
    /// Человек проверил базу после кода 5 или обрыва.
    pub resolved: bool,
}

impl State {
    /// Спрашивать можно, только когда обновление не идёт.
    pub fn needs_human(&self) -> bool {
        let interrupted = self.code.is_none() && self.touched;
        !self.resolved && (self.code == Some(Failure::UNKNOWN) || self.access.is_some() || interrupted)
    }
}

pub fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

fn root() -> Result<PathBuf> {
    let var = |n: &str| env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(p) = var("V8TOOL_STATE") {
        return Ok(std::path::absolute(p)?);
    }
    if cfg!(windows) {
        return Ok(var("LOCALAPPDATA")
            .context("не задан LOCALAPPDATA; укажите V8TOOL_STATE")?
            .join("v8tool"));
    }
    if let Some(p) = var("XDG_STATE_HOME") {
        return Ok(p.join("v8tool"));
    }
    Ok(var("HOME")
        .context("не задан HOME; укажите V8TOOL_STATE")?
        .join(".local/state/v8tool"))
}

impl Slot {
    /// Каталог зависит только от базы: два проекта, обновляющие одну базу, увидят друг друга.
    pub fn open(base: &str) -> Result<Slot> {
        let dir = root()?.join(&hex(&Sha256::digest(base.to_lowercase().as_bytes()))[..16]);
        fs::create_dir_all(&dir).with_context(|| format!("не создать {}", dir.display()))?;
        // Здесь лежат конфигурации и имена объектов: другим пользователям машины они не нужны.
        #[cfg(unix)]
        fs::set_permissions(&dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        Ok(Slot { dir })
    }

    /// None — обновление этой базы уже идёт. Блокировку снимает ОС, даже если процесс убит.
    pub fn try_lock(&self) -> Result<Option<File>> {
        let f = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join("lock"))?;
        match f.try_lock() {
            Ok(()) => Ok(Some(f)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e.into()),
        }
    }

    /// Блокировку на мгновение берёт и команда, которая только проверяет состояние: такую ждём, а не отказываем.
    pub fn lock(&self, wait: Duration) -> Result<Option<File>> {
        let start = Instant::now();
        loop {
            let lock = self.try_lock()?;
            if lock.is_some() || start.elapsed() >= wait {
                return Ok(lock);
            }
            sleep(Duration::from_millis(50));
        }
    }

    /// Состояние последнего запуска.
    pub fn state(&self) -> Result<Option<State>> {
        read(&self.dir.join("state.json"))
    }

    pub fn run_state(&self, id: &str) -> Result<Option<State>> {
        read(&self.run_dir(id).join("state.json"))
    }

    pub fn save(&self, s: &State) -> Result<()> {
        write_json(&self.dir.join("state.json"), s)?;
        self.save_run(s)
    }

    pub fn save_run(&self, s: &State) -> Result<()> {
        write_json(&self.run_dir(&s.id).join("state.json"), s)
    }

    pub fn run_dir(&self, id: &str) -> PathBuf {
        self.dir.join("runs").join(id)
    }
}

fn read(p: &Path) -> Result<Option<State>> {
    match fs::read(p) {
        Ok(b) => Ok(Some(serde_json::from_slice(&b).with_context(|| p.display().to_string())?)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Пишет рядом и переименовывает, чтобы читатель не увидел половину файла.
pub fn write_json(path: &Path, v: &impl Serialize) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = File::create(&tmp).with_context(|| format!("не создать {}", tmp.display()))?;
    serde_json::to_writer_pretty(&f, v)?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    drop(f);
    // В Windows замена не удаётся, пока файл открыт читателем: он читает его мгновенно.
    for _ in 0..50 {
        if fs::rename(&tmp, path).is_ok() {
            return Ok(());
        }
        sleep(Duration::from_millis(20));
    }
    fs::rename(&tmp, path).with_context(|| path.display().to_string())
}
