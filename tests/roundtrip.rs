//! Сквозные проверки на синтетическом расширении.
mod common;
use common::*;
use std::borrow::Cow;
use std::fs;
use v8tool::cffile::{CfFile, BOM};
use v8tool::deflate::deflate;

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

#[test]
fn dates_and_page_tails_are_not_differences() {
    let d = Dir::new("noise");
    let with = |date: u8, tail: &[u8]| {
        let mut inner = text_module("");
        inner[70] ^= date; // дата создания первой записи вложенного контейнера
        inner.extend(tail);
        container(vec![entry("x", deflate(&inner).unwrap())])
    };
    assert_ne!(with(0, b""), with(1, b"tail"));
    fs::write(d.0.join("1.cfe"), with(0, b"")).unwrap();
    fs::write(d.0.join("2.cfe"), with(1, b"tail")).unwrap();
    d.ok(&["diff", "1.cfe", "2.cfe"]);
}
