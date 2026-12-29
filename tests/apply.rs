//! `apply` с подставной платформой: она хранит «базу» в двух файлах и повторяет коды выхода настоящей.
mod common;
use common::base::Base;
use common::{extension_with, CATALOG, COMMON_PATH, MODULE, ROOT};
use std::fs;

#[test]
fn updates_and_keeps_backup() {
    let b = Base::new("apply-ok", Some("a.cfe"));
    let (code, out) = b.apply(&[]);
    assert_eq!(code, Some(0), "{out}");
    assert!(b.holds("b.cfe") && out.contains(&format!("~ {COMMON_PATH}")), "{out}");
    b.0.ok(&["diff", "a.cfe", "bak/before.cfe"]);
}

#[test]
fn installs_new_extension() {
    let b = Base::new("apply-new", None);
    assert_eq!(b.apply(&[]).0, Some(0));
    assert!(b.holds("b.cfe"));
}

#[test]
fn dry_run_and_same_version_do_not_touch_base() {
    let b = Base::new("apply-dry", Some("a.cfe"));
    assert_eq!(b.apply(&["--dry-run"]).0, Some(0));
    assert!(!b.changed() && b.holds("a.cfe"));
    let b = Base::new("apply-same", Some("b.cfe"));
    let (code, out) = b.apply(&[]);
    assert!(code == Some(0) && out.contains("уже обновлена") && !b.changed(), "{out}");
}

#[test]
fn restructure_needs_consent() {
    let b = Base::new("apply-structure", Some("a.cfe"));
    b.flag("structure");
    let (code, out) = b.apply(&[]);
    assert!(
        code == Some(4) && out.contains("Справочник.Товары") && out.contains("--restructure"),
        "{out}"
    );
    assert!(b.holds("a.cfe"));
    // База не изменилась, поэтому тот же каталог копии годится для повтора.
    let (code, out) = b.apply(&["--restructure"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(b.holds("b.cfe"));
}

#[test]
fn failures_roll_back() {
    for flag in ["fail-load", "fail-apply"] {
        let b = Base::new(&format!("apply-{flag}"), Some("a.cfe"));
        b.flag(flag);
        let (code, out) = b.apply(&[]);
        assert!(code == Some(2) && out.contains("в базе прежняя конфигурация"), "{out}");
        assert!(b.holds("a.cfe"));
        let b = Base::new(&format!("apply-new-{flag}"), None);
        b.flag(flag);
        assert_eq!(b.apply(&[]).0, Some(2));
        assert!(!b.exists("ib/main.cfe"), "неудачно загруженное расширение удаляется");
    }
}

#[test]
fn failed_rollback_and_lost_update_are_reported() {
    let b = Base::new("apply-stuck", Some("a.cfe"));
    b.flag("fail-apply");
    b.flag("fail-reset");
    let (code, out) = b.apply(&[]);
    assert!(code == Some(5) && out.contains("Откат тоже не прошёл"), "{out}");
    assert!(b.exists("bak/before.cfe"));
    let b = Base::new("apply-lost", Some("a.cfe"));
    b.flag("lose");
    let (code, out) = b.apply(&[]);
    assert!(code == Some(2) && out.contains("отличается от файла"), "{out}");
}

#[test]
fn refuses_to_overwrite_pending_changes() {
    let b = Base::new("apply-pending", Some("a.cfe"));
    b.put("b.cfe", "main.cfe");
    let (code, out) = b.apply(&[]);
    assert!(code == Some(2) && out.contains("непримененные"), "{out}");
    assert!(!b.changed() && b.exists("bak/main.cfe"));
}

#[test]
fn designer_updates_installs_and_rolls_back() {
    let b = Base::new("designer-ok", Some("a.cfe"));
    let (code, out) = b.designer("secret", &[]);
    assert!(code == Some(0) && b.holds("b.cfe"), "{out}");
    let b = Base::new("designer-fail", Some("a.cfe"));
    b.flag("fail-apply");
    let (code, out) = b.designer("secret", &[]);
    assert!(code == Some(2) && out.contains("Ошибка блокировки") && b.holds("a.cfe"), "{out}");
    let b = Base::new("designer-new", None);
    b.flag("fail-apply");
    assert_eq!(b.designer("secret", &["--restructure"]).0, Some(2));
    assert!(!b.exists("ib/main.cfe"));
}

#[test]
fn designer_asks_before_structural_changes() {
    let b = Base::new("designer-structure", Some("a.cfe"));
    b.edit(CATALOG, "Товары", "Товары2");
    let (code, out) = b.designer("secret", &[]);
    assert!(
        code == Some(4) && out.contains("Catalogs/Товары2\n") && out.contains("--restructure"),
        "{out}"
    );
    let log = b.log();
    assert!(!log.contains("/LoadCfg") && b.holds("a.cfe"), "до согласия база не меняется");
    let (code, out) = b.designer("secret", &["--restructure"]);
    assert!(code == Some(0) && b.holds("b.cfe"), "{out}");
}

#[test]
fn version_number_alone_is_not_structural() {
    let b = Base::new("designer-version", Some("a.cfe"));
    b.edit(ROOT, "1.2.3", "1.2.4");
    let (code, out) = b.designer("secret", &[]);
    assert!(code == Some(0) && out.contains("1.2.3 → 1.2.4") && b.holds("b.cfe"), "{out}");
}

#[test]
fn properties_of_an_extension_are_not_structural() {
    let b = Base::new("designer-properties", Some("a.cfe"));
    b.edit(ROOT, "\"\",\"1.2.3\"", "\"Поставщик\",\"1.2.4\"");
    let (code, out) = b.designer("secret", &[]);
    assert!(code == Some(0) && out.contains("~ Configuration") && b.holds("b.cfe"), "{out}");
}

#[test]
fn designer_wrong_password_and_hang() {
    let b = Base::new("designer-auth", Some("a.cfe"));
    let (code, out) = b.designer("", &[]);
    assert!(code == Some(2) && out.contains("не идентифицирован"), "{out}");
    b.flag("hang");
    let (code, out) = b.designer("secret", &["--timeout", "0"]);
    assert!(code == Some(2) && out.contains("нет ответа"), "{out}");
    assert!(b.holds("a.cfe"));
}

#[test]
fn missing_platform_leaves_backup_dir_empty() {
    let b = Base::new("no-platform", Some("a.cfe"));
    let o =
        b.0.run(&["apply", "b.cfe", "--backup", "bak", "--ibcmd", "./нет", "--", "--db-path=/ib"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(fs::read_dir(b.0 .0.join("bak")).unwrap().count(), 0);
}

#[test]
fn cyrillic_arguments_reach_the_platform() {
    let b = Base::new("designer-args", Some("a.cfe"));
    b.designer("secret", &[]);
    assert!(b.log().contains("/S сервер\\база /N Админ"), "{}", b.log());
}

#[test]
fn objects_without_tables_are_not_structural_and_lost_fields_are_named() {
    let b = Base::new("designer-lost", Some("a.cfe"));
    b.edit(
        CATALOG,
        "\"Печать\"}",
        "\"Печать\"},{{1,0,77777777-7777-7777-7777-777777777777},\"Артикул\"}",
    );
    fs::rename(b.0 .0.join("b.cfe"), b.0 .0.join("old.cfe")).unwrap();
    fs::copy(b.0 .0.join("a.cfe"), b.0 .0.join("b.cfe")).unwrap();
    b.put("old.cfe", "main.cfe");
    b.put("old.cfe", "db.cfe");
    let (code, out) = b.designer("secret", &["--dry-run"]);
    assert!(
        code == Some(0) && out.contains("ПРОПАДУТ ДАННЫЕ") && out.contains("Catalogs/Товары: Артикул"),
        "{out}"
    );
    b.edit(MODULE, "\"Общий\"", "\"Общий\",1");
    fs::remove_dir_all(b.0 .0.join("bak")).unwrap();
    let (code, out) = b.designer("secret", &["--dry-run"]);
    assert!(
        code == Some(0) && out.contains("~ CommonModules/Общий") && !out.contains("  CommonModules"),
        "{out}"
    );
}

#[test]
fn new_object_is_judged_by_its_own_kind() {
    const NEW: &str = "88888888-8888-8888-8888-888888888888";
    let b = Base::new("designer-new-object", Some("a.cfe"));
    let put = |class: &str| {
        let list = format!(",{{{class},1,{NEW}}}");
        // Пустой список этого класса есть и в старой версии, как в файлах платформы.
        let old = extension_with(&format!(",{{{class},0}}"), None);
        for f in ["a.cfe", "ib/main.cfe", "ib/db.cfe"] {
            fs::write(b.0 .0.join(f), &old).unwrap();
        }
        fs::write(b.0 .0.join("b.cfe"), extension_with(&list, Some((NEW, "Новый")))).unwrap();
    };
    put("061d872a-5787-460e-95ac-ed74ea3a3e84"); // документ: у него есть таблица
    let (code, out) = b.designer("secret", &[]);
    assert!(
        code == Some(4) && out.contains("  Documents/Новый") && !out.contains("  Configuration"),
        "{out}"
    );
    put("bf845118-327b-4682-b5c6-285d2a0eb296"); // обработка: таблиц нет
    fs::remove_dir_all(b.0 .0.join("bak")).unwrap();
    let (code, out) = b.designer("secret", &[]);
    assert!(
        code == Some(0) && out.contains("+ DataProcessors/Новый") && b.holds("b.cfe"),
        "{out}"
    );
}
