//! Подставная платформа `examples/fake1c.rs` и её «база» — два файла в каталоге `ib`.
use super::{Dir, COMMON_PATH};
use std::env::consts::EXE_SUFFIX;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

pub struct Base(pub Dir);
impl Base {
    /// `a.cfe` — старая версия, `b.cfe` — новая; в базе то, что указано в `installed`.
    pub fn new(name: &str, installed: Option<&str>) -> Base {
        let d = Dir::new(name);
        d.ok(&["modules", "a.cfe", "m"]);
        fs::write(d.0.join("m").join(COMMON_PATH), "// новый").unwrap();
        d.ok(&["patch", "a.cfe", "--from", "m", "--out", "b.cfe"]);
        let bin = Path::new(env!("CARGO_BIN_EXE_v8tool")).with_file_name("examples");
        let fake = bin.join(format!("fake1c{EXE_SUFFIX}"));
        for name in ["ibcmd", "1cv8", "rac", "ras"] {
            let to = d.0.join(format!("{name}{EXE_SUFFIX}"));
            // macOS проверяет каждый новый исполняемый файл при первом запуске, поэтому лучше ссылка.
            if fs::hard_link(&fake, &to).is_err() {
                fs::copy(&fake, &to).unwrap();
            }
        }
        fs::create_dir(d.0.join("ib")).unwrap();
        let b = Base(d);
        if let Some(f) = installed {
            b.put(f, "main.cfe");
            b.put(f, "db.cfe");
        }
        b
    }
    pub fn program(&self, name: &str) -> PathBuf {
        self.0 .0.join(format!("{name}{EXE_SUFFIX}"))
    }
    pub fn unflag(&self, name: &str) {
        fs::remove_file(self.0 .0.join("ib").join(name)).unwrap();
    }
    pub fn log(&self) -> String {
        fs::read_to_string(self.0 .0.join("ib/log")).unwrap_or_default()
    }
    pub fn put(&self, from: &str, to: &str) {
        fs::copy(self.0 .0.join(from), self.0 .0.join("ib").join(to)).unwrap();
    }
    pub fn flag(&self, name: &str) {
        fs::write(self.0 .0.join("ib").join(name), "").unwrap();
    }
    pub fn apply(&self, more: &[&str]) -> (Option<i32>, String) {
        let ibcmd = self.program("ibcmd");
        let mut args = vec!["apply", "b.cfe", "--backup", "bak", "--ibcmd", ibcmd.to_str().unwrap()];
        args.extend(more);
        args.extend(["--", "--db-path=/ib", "--password=secret"]);
        let Output { status, stdout, stderr } = self.0.run(&args);
        let out = String::from_utf8([stdout, stderr].concat()).unwrap();
        assert!(!out.contains("secret"), "пароль попал в вывод: {out}");
        (status.code(), out)
    }
    /// То же через Конфигуратор; пароль приходит из окружения.
    pub fn designer(&self, password: &str, more: &[&str]) -> (Option<i32>, String) {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_v8tool"))
            .args(["apply", "b.cfe", "--backup", "bak", "--designer"])
            .arg(self.program("1cv8"))
            .args(more)
            .args(["--", "/S", "сервер\\база", "/N", "Админ"])
            .env("V8TOOL_PASSWORD", password)
            .current_dir(&self.0 .0)
            .output()
            .unwrap();
        let out = String::from_utf8([o.stdout, o.stderr].concat()).unwrap();
        assert!(!out.contains("secret"), "пароль попал в вывод: {out}");
        (o.status.code(), out)
    }
    /// Заменяет b.cfe сборкой, в которой у записи `entry` текст `from` заменён на `to`.
    pub fn edit(&self, entry: &str, from: &str, to: &str) {
        let d = &self.0;
        let _ = fs::remove_dir_all(d.0.join("u")); // остаётся от прошлой правки
        d.ok(&["unpack", "a.cfe", "u"]);
        let text = d.read(&format!("u/{entry}"));
        assert!(text.contains(from), "{text}");
        fs::write(d.0.join("u").join(entry), text.replace(from, to)).unwrap();
        fs::remove_file(d.0.join("b.cfe")).unwrap();
        d.ok(&["pack", "u", "b.cfe"]);
    }
    /// Обе конфигурации базы совпадают с файлом.
    pub fn holds(&self, file: &str) -> bool {
        let read = |p: &str| fs::read(self.0 .0.join(p)).unwrap();
        read("ib/main.cfe") == read(file) && read("ib/db.cfe") == read(file)
    }
    pub fn exists(&self, p: &str) -> bool {
        self.0 .0.join(p).exists()
    }
    pub fn changed(&self) -> bool {
        self.log().contains("config load")
    }
}
