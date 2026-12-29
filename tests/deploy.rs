//! Выкладка по настройкам с подставной платформой.
mod common;
use common::base::Base;
use common::{CATALOG, ROOT};
use serde_json::Value;
use std::fs;
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::Duration;

const FREE: &str = "infobase : i1\nname : \"База\"\nsessions-deny : off\nscheduled-jobs-deny : on\ndenied-from : \n\
    denied-to : \ndenied-message : \"Было: так\"\ndenied-parameter : \npermission-code : старый\n";

/// Серверная база через Конфигуратор и rac.
const SERVER: &str = "connection: { server: 'сервер', base: 'база' }\n    user: Админ\n    files: [Тест]\n";

struct Lab(Base);
impl Lab {
    fn new(name: &str, target: &str) -> Lab {
        let b = Base::new(name, Some("a.cfe"));
        fs::write(b.0 .0.join("ib/rac"), FREE).unwrap();
        let l = Lab(b);
        l.settings(target);
        l
    }
    fn file(name: &str, more: &str) -> Lab {
        let l = Lab::new(name, "");
        l.settings(&format!(
            "connection: {{ file: '{}' }}\n    files: [Другое, Тест]\n{more}",
            l.path("base")
        ));
        l
    }
    fn path(&self, p: &str) -> String {
        self.0 .0 .0.join(p).display().to_string()
    }
    fn settings(&self, target: &str) {
        fs::write(self.path("v8tool.yml"), format!("targets:\n  t:\n    {target}")).unwrap();
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_v8tool"));
        c.args(args).current_dir(&self.0 .0 .0).env("V8TOOL_PASSWORD", "secret");
        c.env("V8TOOL_STATE", self.path("state"));
        for (var, p) in [("V8TOOL_IBCMD", "ibcmd"), ("V8TOOL_DESIGNER", "1cv8"), ("V8TOOL_RAC", "rac")] {
            c.env(var, self.0.program(p));
        }
        c
    }
    fn run(&self, args: &[&str]) -> (i32, String) {
        let o = self.command(args).output().unwrap();
        let out = String::from_utf8([o.stdout, o.stderr].concat()).unwrap();
        assert!(!out.contains("secret"), "пароль попал в вывод: {out}");
        (o.status.code().unwrap(), out)
    }
    fn plan(&self) -> (i32, String) {
        self.run(&["plan", "--target", "t", "b.cfe", "--out", "plan.json"])
    }
    fn deploy(&self, more: &[&str]) -> (i32, String) {
        self.run(&[&["deploy", "--target", "t", "b.cfe"], more].concat())
    }
    fn spawn(&self) -> Child {
        let mut c = self.command(&["deploy", "--target", "t", "b.cfe"]);
        c.stdout(Stdio::piped()).spawn().unwrap()
    }
    fn status(&self) -> Value {
        let o = self.command(&["status", "--target", "t", "--json"]).output().unwrap();
        serde_json::from_slice(&o.stdout).unwrap()
    }
    fn wait(&self, what: &str, ready: impl Fn(&Value) -> bool) -> Value {
        for _ in 0..200 {
            let s = self.status();
            if ready(&s) {
                return s;
            }
            sleep(Duration::from_millis(100));
        }
        panic!("не дождались: {what}; {}", self.status());
    }
    fn rac(&self) -> String {
        // Пробелы и кавычки в выводе rac значения не имеют.
        fs::read_to_string(self.path("ib/rac"))
            .unwrap()
            .replace('"', "")
            .replace(" \n", "\n")
    }
    fn free(&self) -> bool {
        self.rac() == FREE.replace('"', "").replace(" \n", "\n")
    }
}

#[test]
fn plan_codes_and_deploy() {
    let l = Lab::file("deploy-plan", "");
    let (code, out) = l.plan();
    assert_eq!(code, 3, "{out}");
    let plan: Value = serde_json::from_str(&l.0 .0.read("plan.json")).unwrap();
    assert!(plan["code"] == 3 && plan["items"][0]["name"] == "Тест", "{plan}");
    assert!(!l.0.changed());
    let (code, out) = l.deploy(&["--plan", "plan.json"]);
    assert!(code == 0 && l.0.holds("b.cfe") && out.contains("Готово"), "{out}");
    assert_eq!(l.deploy(&["--plan", "plan.json"]).0, 0, "повтор задания");
    assert_eq!(l.plan().0, 0);
    assert!(l.0.log().matches("config load").count() == 1);
    let run = fs::read_dir(l.path("state")).unwrap().next().unwrap().unwrap().path().join("runs");
    let mut runs: Vec<_> = fs::read_dir(run).unwrap().map(|e| e.unwrap().path()).collect();
    runs.sort_by_key(|p| fs::metadata(p.join("job.json")).unwrap().modified().unwrap());
    let run = &runs[0];
    let s: Value = serde_json::from_slice(&fs::read(run.join("state.json")).unwrap()).unwrap();
    assert!(s["code"] == 0 && s["installed"][0] == "Тест", "{s}");
    assert_eq!(l.status()["running"], false);
    assert_eq!(
        fs::read(run.join("install-0/before.cfe")).unwrap(),
        fs::read(l.path("a.cfe")).unwrap()
    );
    let job = fs::read_to_string(run.join("job.json")).unwrap();
    assert!(!job.contains("secret"));
}

#[test]
fn stale_plan_and_foreign_files_are_rejected() {
    let l = Lab::file("deploy-stale", "");
    l.0.edit(ROOT, "1.2.3", "1.2.4");
    fs::rename(l.path("b.cfe"), l.path("c.cfe")).unwrap();
    fs::copy(l.path("c.cfe"), l.path("b.cfe")).unwrap();
    l.0 .0.ok(&["patch", "a.cfe", "--from", "m", "--out", "b2.cfe"]);
    fs::copy(l.path("b2.cfe"), l.path("b.cfe")).unwrap();
    assert_eq!(l.plan().0, 3);
    let (code, out) = l.run(&["deploy", "--target", "t", "c.cfe", "--plan", "plan.json"]);
    assert!(code == 2 && out.contains("для других файлов"), "{out}");
    l.0.put("c.cfe", "main.cfe");
    l.0.put("c.cfe", "db.cfe");
    let (code, out) = l.deploy(&["--plan", "plan.json"]);
    assert!(code == 2 && out.contains("база изменилась") && l.0.holds("c.cfe"), "{out}");
    l.settings(&format!("connection: {{ file: '{}' }}\n    files: [Другое]\n", l.path("base")));
    let (code, out) = l.plan();
    assert!(code == 2 && out.contains("нет в списке files"), "{out}");
}

#[test]
fn structure_needs_plan_consent_and_backup() {
    let l = Lab::file("deploy-structure", "");
    l.0.edit(CATALOG, "Товары", "Товары2");
    assert_eq!(l.plan().0, 4);
    let (code, out) = l.deploy(&["--plan", "plan.json"]);
    assert!(code == 4 && !l.0.changed(), "{out}");
    assert_eq!(l.deploy(&["--approve-restructure"]).0, 2, "согласие без плана");
    let approve = ["--plan", "plan.json", "--approve-restructure"];
    let (code, out) = l.deploy(&approve);
    assert!(code == 2 && out.contains("--no-backup") && !l.0.changed(), "{out}");

    let base = l.path("base");
    let with = |more: &str| l.settings(&format!("connection: {{ file: '{base}' }}\n    files: [Тест]\n    {more}\n"));
    with("backup: { command: 'exit 3' }");
    let (code, out) = l.deploy(&approve);
    assert!(code == 2 && out.contains("копия не сделана") && !l.0.changed(), "{out}");
    with("restructure: deny");
    assert_eq!(l.deploy(&approve).0, 4);
    assert!(!l.0.changed());
    let echo = if cfg!(windows) {
        "echo %V8TOOL_TARGET%-%V8TOOL_STRUCTURAL%> hook.txt"
    } else {
        "echo $V8TOOL_TARGET-$V8TOOL_STRUCTURAL > hook.txt"
    };
    with(&format!("backup: {{ command: '{echo}' }}"));
    let (code, out) = l.deploy(&approve);
    assert!(code == 0 && l.0.holds("b.cfe"), "{out}");
    assert_eq!(l.0 .0.read("hook.txt").trim(), "t-1");
}

#[test]
fn update_survives_the_parent_and_can_be_joined() {
    let l = Lab::file("deploy-detach", "");
    l.0.flag("wait");
    let mut first = l.spawn();
    l.wait("установка", |s| s["touched"] == true);
    first.kill().unwrap();
    first.wait().unwrap();
    let s = l.status();
    assert!(s["running"] == true && s["needs_human"] == false, "{s}");
    let (code, out) = l.run(&["deploy", "--target", "t", "a.cfe"]);
    assert!(code == 2 && out.contains("другое задание"), "{out}");
    let second = l.spawn();
    sleep(Duration::from_millis(500));
    l.0.unflag("wait");
    let o = second.wait_with_output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        o.status.success() && out.contains("присоединяюсь") && out.contains("Готово"),
        "{out}"
    );
    assert!(l.0.holds("b.cfe"));
    assert_eq!(l.0.log().matches("config apply").count(), 1);
}

#[test]
fn killed_update_blocks_the_next_one() {
    let l = Lab::file("deploy-killed", "");
    l.0.flag("wait");
    let parent = l.spawn();
    let pid = l.wait("установка", |s| s["touched"] == true)["pid"].to_string();
    // Ждём сам вызов обновления: до него остановка ничего не доказывает.
    while !l.0.log().contains("config apply") {
        sleep(Duration::from_millis(50));
    }
    let kill = if cfg!(windows) {
        vec!["taskkill", "/F", "/PID"]
    } else {
        vec!["kill", "-9"]
    };
    assert!(Command::new(kill[0]).args(&kill[1..]).arg(&pid).status().unwrap().success());
    assert_eq!(parent.wait_with_output().unwrap().status.code(), Some(5));
    l.0.unflag("wait");
    let (code, out) = l.deploy(&[]);
    assert!(code == 5 && out.contains("--resolved"), "{out}");
    assert_eq!(l.run(&["status", "--target", "t"]).0, 5);
    assert_eq!(l.run(&["status", "--target", "t", "--resolved"]).0, 0);
    // Подставная платформа могла дописать базу и после гибели v8tool — возвращаем исходное.
    sleep(Duration::from_millis(300));
    l.0.put("a.cfe", "main.cfe");
    l.0.put("a.cfe", "db.cfe");
    assert_eq!(l.deploy(&[]).0, 0);
}

#[test]
fn server_base_is_locked_and_returned() {
    let sessions = "    sessions: { ras: 'h:1545', open: terminate, message: 'Обновление' }\n    after: [{ command: 'exit 0' }]\n";
    let l = Lab::new("deploy-rac", &format!("{SERVER}{sessions}"));
    fs::write(
        l.path("ib/sessions"),
        "session : s1\nuser-name : \"Иванов\"\napp-id : 1CV8C\nhost : pc\n",
    )
    .unwrap();
    let (code, out) = l.deploy(&[]);
    assert!(code == 0 && l.0.holds("b.cfe") && out.contains("Иванов"), "{out}");
    assert!(l.free(), "{}", l.rac());
    let log = l.0.log();
    assert!(
        log.contains("--scheduled-jobs-deny=on") && log.contains("/UC") && log.contains("--session=s1"),
        "{log}"
    );
    let ran = log.lines().find(|x| x.contains("/UpdateDBCfg")).unwrap();
    assert!(ran.contains("/S сервер\\база /N Админ") && ran.contains("/UC"), "{ran}");
    // Повтор ничего не меняет, поэтому сеансы не трогает.
    let before = l.0.log().matches("infobase update").count();
    assert_eq!(l.deploy(&[]).0, 0);
    assert_eq!(l.0.log().matches("infobase update").count(), before);
}

#[test]
fn open_sessions_stop_the_update_by_default() {
    let l = Lab::new("deploy-busy", &format!("{SERVER}    sessions: {{ ras: h }}\n"));
    fs::write(l.path("ib/sessions"), "session : s1\nuser-name : Иванов\n").unwrap();
    let (code, out) = l.deploy(&[]);
    assert!(
        code == 2 && out.contains("Иванов") && !l.0.log().contains("/LoadCfg") && l.free(),
        "{out}"
    );
}

#[test]
fn base_locked_before_stays_locked() {
    let l = Lab::new("deploy-was-locked", &format!("{SERVER}    sessions: {{ ras: h }}\n"));
    let locked = FREE.replace("sessions-deny : off", "sessions-deny : on");
    fs::write(l.path("ib/rac"), &locked).unwrap();
    let (code, out) = l.deploy(&[]);
    assert!(code == 0 && l.0.holds("b.cfe"), "{out}");
    assert_eq!(l.rac(), locked.replace('"', "").replace(" \n", "\n"));
}

#[test]
fn unknown_state_keeps_the_base_closed() {
    let l = Lab::new("deploy-unknown", &format!("{SERVER}    sessions: {{ ras: h }}\n"));
    l.0.flag("fail-apply");
    l.0.flag("fail-reset");
    let (code, out) = l.deploy(&[]);
    assert!(code == 5 && l.rac().contains("sessions-deny : on"), "{out}");
    assert_eq!(l.deploy(&[]).0, 5);
    let (code, out) = l.run(&["status", "--target", "t", "--resolved"]);
    assert!(code == 0 && l.free(), "{out}");
}

#[test]
fn unfinished_steps_have_their_own_code() {
    let l = Lab::new(
        "deploy-after",
        &format!("{SERVER}    sessions: {{ ras: h }}\n    after: [{{ command: 'exit 1' }}]\n"),
    );
    let (code, out) = l.deploy(&[]);
    assert!(code == 6 && l.0.holds("b.cfe") && l.free(), "{out}");
    // Запреты не вернулись: следующее обновление приняло бы их за исходные, поэтому ждёт человека.
    let l = Lab::new("deploy-restore", &format!("{SERVER}    sessions: {{ ras: h }}\n"));
    l.0.flag("fail-restore");
    assert_eq!(l.deploy(&[]).0, 6);
    assert_eq!(l.deploy(&[]).0, 5);
    l.0.unflag("fail-restore");
    assert_eq!(l.run(&["status", "--target", "t", "--resolved"]).0, 0);
    assert!(l.free() && l.deploy(&[]).0 == 0);
}

#[test]
fn build_writes_manifest_and_cleans_up() {
    let l = Lab::file("build", "");
    fs::create_dir(l.path("src")).unwrap();
    let xml = "<Name>Тест</Name><ConfigurationExtensionPurpose>AddOn</ConfigurationExtensionPurpose>";
    fs::write(l.path("src/Configuration.xml"), xml).unwrap();
    fs::copy(l.path("a.cfe"), l.path("src/built.cfe")).unwrap();
    let (code, out) = l.run(&["build", "--src", "src", "--out", "out.cfe"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(fs::read(l.path("out.cfe")).unwrap(), fs::read(l.path("a.cfe")).unwrap());
    let m: Value = serde_json::from_str(&l.0 .0.read("out.cfe.json")).unwrap();
    assert!(m["name"] == "Тест" && m["version"] == "1.2.3" && m["platform"] == "8.3.27.1", "{m}");
    let names = fs::read_dir(&l.0 .0 .0)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap());
    assert!(names.into_iter().all(|n| !n.starts_with(".v8tool")));
    assert_eq!(l.run(&["build", "--src", "src", "--out", "out.cf"]).0, 2);
}

#[test]
fn status_at_the_same_moment_does_not_break_other_commands() {
    let l = Lab::file("deploy-brief-lock", "");
    assert_eq!(l.plan().0, 3);
    let slot = fs::read_dir(l.path("state")).unwrap().next().unwrap().unwrap().path();
    let lock = fs::File::options().write(true).open(slot.join("lock")).unwrap();
    for plan in [true, false] {
        lock.lock().unwrap();
        let (code, out) = std::thread::scope(|s| {
            let command = s.spawn(|| if plan { l.plan() } else { l.deploy(&[]) });
            sleep(Duration::from_millis(400));
            lock.unlock().unwrap();
            command.join().unwrap()
        });
        assert_eq!(code, if plan { 3 } else { 0 }, "{out}");
    }
}

#[test]
fn bases_are_listed_through_a_temporary_ras() {
    let l = Lab::file("bases", "");
    let (code, out) = l.run(&["bases", "--agent", "srv:1540", "--json"]);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(code, 0);
    assert_eq!((&v["bases"][0]["name"], &v["bases"][1]["name"]), (&"other".into(), &"База".into()));
    // Временный ras запущен для нашего агента и остановлен вместе с командой.
    let log = l.0.log();
    let run = log.lines().find(|x| x.starts_with("cluster --port=")).unwrap();
    let port = run.strip_prefix("cluster --port=").unwrap().strip_suffix(" srv:1540").unwrap();
    assert!(std::net::TcpStream::connect(format!("127.0.0.1:{port}")).is_err());
    l.0.flag("no-ras");
    let (code, out) = l.run(&["bases"]);
    assert!(code == 2 && out.contains("ras завершился"), "{out}");
}

#[test]
fn whole_base_is_dumped_before_the_update() {
    let l = Lab::new("deploy-dt", "");
    let settings = |always| {
        l.settings(&format!(
            "{SERVER}    sessions: {{ agent: 'srv:1540' }}\n    backup: {{ dt: '{}', always: {always} }}\n",
            l.path("копии")
        ))
    };
    let dumps = || fs::read_dir(l.path("копии")).map_or(0, |d| d.count());
    settings(true);
    l.0.flag("fail-dump");
    let (code, out) = l.deploy(&[]);
    assert!(
        code == 2 && out.contains("копия не сделана") && !l.0.log().contains("/LoadCfg") && l.free(),
        "{out}"
    );
    assert_eq!(dumps(), 0, "неполная выгрузка осталась");
    l.0.unflag("fail-dump");
    let (code, out) = l.deploy(&[]);
    assert!(code == 0 && l.0.holds("b.cfe") && l.free(), "{out}");
    // Копия снята до загрузки, при запрещённых сеансах.
    let copy = l.status()["backup"].as_str().unwrap().to_string();
    assert_eq!(fs::read(&copy).unwrap(), fs::read(l.path("a.cfe")).unwrap());
    let log = l.0.log();
    let dump = log.lines().rfind(|x| x.contains("/DumpIB")).unwrap();
    assert!(dump.contains("/UC"), "{dump}");
    // Структура не меняется: без always копия не нужна, а --no-backup сильнее always.
    for (always, more) in [(false, &[][..]), (true, &["--no-backup"][..])] {
        l.0.put("a.cfe", "main.cfe");
        l.0.put("a.cfe", "db.cfe");
        settings(always);
        assert_eq!(l.deploy(more).0, 0);
        assert_eq!(dumps(), 1);
    }
}

#[test]
fn part_of_a_plan_can_be_installed() {
    let l = Lab::file("deploy-part", "");
    let (code, out) = l.run(&["plan", "--target", "t", "b.cfe", "--out", "plan.json"]);
    assert_eq!(code, 3, "{out}");
    // Второе расширение из плана в обновление не берём.
    let mut plan: Value = serde_json::from_str(&l.0 .0.read("plan.json")).unwrap();
    let mut other = plan["items"][0].clone();
    other["name"] = "Другое".into();
    other["sha256"] = "00".into();
    other["installed"] = "00".into();
    plan["items"].as_array_mut().unwrap().insert(0, other);
    fs::write(l.path("plan.json"), plan.to_string()).unwrap();
    let (code, out) = l.deploy(&["--plan", "plan.json"]);
    assert!(code == 0 && l.0.holds("b.cfe"), "{out}");
}

#[test]
fn running_update_can_be_followed() {
    let l = Lab::file("deploy-follow", "");
    assert_eq!(l.run(&["status", "--target", "t", "--follow"]).0, 2);
    l.0.flag("wait");
    l.0.flag("lose");
    let first = l.spawn();
    l.wait("установка", |s| s["touched"] == true);
    let (code, out) = std::thread::scope(|s| {
        let follow = s.spawn(|| l.run(&["status", "--target", "t", "--follow"]));
        sleep(Duration::from_millis(400));
        l.0.unflag("wait");
        follow.join().unwrap()
    });
    assert_eq!(first.wait_with_output().unwrap().status.code(), Some(code));
    assert!(code == 2 && out.contains("[") && out.contains("прежняя конфигурация"), "{out}");
}

#[test]
fn dynamic_update_leaves_sessions_alone() {
    let l = Lab::new(
        "deploy-dynamic",
        &format!("{SERVER}    sessions: {{ ras: h }}\n    backup: {{ dt: '/нет/такого', always: true }}\n"),
    );
    let session = "session : s1\nuser-name : Иванов\n";
    fs::write(l.path("ib/sessions"), session).unwrap();
    // Платформа не смогла обновить динамически: открытые сеансы остаются, конфигурация прежняя.
    l.0.flag("static");
    let (code, out) = l.deploy(&["--dynamic"]);
    assert!(
        code == 2 && out.contains("не смогла") && out.contains("прежняя") && l.0.holds("a.cfe"),
        "{out}"
    );
    l.0.unflag("static");
    let (code, out) = l.deploy(&["--dynamic"]);
    assert!(code == 0 && l.0.holds("b.cfe") && out.contains("пропущена"), "{out}");
    assert_eq!(fs::read_to_string(l.path("ib/sessions")).unwrap(), session);
    let log = l.0.log();
    assert!(
        l.free() && !log.contains("infobase update") && !log.contains("session terminate"),
        "{log}"
    );
    // Меняется структура: отказ до загрузки в базу.
    l.0.put("a.cfe", "main.cfe");
    l.0.put("a.cfe", "db.cfe");
    l.0.edit(CATALOG, "Товары", "Товары2");
    let before = l.0.log().matches("/LoadCfg").count();
    let (code, out) = l.deploy(&["--dynamic"]);
    assert!(code == 2 && out.contains("динамически") && l.0.holds("a.cfe"), "{out}");
    assert_eq!(l.0.log().matches("/LoadCfg").count(), before);
}

#[test]
fn settings_are_shown_as_written() {
    let l = Lab::new("config", SERVER);
    let (code, out) = l.run(&["config", "--config", &l.path("v8tool.yml")]);
    assert_eq!(code, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let target = v["targets"].as_object().unwrap().values().next().unwrap();
    assert_eq!(target["files"][0], "Тест");
    assert!(target.get("timeout_minutes").is_none(), "значений по умолчанию в файле нет: {out}");
    fs::write(l.path("v8tool.yml"), "targets: { a: { files: [x] } }").unwrap();
    assert_eq!(l.run(&["config", "--config", &l.path("v8tool.yml")]).0, 2);
}
