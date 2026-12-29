//! Запрет сеансов и регламентных заданий серверной базы через утилиту `rac`.
use crate::config::{OpenSessions, Sessions, Target};
use anyhow::{bail, ensure, Context, Result};
use chrono::{Duration as Span, Local};
use serde::Serialize;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

/// Запреты, которые v8tool меняет и возвращает.
const KEYS: [&str; 7] = [
    "sessions-deny",
    "scheduled-jobs-deny",
    "denied-from",
    "denied-to",
    "denied-message",
    "denied-parameter",
    "permission-code",
];

/// Прежние значения запретов. Хранятся в состоянии, чтобы вернуть их и после обрыва.
pub type Access = BTreeMap<String, String>;

pub struct Rac<'a> {
    program: PathBuf,
    sessions: &'a Sessions,
    user: Option<&'a str>,
    password: Option<String>,
    cluster: String,
    infobase: String,
    temp: RefCell<Option<TempRas>>,
}

type Record = BTreeMap<String, String>;

impl<'a> Rac<'a> {
    pub fn connect(program: Option<&Path>, target: &'a Target) -> Result<Option<Rac<'a>>> {
        let Some(sessions) = &target.sessions else { return Ok(None) };
        let mut rac = Rac {
            program: program.context("не указан путь к rac: platform.rac или V8TOOL_RAC")?.to_path_buf(),
            sessions,
            user: target.user.as_deref(),
            password: target.password(),
            cluster: String::new(),
            infobase: String::new(),
            temp: RefCell::new(None),
        };
        let base = target.connection.base.as_deref().unwrap_or_default();
        // На одном ras бывает несколько кластеров: ищем тот, где есть наша база.
        for c in records(&rac.run(&["cluster", "list"], &[])?) {
            rac.cluster = c.get("cluster").cloned().context("rac: кластер без идентификатора")?;
            let list = records(&rac.run(&["infobase", "summary", "list"], &rac.cluster_args())?);
            let found = list
                .iter()
                .find(|r| r.get("name").is_some_and(|n| n.to_lowercase() == base.to_lowercase()));
            if let Some(id) = found.and_then(|r| r.get("infobase")) {
                rac.infobase = id.clone();
                return Ok(Some(rac));
            }
        }
        let at = sessions.ras.as_ref().or(sessions.agent.as_ref());
        bail!("в кластере {} нет базы {base}", at.map_or("", String::as_str))
    }

    fn run(&self, words: &[&str], args: &[String]) -> Result<String> {
        if let Some(ras) = &self.sessions.ras {
            return run(&self.program, ras, words, args);
        }
        // Обновление идёт долго. Если временный ras за это время остановили, запреты всё равно надо вернуть.
        let mut temp = self.temp.borrow_mut();
        if !temp.as_mut().is_some_and(TempRas::alive) {
            let agent = self.sessions.agent.as_deref().unwrap_or_default();
            *temp = Some(TempRas::start(&self.program, agent)?);
        }
        let ras = temp.as_ref().map_or("", |t| &t.address);
        run(&self.program, ras, words, args)
    }

    fn cluster_args(&self) -> Vec<String> {
        cluster_args(&self.cluster, self.sessions.cluster_user.as_deref())
    }

    fn infobase_args(&self) -> Vec<String> {
        let mut a = self.cluster_args();
        a.push(format!("--infobase={}", self.infobase));
        a.extend(self.user.map(|u| format!("--infobase-user={u}")));
        a.extend(self.password.iter().map(|p| format!("--infobase-pwd={p}")));
        a
    }

    pub fn access(&self) -> Result<Access> {
        let info = records(&self.run(&["infobase", "info"], &self.infobase_args())?);
        let info = info.first().context("rac не вернул сведения о базе")?;
        let get = |k: &str| Ok((k.to_string(), info.get(k).with_context(|| format!("rac: нет поля {k}"))?.clone()));
        KEYS.iter().map(|k| get(k)).collect()
    }

    pub fn restore(&self, access: &Access) -> Result<()> {
        let mut a = self.infobase_args();
        a.extend(access.iter().map(|(k, v)| format!("--{k}={v}")));
        self.run(&["infobase", "update"], &a)?;
        ensure!(self.access()? == *access, "rac не вернул прежние запреты сеансов и заданий");
        Ok(())
    }

    fn sessions(&self) -> Result<Vec<Record>> {
        let mut a = self.cluster_args();
        a.push(format!("--infobase={}", self.infobase));
        Ok(records(&self.run(&["session", "list"], &a)?))
    }

    /// Если открытые сеансы мешают и завершать их не разрешено, сообщает об этом до любых изменений.
    pub fn ensure_free(&self) -> Result<()> {
        let open = self.sessions()?;
        if self.sessions.open == OpenSessions::Fail && !open.is_empty() {
            bail!("в базе открыты сеансы:\n{}", describe(&open));
        }
        Ok(())
    }

    /// Запрещает задания и новые сеансы, дожидается конца предупреждения и завершает оставшиеся сеансы.
    pub fn lock(&self, code: &str) -> Result<()> {
        let warn = self.sessions.warn_minutes;
        let from = Local::now() + Span::minutes(warn as i64);
        let mut a = self.infobase_args();
        a.extend([
            "--sessions-deny=on".into(),
            "--scheduled-jobs-deny=on".into(),
            format!("--denied-from={}", from.format("%Y-%m-%dT%H:%M:%S")),
            "--denied-to=".into(),
            format!("--denied-message={}", self.sessions.message),
            format!("--permission-code={code}"),
        ]);
        self.run(&["infobase", "update"], &a)?;
        if warn > 0 && !self.sessions()?.is_empty() {
            println!("Сеансы будут завершены через {warn} мин");
            while Local::now() < from && !self.sessions()?.is_empty() {
                sleep(Duration::from_secs(5));
            }
        }
        for _ in 0..12 {
            let open = self.sessions()?;
            if open.is_empty() {
                return Ok(());
            }
            ensure!(
                self.sessions.open == OpenSessions::Terminate,
                "в базе открыты сеансы:\n{}",
                describe(&open)
            );
            println!("Завершаю сеансы:\n{}", describe(&open));
            for id in open.iter().filter_map(|s| s.get("session")) {
                let mut a = self.cluster_args();
                a.extend([format!("--session={id}"), format!("--error-message={}", self.sessions.message)]);
                // Сеанс мог закончиться сам; оставшиеся увидим при следующем опросе.
                if let Err(e) = self.run(&["session", "terminate"], &a) {
                    println!("{e:#}");
                }
            }
            sleep(Duration::from_secs(5));
        }
        bail!("сеансы не завершились за минуту:\n{}", describe(&self.sessions()?))
    }
}

fn run(program: &Path, ras: &str, words: &[&str], args: &[String]) -> Result<String> {
    let o = Command::new(program)
        .arg(ras)
        .args(words)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("не запустить {}", program.display()))?;
    let text = |b: &[u8]| crate::platform::decode(b, crate::platform::Engine::Ibcmd);
    // Параметры не выводим: среди них пароли и код разрешения.
    ensure!(
        o.status.success(),
        "rac {}: {}{}",
        words.join(" "),
        text(&o.stdout),
        text(&o.stderr).trim_end()
    );
    Ok(text(&o.stdout))
}

fn cluster_args(cluster: &str, user: Option<&str>) -> Vec<String> {
    let mut a = vec![format!("--cluster={cluster}")];
    if let Some(u) = user {
        a.push(format!("--cluster-user={u}"));
        a.extend(std::env::var("V8TOOL_CLUSTER_PASSWORD").map(|p| format!("--cluster-pwd={p}")));
    }
    a
}

/// Сервер администрирования на время одной команды: постоянная служба `ras` не нужна.
pub struct TempRas {
    child: Child,
    pub address: String,
}

impl TempRas {
    /// `rac` и `ras` ставятся вместе, поэтому второй ищем рядом с первым.
    pub fn start(rac: &Path, agent: &str) -> Result<TempRas> {
        let program = rac.with_file_name(format!("ras{}", std::env::consts::EXE_SUFFIX));
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let child = Command::new(&program)
            .args(["cluster", &format!("--port={port}"), agent])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("не запустить {}", program.display()))?;
        let mut ras = TempRas {
            child,
            address: format!("127.0.0.1:{port}"),
        };
        for _ in 0..150 {
            if TcpStream::connect(&ras.address).is_ok() {
                return Ok(ras);
            }
            if let Some(status) = ras.child.try_wait()? {
                bail!("ras завершился сразу после запуска: {status}");
            }
            sleep(Duration::from_millis(100));
        }
        bail!("ras не ответил за 15 секунд");
    }

    fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for TempRas {
    fn drop(&mut self) {
        _ = self.child.kill();
        _ = self.child.wait();
    }
}

#[derive(Serialize)]
pub struct Base {
    pub name: String,
    pub description: String,
}

/// Базы всех кластеров, которые видит `ras`.
pub fn bases(rac: &Path, ras: &str, cluster_user: Option<&str>) -> Result<Vec<Base>> {
    let mut out = Vec::new();
    for c in records(&run(rac, ras, &["cluster", "list"], &[])?) {
        let id = c.get("cluster").context("rac: кластер без идентификатора")?;
        for mut r in records(&run(rac, ras, &["infobase", "summary", "list"], &cluster_args(id, cluster_user))?) {
            out.push(Base {
                name: r.remove("name").context("rac: база без имени")?,
                description: r.remove("descr").unwrap_or_default(),
            });
        }
    }
    out.sort_by_key(|b| b.name.to_lowercase());
    Ok(out)
}

fn describe(sessions: &[Record]) -> String {
    let get = |r: &Record, k: &str| r.get(k).cloned().unwrap_or_default();
    let line = |r: &Record| format!("  {} · {} · {}", get(r, "user-name"), get(r, "app-id"), get(r, "host"));
    sessions.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Вывод rac: строки `ключ : значение`, записи разделены пустой строкой, текст в кавычках.
fn records(s: &str) -> Vec<Record> {
    let mut out = vec![Record::new()];
    for line in s.lines() {
        match line.split_once(':') {
            Some((k, v)) => {
                let v = v.trim();
                let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
                out.last_mut().unwrap().insert(k.trim().into(), v.replace("\"\"", "\""));
            }
            None if line.trim().is_empty() => out.push(Record::new()),
            None => {}
        }
    }
    out.retain(|r| !r.is_empty());
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn rac_output() {
        let r =
            super::records("infobase    : 1\nname : \"База: \"\"а\"\"\"\ndenied-from : 2026-12-25T10:00:00\ndescr : \n\ninfobase : 2\n\n");
        assert_eq!(r.len(), 2);
        assert_eq!(
            (&*r[0]["name"], &*r[0]["denied-from"], &*r[0]["descr"]),
            ("База: \"а\"", "2026-12-25T10:00:00", "")
        );
    }
}
