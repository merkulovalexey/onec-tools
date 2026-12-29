//! Вызовы платформы 1С: `ibcmd` или Конфигуратор в пакетном режиме.
use anyhow::{anyhow, bail, ensure, Context, Result};
use encoding_rs::Encoding;
use std::fmt;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Код, с которым `ibcmd config apply` отменяет обновление, не получив согласия на изменение структуры.
const DECLINED: i32 = 102;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// Работает с СУБД напрямую; с MS SQL — только в Windows.
    Ibcmd,
    /// Работает и через кластер серверов. Структуру БД меняет, ничего не спрашивая.
    Designer,
}

pub struct Infobase {
    pub engine: Engine,
    pub program: PathBuf,
    /// Параметры подключения. В сообщения не выводятся: среди них бывают пароли.
    pub connection: Vec<String>,
    pub password: Option<String>,
    /// Предел для одного вызова. На незнакомый ключ Конфигуратор открывает окно и ждёт бесконечно.
    pub timeout: Duration,
    /// Каталог для журналов, видимый и утилите, и платформе.
    pub logs: PathBuf,
}

/// Ошибка с собственным кодом выхода. Остальные ошибки дают код 2.
#[derive(Debug)]
pub struct Failure {
    pub code: u8,
    pub error: anyhow::Error,
}

impl Failure {
    /// Нужно согласие на изменение структуры; база не изменена.
    pub const CONSENT: u8 = 4;
    /// Состояние базы неизвестно, нужен человек.
    pub const UNKNOWN: u8 = 5;
    /// База обновлена, но завершающие действия не выполнены.
    pub const UNFINISHED: u8 = 6;

    pub fn consent(error: anyhow::Error) -> Failure {
        Failure {
            code: Self::CONSENT,
            error,
        }
    }
    pub fn code_of(e: &anyhow::Error) -> u8 {
        e.downcast_ref::<Failure>().map_or(2, |f| f.code)
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:#}", self.error)
    }
}
impl std::error::Error for Failure {}

struct Run {
    code: Option<i32>,
    output: String,
}

impl Infobase {
    fn run(&self, words: &[&str], args: &[String], limit: Option<Duration>) -> Result<Run> {
        let (console, out) = (self.logs.join("console.log"), self.logs.join("designer.log"));
        let mut c = Command::new(&self.program);
        match self.engine {
            Engine::Ibcmd => {
                c.args(words).args(&self.connection);
                c.args(self.password.iter().map(|p| format!("--password={p}")));
                c.args(args);
            }
            Engine::Designer => {
                c.arg("DESIGNER").args(&self.connection);
                if let Some(p) = &self.password {
                    c.args(["/P", p]);
                }
                c.args(words).args(args);
                c.args(["/DisableStartupDialogs", "/DisableStartupMessages", "/Out"]).arg(&out);
            }
        }
        let log = File::create(&console)?;
        // Без ввода ibcmd отвечает на свои вопросы отказом, а не ждёт.
        c.stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log);
        let child = c.spawn();
        drop(c); // держит открытым console.log, а в Windows это мешает его удалить
        if child.is_err() {
            fs::remove_file(&console)?; // иначе каталог копии нельзя указать снова
        }
        let mut child = child.with_context(|| format!("не запустить {}", self.program.display()))?;
        let start = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break Some(s);
            }
            if limit.is_some_and(|l| start.elapsed() > l) {
                child.kill()?;
                child.wait()?;
                break None;
            }
            sleep(Duration::from_millis(50));
        };
        let mut output = String::new();
        for f in [&console, &out] {
            if let Ok(b) = fs::read(f) {
                output += &decode(&b, self.engine);
                fs::remove_file(f)?;
            }
        }
        let Some(status) = status else {
            bail!(
                "{}: нет ответа за {} с, процесс остановлен\n{output}",
                words.join(" "),
                start.elapsed().as_secs()
            );
        };
        Ok(Run {
            code: status.code(),
            output: output.trim_end().to_string(),
        })
    }

    /// Версия платформы, например `8.3.27.2342`.
    pub fn version(&self) -> Result<String> {
        let o = Command::new(&self.program).arg("--version").stdin(Stdio::null()).output()?;
        Ok(decode(&o.stdout, self.engine).trim().to_string())
    }

    /// Выгружает базу целиком в `.dt`. Без ограничения по времени: оно зависит от размера базы.
    pub fn dump(&self, to: &Path) -> Result<()> {
        let path = to.to_str().context("путь не в UTF-8")?;
        let words: &[&str] = match self.engine {
            Engine::Ibcmd => &["infobase", "dump"],
            Engine::Designer => &["/DumpIB"],
        };
        let done = self.run(words, &[path.into()], None).and_then(|r| r.check(words));
        let size = fs::metadata(to).map_or(0, |m| m.len());
        if done.is_err() || size == 0 {
            _ = fs::remove_file(to); // неполную выгрузку нельзя принять за копию
        }
        done?;
        ensure!(size > 0, "платформа не создала {path}");
        Ok(())
    }

    pub fn ok(&self, words: &[&str], args: &[String]) -> Result<String> {
        let r = self.run(words, args, Some(self.timeout))?;
        r.check(words)?;
        Ok(r.output)
    }
}

impl Run {
    fn check(&self, words: &[&str]) -> Result<()> {
        let code = self.code.map_or("прерван сигналом".into(), |c| format!("код {c}"));
        ensure!(self.code == Some(0), "{}: {code}\n{}", words.join(" "), self.output);
        Ok(())
    }
}

/// Как применять изменения к базе.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Структура БД меняться не должна. Нужен монопольный доступ.
    Plain,
    /// Структуру БД менять разрешено. Нужен монопольный доступ.
    Restructure,
    /// Не закрывая сеансы: они работают на прежней конфигурации, пока пользователь не войдёт заново.
    Dynamic,
}

/// Что обновляем: основную конфигурацию или расширение с этим именем.
pub struct Target<'a> {
    pub ib: &'a Infobase,
    pub extension: Option<String>,
}

impl Target<'_> {
    fn args(&self, more: &[&str]) -> Vec<String> {
        let more = more.iter().map(|s| s.to_string());
        match (&self.extension, self.ib.engine) {
            (None, _) => more.collect(),
            (Some(n), Engine::Ibcmd) => [format!("--extension={n}")].into_iter().chain(more).collect(),
            // У Конфигуратора -Extension уточняет команду и идёт после её значения.
            (Some(n), Engine::Designer) => more.chain(["-Extension".into(), n.clone()]).collect(),
        }
    }

    /// Есть ли расширение в базе, в том числе загруженное, но ни разу не применённое.
    pub fn installed(&self) -> Result<bool> {
        let Some(name) = &self.extension else { return Ok(true) };
        let names = match self.ib.engine {
            Engine::Ibcmd => ibcmd_names(&self.ib.ok(&["config", "extension", "list"], &[])?),
            Engine::Designer => {
                let list = self.ib.ok(&["/DumpDBCfgList", "-AllExtensions"], &[])?;
                list.lines().map(|l| l.trim().trim_matches('"').to_string()).collect()
            }
        };
        Ok(names.contains(name))
    }

    /// Выгружает конфигурацию БД (`db`) или основную, то есть редактируемую.
    pub fn save(&self, db: bool, to: &Path) -> Result<()> {
        let path = to.to_str().context("путь не в UTF-8")?;
        match (self.ib.engine, db) {
            (Engine::Ibcmd, true) => self.ib.ok(&["config", "save"], &self.args(&["--db", path]))?,
            (Engine::Ibcmd, false) => self.ib.ok(&["config", "save"], &self.args(&[path]))?,
            (Engine::Designer, true) => self.ib.ok(&["/DumpDBCfg"], &self.args(&[path]))?,
            (Engine::Designer, false) => self.ib.ok(&["/DumpCfg"], &self.args(&[path]))?,
        };
        ensure!(
            to.is_file(),
            "платформа не создала {path}: каталог копии должен быть виден там, где она работает"
        );
        Ok(())
    }

    pub fn load(&self, file: &Path) -> Result<()> {
        let path = file.to_str().context("путь не в UTF-8")?;
        match self.ib.engine {
            Engine::Ibcmd => self.ib.ok(&["config", "load"], &self.args(&[path]))?,
            Engine::Designer => self.ib.ok(&["/LoadCfg"], &self.args(&[path]))?,
        };
        Ok(())
    }

    /// Загружает исходники из каталога XML. Синтаксис модулей ibcmd не проверяет.
    pub fn import(&self, src: &Path) -> Result<()> {
        ensure!(self.ib.engine == Engine::Ibcmd, "импорт XML идёт через ibcmd");
        let path = src.to_str().context("путь не в UTF-8")?;
        self.ib.ok(&["config", "import"], &self.args(&[path]))?;
        Ok(())
    }

    /// Обновляет конфигурацию БД. Без ограничения по времени: прерывать реструктуризацию нельзя.
    pub fn update(&self, mode: Mode) -> Result<String> {
        let (words, args): (&[&str], &[&str]) = match (self.ib.engine, mode) {
            (Engine::Ibcmd, Mode::Plain) => (&["config", "apply"], &["--dynamic=disable"]),
            (Engine::Ibcmd, Mode::Restructure) => (&["config", "apply"], &["--dynamic=disable", "--force"]),
            (Engine::Ibcmd, Mode::Dynamic) => (&["config", "apply"], &["--dynamic=force"]),
            // Если динамически нельзя и открыты сеансы, Конфигуратор ничего не меняет, но код возвращает 0.
            (Engine::Designer, Mode::Dynamic) => (&["/UpdateDBCfg"], &["-Dynamic+"]),
            (Engine::Designer, _) => (&["/UpdateDBCfg"], &["-Dynamic-"]),
        };
        let r = self.ib.run(words, &self.args(args), None)?;
        if self.ib.engine == Engine::Ibcmd && r.code == Some(DECLINED) && mode != Mode::Restructure {
            return Err(Failure::consent(anyhow!("платформа просит согласия на изменение структуры БД\n{}", r.output)).into());
        }
        r.check(words)?;
        Ok(r.output)
    }

    /// Синтаксический контроль всех модулей. Возвращает вывод Конфигуратора и признак «ошибок нет».
    pub fn check_modules(ib: &Infobase, modes: &[String], extensions: bool) -> Result<(bool, String)> {
        let mut args = modes.to_vec();
        if extensions {
            args.push("-AllExtensions".into());
        }
        let r = ib.run(&["/CheckModules"], &args, Some(ib.timeout))?;
        Ok((r.code == Some(0), r.output))
    }

    /// Возвращает основную конфигурацию к конфигурации БД.
    pub fn reset(&self) -> Result<()> {
        match self.ib.engine {
            Engine::Ibcmd => self.ib.ok(&["config", "reset"], &self.args(&[]))?,
            Engine::Designer => self.ib.ok(&["/RollbackCfg"], &self.args(&[]))?,
        };
        Ok(())
    }

    pub fn delete_extension(&self) -> Result<()> {
        // Без имени /DeleteCfg относился бы к основной конфигурации.
        let name = self.extension.as_deref().context("удалять можно только расширение")?;
        match self.ib.engine {
            Engine::Ibcmd => self.ib.ok(&["config", "extension", "delete"], &[format!("--name={name}")])?,
            Engine::Designer => self.ib.ok(&["/DeleteCfg"], &self.args(&[]))?,
        };
        Ok(())
    }

    pub fn suffix(&self) -> &'static str {
        if self.extension.is_some() {
            "cfe"
        } else {
            "cf"
        }
    }
}

/// Кодировка вывода платформы зависит от ОС: UTF-8 (с BOM или без), в Windows ещё 1251 и 866 в консоли.
pub fn decode(b: &[u8], engine: Engine) -> String {
    if let Some((e, bom)) = Encoding::for_bom(b) {
        return e.decode_without_bom_handling(&b[bom..]).0.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(b) {
        return s.to_string();
    }
    let ansi = match engine {
        Engine::Ibcmd => encoding_rs::IBM866,
        Engine::Designer => encoding_rs::WINDOWS_1251,
    };
    ansi.decode_without_bom_handling(b).0.into_owned()
}

fn ibcmd_names(list: &str) -> Vec<String> {
    list.lines()
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.trim() == "name")
        .map(|(_, v)| v.trim().trim_matches('"').to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{decode, Engine};

    #[test]
    fn output_encodings() {
        let name = "ДоработкаСклада";
        let utf16: Vec<u8> = "\u{feff}"
            .encode_utf16()
            .chain(name.encode_utf16())
            .flat_map(u16::to_le_bytes)
            .collect();
        let (cp1251, cp866) = (encoding_rs::WINDOWS_1251.encode(name).0, encoding_rs::IBM866.encode(name).0);
        for b in [name.as_bytes(), format!("\u{feff}{name}").as_bytes(), &utf16, &cp1251] {
            assert_eq!(decode(b, Engine::Designer), name);
        }
        assert_eq!(decode(&cp866, Engine::Ibcmd), name);
    }

    #[test]
    fn extension_names() {
        let list = "name                         : \"А\"\nversion : \"1:2\"\nsecurity-profile-name : \n\n\nname : \"Б\"\n";
        assert_eq!(super::ibcmd_names(list), ["А", "Б"]);
    }
}
