//! Настройки выкладки: `v8tool.yml` из репозитория и список разрешённых баз этой машины.
use crate::platform::{Engine, Infobase};
use anyhow::{bail, ensure, Context, Result};
use chrono::{Local, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{env, fs};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default)]
    pub platform: Platform,
    pub targets: BTreeMap<String, Target>,
}

/// Пути к программам. На разных машинах они разные, поэтому переменные окружения важнее файла.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Platform {
    pub ibcmd: Option<PathBuf>,
    pub designer: Option<PathBuf>,
    pub rac: Option<PathBuf>,
}

impl Platform {
    pub fn from_env(self) -> Platform {
        let var = |name: &str, old: Option<PathBuf>| env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from).or(old);
        Platform {
            ibcmd: var("V8TOOL_IBCMD", self.ibcmd),
            designer: var("V8TOOL_DESIGNER", self.designer),
            rac: var("V8TOOL_RAC", self.rac),
        }
    }
    pub fn ibcmd(&self) -> PathBuf {
        self.ibcmd.clone().unwrap_or("ibcmd".into())
    }
    pub fn designer(&self) -> Result<PathBuf> {
        self.designer
            .clone()
            .context("не указан путь к 1cv8: platform.designer или V8TOOL_DESIGNER")
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub connection: Connection,
    /// Пользователь базы. Без него платформа входит средствами ОС.
    pub user: Option<String>,
    /// Имя переменной с паролем пользователя базы.
    #[serde(default = "password_env")]
    pub password_env: String,
    /// Для серверной базы — всегда Конфигуратор, для файловой по умолчанию ibcmd.
    pub engine: Option<EngineName>,
    /// Имена конфигурации и расширений в порядке установки.
    pub files: Vec<String>,
    #[serde(default)]
    pub restructure: Restructure,
    pub sessions: Option<Sessions>,
    pub backup: Option<Backup>,
    #[serde(default)]
    pub after: Vec<Hook>,
    /// Время, когда можно обновлять: `22:00-06:00`, местное время машины.
    pub window: Option<String>,
    #[serde(default = "timeout")]
    pub timeout_minutes: u64,
}

fn password_env() -> String {
    "V8TOOL_PASSWORD".into()
}
fn timeout() -> u64 {
    30
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub server: Option<String>,
    pub base: Option<String>,
    pub file: Option<PathBuf>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum EngineName {
    Ibcmd,
    Designer,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Restructure {
    #[default]
    Ask,
    Allow,
    Deny,
}

/// Управление сеансами серверной базы через `rac`.
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Sessions {
    /// Адрес работающего сервера администрирования `ras`.
    pub ras: Option<String>,
    /// Агент сервера 1С: `ras` для него запускается на время обновления.
    pub agent: Option<String>,
    #[serde(default)]
    pub open: OpenSessions,
    /// За сколько минут до завершения сеансов объявить о блокировке.
    #[serde(default)]
    pub warn_minutes: u64,
    #[serde(default = "message")]
    pub message: String,
    pub cluster_user: Option<String>,
}

fn message() -> String {
    "Идёт обновление базы".into()
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(rename_all = "lowercase")]
pub enum OpenSessions {
    #[default]
    Fail,
    Terminate,
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Hook {
    pub command: String,
}

/// Копия базы перед обновлением: выгрузка средствами 1С или своя команда.
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Backup {
    pub command: Option<String>,
    /// Каталог для выгрузок `.dt`.
    pub dt: Option<PathBuf>,
    /// Делать копию и тогда, когда структура БД не меняется.
    #[serde(default)]
    pub always: bool,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config> {
        let text = fs::read_to_string(path).with_context(|| format!("не прочитать {}", path.display()))?;
        let mut c: Config = serde_yaml_ng::from_str(&text).with_context(|| path.display().to_string())?;
        c.platform = c.platform.from_env();
        for (name, t) in &c.targets {
            t.check().with_context(|| format!("база {name} в {}", path.display()))?;
        }
        Ok(c)
    }

    /// Проверенные настройки в JSON: только то, что записано в файле, без значений по умолчанию.
    pub fn json(path: &Path) -> Result<String> {
        Config::load(path)?;
        let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(&fs::read_to_string(path)?)?;
        Ok(serde_json::to_string_pretty(&v)?)
    }

    pub fn target(&self, name: &str) -> Result<&Target> {
        self.targets.get(name).with_context(|| {
            let known: Vec<_> = self.targets.keys().map(String::as_str).collect();
            format!("в настройках нет базы {name}; есть: {}", known.join(", "))
        })
    }
}

impl Target {
    fn check(&self) -> Result<()> {
        let c = &self.connection;
        match (&c.server, &c.base, &c.file) {
            (Some(_), Some(_), None) => ensure!(
                self.engine != Some(EngineName::Ibcmd),
                "серверную базу обновляет только Конфигуратор"
            ),
            (None, None, Some(f)) => {
                // Состояние выкладки привязано к базе, а относительный путь зависел бы от рабочего каталога.
                ensure!(f.is_absolute(), "путь к файловой базе должен быть полным: {}", f.display());
                ensure!(self.sessions.is_none(), "sessions работает только с серверной базой");
            }
            _ => bail!("connection: нужны либо server и base, либо file"),
        }
        ensure!(!self.files.is_empty(), "files пуст");
        if let Some(s) = &self.sessions {
            ensure!(s.ras.is_some() != s.agent.is_some(), "sessions: нужен либо ras, либо agent");
        }
        if let Some(b) = &self.backup {
            ensure!(b.command.is_some() != b.dt.is_some(), "backup: нужен либо command, либо dt");
            // Обновление идёт в другом процессе со своим рабочим каталогом.
            ensure!(b.dt.as_ref().is_none_or(|d| d.is_absolute()), "backup.dt: нужен полный путь");
        }
        if let Some(w) = &self.window {
            in_window(w, NaiveTime::MIN)?;
        }
        Ok(())
    }

    /// Имя базы для сообщений, списка разрешённых и каталога состояния.
    pub fn name(&self) -> String {
        let c = &self.connection;
        match (&c.server, &c.base, &c.file) {
            (Some(s), Some(b), _) => format!("{s}\\{b}"),
            (_, _, Some(f)) => f.display().to_string(),
            _ => String::new(), // не проходит check()
        }
    }

    pub fn password(&self) -> Option<String> {
        env::var(&self.password_env).ok().filter(|p| !p.is_empty())
    }

    pub fn infobase(&self, platform: &Platform, logs: &Path, data: &Path) -> Result<Infobase> {
        let user = |key: &str| self.user.iter().map(|u| format!("{key}{u}")).collect::<Vec<_>>();
        let (engine, program, connection) = match (&self.connection.file, self.engine) {
            (Some(f), None | Some(EngineName::Ibcmd)) => {
                let mut c = vec![format!("--db-path={}", f.display()), format!("--data={}", data.display())];
                c.extend(user("--user="));
                (Engine::Ibcmd, platform.ibcmd(), c)
            }
            (file, _) => {
                let key = if file.is_some() { "/F" } else { "/S" };
                let mut c = vec![key.to_string(), self.name()];
                if let Some(u) = &self.user {
                    c.extend(["/N".into(), u.clone()]);
                }
                (Engine::Designer, platform.designer()?, c)
            }
        };
        Ok(Infobase {
            engine,
            program,
            connection,
            password: self.password(),
            timeout: Duration::from_secs(self.timeout_minutes * 60),
            logs: logs.to_path_buf(),
        })
    }

    pub fn ensure_window(&self) -> Result<()> {
        if let Some(w) = &self.window {
            ensure!(in_window(w, Local::now().time())?, "сейчас нельзя обновлять базу: разрешено {w}");
        }
        Ok(())
    }
}

fn in_window(window: &str, now: NaiveTime) -> Result<bool> {
    let bad = || format!("window: ожидается ЧЧ:ММ-ЧЧ:ММ, а не {window}");
    let (from, to) = window.split_once('-').with_context(bad)?;
    let time = |s: &str| NaiveTime::parse_from_str(s.trim(), "%H:%M").with_context(bad);
    let (from, to) = (time(from)?, time(to)?);
    Ok(if from <= to {
        from <= now && now < to
    } else {
        now >= from || now < to
    })
}

/// База из параметров командной строки `apply`.
pub fn connection_name(args: &[String]) -> Option<String> {
    args.iter().enumerate().find_map(|(i, a)| {
        let key = a.to_lowercase();
        if key == "/s" || key == "/f" {
            return args.get(i + 1).cloned();
        }
        ["--db-path=", "--database-path="]
            .iter()
            .find_map(|p| a.strip_prefix(p).map(String::from))
    })
}

fn allowed_path() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(env::var_os("ProgramData").unwrap_or("C:\\ProgramData".into())).join("v8tool\\allowed.txt")
    } else {
        "/etc/v8tool/allowed.txt".into()
    }
}

/// Если администратор завёл на машине список разрешённых баз, менять можно только их.
pub fn ensure_allowed(name: Option<&str>) -> Result<()> {
    let path = allowed_path();
    match fs::read_to_string(&path) {
        Ok(list) => {
            let name = name.with_context(|| format!("база не определена, а в {} есть список разрешённых", path.display()))?;
            ensure!(listed(&list, name), "базы {name} нет в списке разрешённых {}", path.display());
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        // Список есть, но не читается: считать это разрешением нельзя.
        Err(e) => Err(e).with_context(|| format!("не прочитать список разрешённых баз {}", path.display())),
    }
}

fn listed(list: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    let lines = list.trim_start_matches('\u{feff}').lines().map(str::trim);
    lines
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .any(|l| l.to_lowercase() == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window() {
        let at = |w: &str, h, m| in_window(w, NaiveTime::from_hms_opt(h, m, 0).unwrap()).unwrap();
        assert!(at("22:00-06:00", 23, 0) && at("22:00-06:00", 5, 59) && !at("22:00-06:00", 6, 0));
        assert!(at("09:00-18:00", 9, 0) && !at("09:00-18:00", 18, 0));
        assert!(in_window("ночью", NaiveTime::MIN).is_err());
    }

    #[test]
    fn allowed_list() {
        let list = "\u{feff}# тестовые\r\nSrv\\Test\r\n\r\n/bases/a\r\n";
        assert!(listed(list, "srv\\test") && listed(list, "/bases/a"));
        assert!(!listed(list, "srv\\test2") && !listed(list, "# тестовые") && !listed(list, ""));
    }

    #[test]
    fn base_from_arguments() {
        let name = |a: &[&str]| connection_name(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(name(&["/N", "Админ", "/S", "a\\b"]).as_deref(), Some("a\\b"));
        assert_eq!(name(&["--data=/d", "--db-path=/b"]).as_deref(), Some("/b"));
        assert_eq!(name(&["/IBConnectionString", "Srvr=a"]), None);
    }

    #[test]
    fn bad_settings_are_rejected() {
        for t in [
            "{connection: {server: s}, files: [A]}",
            "{connection: {file: bases/a}, files: [A]}",
            "{connection: {file: /a}, files: []}",
            "{connection: {file: /a}, files: [A], restrukture: allow}",
            "{connection: {server: s, base: b}, engine: ibcmd, files: [A]}",
            "{connection: {file: /a}, files: [A], sessions: {ras: r}}",
            "{connection: {server: s, base: b}, files: [A], sessions: {}}",
            "{connection: {server: s, base: b}, files: [A], sessions: {ras: r, agent: a}}",
            "{connection: {file: /a}, files: [A], backup: {dt: copies}}",
            "{connection: {file: /a}, files: [A], backup: {dt: /c, command: x}}",
        ] {
            let t = serde_yaml_ng::from_str::<Target>(t)
                .map_err(anyhow::Error::from)
                .and_then(|t| t.check());
            assert!(t.is_err());
        }
    }
}
