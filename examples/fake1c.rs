//! Подставная платформа 1С для тестов. Под именем `ibcmd`, `1cv8`, `rac` или `ras` ведёт себя как эта программа.
//!
//! База — каталог `ib` рядом с программой: `main.cfe` — редактируемая конфигурация, `db.cfe` — конфигурация
//! БД, нет файлов — нет расширения. Файлы-флаги там же включают сбои.
use std::path::{Path, PathBuf};
use std::process::exit;
use std::thread::sleep;
use std::time::Duration;
use std::{env, fs, io::Write};

struct Ib(PathBuf);
impl Ib {
    fn at(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    fn flag(&self, name: &str) -> bool {
        self.at(name).exists()
    }
    fn copy(&self, from: impl AsRef<Path>, to: impl AsRef<Path>) -> i32 {
        let ok = fs::copy(self.0.join(from), self.0.join(to)).is_ok();
        if ok {
            0
        } else {
            255
        }
    }
    fn delete(&self) -> i32 {
        for f in ["main.cfe", "db.cfe"] {
            let _ = fs::remove_file(self.at(f));
        }
        0
    }
    fn update(&self) -> i32 {
        // Долгое обновление: ждёт, пока тест не уберёт флаг.
        for _ in 0..600 {
            if !self.flag("wait") {
                break;
            }
            sleep(Duration::from_millis(50));
        }
        if self.flag("lose") {
            return 0;
        }
        self.copy("main.cfe", "db.cfe")
    }
}

fn main() {
    let exe = env::current_exe().unwrap();
    let ib = Ib(exe.with_file_name("ib"));
    let args: Vec<String> = env::args().skip(1).collect();
    let mut log = fs::File::options().create(true).append(true).open(ib.at("log")).unwrap();
    writeln!(log, "{}", args.join(" ")).unwrap();
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    exit(match exe.file_stem().unwrap().to_str().unwrap() {
        "ibcmd" => ibcmd(&ib, &a),
        "1cv8" => designer(&ib, &a),
        "rac" => rac(&ib, &a),
        "ras" => ras(&ib, &a),
        n => panic!("неизвестное имя {n}"),
    });
}

fn ibcmd(ib: &Ib, a: &[&str]) -> i32 {
    let last = a.last().copied().unwrap_or_default();
    match a {
        ["--version", ..] => println!("8.3.27.1"),
        ["infobase", "create", ..] => {}
        ["infobase", "dump", ..] => return dump(ib, last),
        ["config", "extension", "list", ..] if ib.flag("main.cfe") => println!("name : \"Тест\""),
        ["config", "extension", "list", ..] => {}
        ["config", "extension", "delete", ..] => return ib.delete(),
        ["config", "save", ..] => return ib.copy(if a.contains(&"--db") { "db.cfe" } else { "main.cfe" }, last),
        ["config", "import", ..] => return ib.copy(Path::new(last).join("built.cfe"), "main.cfe"),
        ["config", "load", ..] => {
            ib.copy(last, "main.cfe");
            return if ib.flag("fail-load") { 255 } else { 0 };
        }
        ["config", "reset", ..] if ib.flag("fail-reset") => return 255,
        ["config", "reset", ..] => return ib.copy("db.cfe", "main.cfe"),
        ["config", "apply", ..] if ib.flag("fail-apply") => {
            println!("нет объекта");
            return 255;
        }
        ["config", "apply", ..] if ib.flag("structure") && !a.contains(&"--force") => {
            println!("Объект удален: Справочник.Товары");
            return 102;
        }
        ["config", "apply", ..] => return ib.update(),
        _ => return 1,
    }
    0
}

fn dump(ib: &Ib, to: &str) -> i32 {
    fs::write(to, "часть").unwrap();
    if ib.flag("fail-dump") {
        return 1;
    }
    ib.copy("db.cfe", to)
}

/// Структуру меняет без вопросов, журнал пишет в файл `/Out`, на флаг `hang` зависает.
fn designer(ib: &Ib, a: &[&str]) -> i32 {
    let value = |key: &str| a.iter().position(|x| *x == key).and_then(|i| a.get(i + 1)).copied();
    let out = |s: &str| fs::write(value("/Out").unwrap(), format!("\u{feff}{s}\r\n")).unwrap();
    if a[0] != "DESIGNER" {
        return 9;
    }
    if value("/P") != Some("secret") {
        out("Пользователь ИБ не идентифицирован");
        return 1;
    }
    let props = fs::read_to_string(ib.at("rac")).unwrap_or_default();
    let prop = |k: &str| {
        props
            .lines()
            .find_map(|l| l.strip_prefix(k)?.trim().strip_prefix(": ").map(String::from))
    };
    if prop("sessions-deny").as_deref() == Some("on") && prop("permission-code").as_deref() != value("/UC") {
        out("Начало сеанса с информационной базой запрещено");
        return 1;
    }
    if ib.flag("hang") {
        sleep(Duration::from_secs(30));
    }
    if let Some(to) = value("/DumpIB") {
        return dump(ib, to);
    }
    if let Some(to) = value("/DumpDBCfg") {
        return ib.copy("db.cfe", to);
    }
    if let Some(to) = value("/DumpCfg") {
        return ib.copy("main.cfe", to);
    }
    if let Some(from) = value("/LoadCfg") {
        return ib.copy(from, "main.cfe");
    }
    if a.contains(&"/DumpDBCfgList") {
        if ib.flag("main.cfe") {
            out("Тест");
        }
    } else if a.contains(&"/UpdateDBCfg") {
        if ib.flag("fail-apply") {
            out("Ошибка блокировки");
            return 1;
        }
        // Динамическое обновление сеансы не мешают, а флаг `static` делает его невозможным.
        let busy = !fs::read_to_string(ib.at("sessions")).unwrap_or_default().is_empty();
        if busy && a.contains(&"-Dynamic+") && ib.flag("static") {
            return 0;
        }
        if busy && !a.contains(&"-Dynamic+") {
            out("Ошибка исключительной блокировки информационной базы");
            return 1;
        }
        return ib.update();
    } else if a.contains(&"/RollbackCfg") {
        return if ib.flag("fail-reset") { 1 } else { ib.copy("db.cfe", "main.cfe") };
    } else if a.contains(&"/DeleteCfg") {
        return ib.delete();
    } else {
        return 1;
    }
    0
}

/// Запреты хранит в файле `rac`, сеансы — в `sessions`, в том же виде, в каком выводит.
fn rac(ib: &Ib, a: &[&str]) -> i32 {
    let print = |f: &str| print!("{}", fs::read_to_string(ib.at(f)).unwrap_or_default());
    match a[1..] {
        ["cluster", "list", ..] => println!("cluster : c1\nname : \"Кластер\"\n"),
        ["infobase", "summary", "list", ..] => println!("infobase : i0\nname : other\n\ninfobase : i1\nname : \"База\"\n"),
        ["infobase", "info", ..] => print("rac"),
        ["infobase", "update", ..] => {
            if ib.flag("fail-restore") && a.contains(&"--sessions-deny=off") {
                eprintln!("Недостаточно прав");
                return 255;
            }
            let mut text = String::new();
            for l in fs::read_to_string(ib.at("rac")).unwrap().lines() {
                let key = l.split(':').next().unwrap().trim();
                let new = a.iter().find_map(|x| x.strip_prefix(&format!("--{key}=")));
                text += &new.map_or(format!("{l}\n"), |v| format!("{key} : {v}\n"));
            }
            fs::write(ib.at("rac"), text).unwrap();
        }
        ["session", "list", ..] => print("sessions"),
        ["session", "terminate", ..] => fs::write(ib.at("sessions"), "").unwrap(),
        _ => return 255,
    }
    0
}

/// Слушает порт, пока его не остановят.
fn ras(ib: &Ib, a: &[&str]) -> i32 {
    if ib.flag("no-ras") {
        return 1;
    }
    let port = a.iter().find_map(|x| x.strip_prefix("--port=")).unwrap();
    let listener = std::net::TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
    listener.incoming().for_each(drop);
    0
}
