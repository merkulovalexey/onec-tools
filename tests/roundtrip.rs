//! Сквозные проверки на синтетическом расширении: реальные .cfe в репозиторий не кладём.
use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use v8tool::cffile::{sha1_base64, CfFile, BOM};
use v8tool::container::{to_vec, Container, Entry, Width};
use v8tool::deflate::deflate;

const ROOT: &str = "11111111-1111-1111-1111-111111111111";
const CFG: &str = "22222222-2222-2222-2222-222222222222";
const MODULE: &str = "33333333-3333-3333-3333-333333333333";
const CATALOG: &str = "44444444-4444-4444-4444-444444444444";
const FORM: &str = "55555555-5555-5555-5555-555555555555";
const COMMAND: &str = "66666666-6666-6666-6666-666666666666";

fn entry(name: &str, data: Vec<u8>) -> Entry<'static> {
    let mut h = vec![0u8; 20];
    h.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    h.extend([0; 4]);
    Entry {
        name: name.into(),
        header: h.into(),
        data: Cow::Owned(data),
    }
}

fn container(entries: Vec<Entry<'static>>) -> Vec<u8> {
    let header = [&[0xff, 0xff, 0xff, 0x7f, 0, 2, 0, 0][..], &[0; 8]].concat();
    to_vec(&Container {
        width: Width::W32,
        header,
        entries,
        end: 0,
    })
    .unwrap()
}

fn text_module(t: &str) -> Vec<u8> {
    container(vec![
        entry("info", b"{3,1,0,\"\",0}".to_vec()),
        entry("text", format!("{BOM}{t}").into_bytes()),
    ])
}

fn extension() -> Vec<u8> {
    let root = format!(
        "{BOM}{{2,{{{ROOT}}},1,{{9cd510cd-abfc-11d4-9434-004095e12fc7,{{1,{{0,{{3,{{1,0,{CFG}}},\"Тест\",{{0}}}},\"\",\"1.2.3\"}},2,\
         {{0fe48980-252d-11d6-a3c7-0050bae0a776,1,{MODULE}}},{{cf4abea6-37b2-11d4-940f-008048da11f9,1,{CATALOG}}}}}}}}}"
    );
    let catalog = format!(
        "{BOM}{{1,{{0,0,{CATALOG}}},\"Товары\",{{{{1,0,{COMMAND}}},\"Печать\"}},{{fdf816d2-1ead-11d5-b975-0050bae0a95d,1,{FORM}}}}}"
    );
    let parts = vec![
        (ROOT.to_string(), root.into_bytes()),
        (MODULE.to_string(), format!("{BOM}{{1,{{1,0,{MODULE}}},\"Общий\"}}").into_bytes()),
        (format!("{MODULE}.0"), text_module("Процедура А()\r\nКонецПроцедуры\r\n")),
        (CATALOG.to_string(), catalog.into_bytes()),
        (format!("{CATALOG}.3"), format!("{BOM}// сырой текст").into_bytes()),
        (format!("{COMMAND}.2"), text_module("// команда")),
        (
            FORM.to_string(),
            format!("{BOM}{{1,{{1,0,{FORM}}},\"ФормаЭлемента\"}}").into_bytes(),
        ),
        (
            format!("{FORM}.0"),
            format!("{BOM}{{4,{{50,\"}}\"}},\"Сообщить(\"\"раз\"\");\",{{1}}}}").into_bytes(),
        ),
    ];
    let mut entries: Vec<_> = parts.into_iter().map(|(n, d)| entry(&n, deflate(&d).unwrap())).collect();
    let list: String = entries
        .iter()
        .map(|e| format!(",\"{}\",{}", e.name, sha1_base64(&e.data)))
        .collect();
    let info = format!("{BOM}{{0,{{2,{ROOT},AAAA}},{{{}{list}}}}}", entries.len());
    entries.push(entry("configinfo", deflate(info.as_bytes()).unwrap()));
    container(entries)
}

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("v8tool-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.cfe"), extension()).unwrap();
        Dir(d)
    }
    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_v8tool"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(
            o.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }
    fn read(&self, p: &str) -> String {
        fs::read_to_string(self.0.join(p)).unwrap()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const FORM_PATH: &str = "Catalogs/Товары/Forms/ФормаЭлемента/Ext/Form/Module.bsl";
const COMMON_PATH: &str = "CommonModules/Общий/Ext/Module.bsl";
const RAW_PATH: &str = "Catalogs/Товары/Ext/ManagerModule.bsl";
const COMMAND_PATH: &str = "Catalogs/Товары/Commands/Печать/Ext/CommandModule.bsl";

#[test]
fn info_verify_modules() {
    let d = Dir::new("info");
    let i = d.ok(&["info", "a.cfe"]);
    assert!(i.contains("Тест") && i.contains("1.2.3") && i.contains("расширение"), "{i}");
    d.ok(&["verify", "a.cfe"]);
    d.ok(&["modules", "a.cfe", "m"]);
    assert_eq!(d.read(&format!("m/{FORM_PATH}")), format!("{BOM}Сообщить(\"раз\");"));
    assert_eq!(d.read(&format!("m/{COMMAND_PATH}")), format!("{BOM}// команда"));
    assert_eq!(d.read(&format!("m/{RAW_PATH}")), format!("{BOM}// сырой текст"));
    assert!(
        !d.run(&["modules", "a.cfe", "m"]).status.success(),
        "непустой каталог нельзя перезаписать"
    );
}

#[test]
fn patch_every_kind_of_module() {
    let d = Dir::new("patch");
    d.ok(&["modules", "a.cfe", "m"]);
    for p in [FORM_PATH, COMMON_PATH, RAW_PATH, COMMAND_PATH] {
        fs::write(d.0.join("m").join(p), format!("{BOM}// новый \"{p}\"")).unwrap();
    }
    d.ok(&["patch", "a.cfe", "--from", "m", "--out", "b.cfe"]);
    d.ok(&["verify", "b.cfe"]);
    d.ok(&["modules", "b.cfe", "m2"]);
    for p in [FORM_PATH, COMMON_PATH, RAW_PATH, COMMAND_PATH] {
        assert_eq!(d.read(&format!("m2/{p}")), format!("{BOM}// новый \"{p}\""));
    }
    let o = d.run(&["diff", "a.cfe", "b.cfe", "--text"]);
    let out = String::from_utf8(o.stdout).unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert!(out.contains("Отличий: 4") && out.contains("-Сообщить"), "{out}");
    d.ok(&["diff", "a.cfe", "a.cfe"]);
}

#[test]
fn patch_refuses_new_or_missing_modules_and_same_file() {
    let d = Dir::new("refuse");
    d.ok(&["modules", "a.cfe", "m"]);
    assert_eq!(d.run(&["patch", "a.cfe", "--from", "m", "--out", "a.cfe"]).status.code(), Some(2));
    let extra = d.0.join("m/CommonModules/Новый/Ext");
    fs::create_dir_all(&extra).unwrap();
    fs::write(extra.join("Module.bsl"), "// новый").unwrap();
    assert_eq!(d.run(&["patch", "a.cfe", "--from", "m", "--out", "b.cfe"]).status.code(), Some(2));
    fs::remove_dir_all(d.0.join("m/CommonModules/Новый")).unwrap();
    fs::remove_file(d.0.join("m").join(COMMON_PATH)).unwrap();
    assert_eq!(d.run(&["patch", "a.cfe", "--from", "m", "--out", "b.cfe"]).status.code(), Some(2));
    assert!(!d.0.join("b.cfe").exists());
}

#[test]
fn unpack_pack() {
    let d = Dir::new("pack");
    d.ok(&["unpack", "a.cfe", "u"]);
    d.ok(&["pack", "u", "b.cfe"]);
    let (a, b) = (fs::read(d.0.join("a.cfe")).unwrap(), fs::read(d.0.join("b.cfe")).unwrap());
    assert!(a == b, "без правок сборка совпадает байт в байт");
    fs::write(d.0.join(format!("u/{MODULE}.0/text")), format!("{BOM}// правка")).unwrap();
    assert!(d.ok(&["pack", "u", "c.cfe"]).contains("Изменено записей: 1"));
    d.ok(&["verify", "c.cfe"]);
}

#[test]
fn hostile_and_damaged_files() {
    let d = Dir::new("bad");
    let evil = container(vec![entry("../evil", deflate(b"x").unwrap())]);
    fs::write(d.0.join("evil.cfe"), evil).unwrap();
    assert_eq!(d.run(&["unpack", "evil.cfe", "u"]).status.code(), Some(2));
    assert!(!d.0.join("evil").exists());

    let bytes = extension();
    let mut cf = CfFile::parse(&bytes).unwrap();
    let i = cf.main.entries.iter().position(|e| e.name.ends_with(".3")).unwrap();
    cf.main.entries[i].data = Cow::Owned(deflate(b"\xef\xbb\xbfdamaged").unwrap());
    cf.save(&d.0.join("hash.cfe")).unwrap();
    assert_eq!(d.run(&["verify", "hash.cfe"]).status.code(), Some(1));
}
