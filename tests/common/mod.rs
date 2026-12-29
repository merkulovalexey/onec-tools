//! Синтетическое расширение и временный каталог: реальные .cfe в репозиторий не кладём.
#![allow(dead_code)]
pub mod base;
use std::borrow::Cow;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use v8tool::cffile::{sha1_base64, BOM};
use v8tool::container::{to_vec, Container, Entry, Width};
use v8tool::deflate::deflate;

pub const ROOT: &str = "11111111-1111-1111-1111-111111111111";
pub const CFG: &str = "22222222-2222-2222-2222-222222222222";
pub const MODULE: &str = "33333333-3333-3333-3333-333333333333";
pub const CATALOG: &str = "44444444-4444-4444-4444-444444444444";
pub const FORM: &str = "55555555-5555-5555-5555-555555555555";
pub const COMMAND: &str = "66666666-6666-6666-6666-666666666666";

pub fn entry(name: &str, data: Vec<u8>) -> Entry<'static> {
    let mut h = vec![0u8; 20];
    h.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
    h.extend([0; 4]);
    Entry {
        name: name.into(),
        header: h.into(),
        data: Cow::Owned(data),
    }
}

pub fn container(entries: Vec<Entry<'static>>) -> Vec<u8> {
    let header = [&[0xff, 0xff, 0xff, 0x7f, 0, 2, 0, 0][..], &[0; 8]].concat();
    to_vec(&Container {
        width: Width::W32,
        header,
        entries,
        end: 0,
    })
    .unwrap()
}

pub fn text_module(t: &str) -> Vec<u8> {
    container(vec![
        entry("info", b"{3,1,0,\"\",0}".to_vec()),
        entry("text", format!("{BOM}{t}").into_bytes()),
    ])
}

pub fn extension() -> Vec<u8> {
    extension_with("", None)
}

/// Расширение с дополнительным объектом: `lists` — списки объектов, `extra` — его GUID и имя.
pub fn extension_with(lists: &str, extra: Option<(&str, &str)>) -> Vec<u8> {
    let count = 2 + lists.matches('{').count();
    let root = format!(
        "{BOM}{{2,{{{ROOT}}},1,{{9cd510cd-abfc-11d4-9434-004095e12fc7,{{1,{{0,{{3,{{1,0,{CFG}}},\"Тест\",{{0}}}},\"\",\"1.2.3\"}},{count},\
         {{0fe48980-252d-11d6-a3c7-0050bae0a776,1,{MODULE}}},{{cf4abea6-37b2-11d4-940f-008048da11f9,1,{CATALOG}}}{lists}}}}}}}"
    );
    let catalog = format!(
        "{BOM}{{1,{{0,0,{CATALOG}}},\"Товары\",{{{{1,0,{COMMAND}}},\"Печать\"}},{{fdf816d2-1ead-11d5-b975-0050bae0a95d,1,{FORM}}}}}"
    );
    let mut parts = vec![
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
    if let Some((id, name)) = extra {
        parts.push((id.into(), format!("{BOM}{{1,{{1,0,{id}}},\"{name}\"}}").into_bytes()));
    }
    let mut entries: Vec<_> = parts.into_iter().map(|(n, d)| entry(&n, deflate(&d).unwrap())).collect();
    let list: String = entries
        .iter()
        .map(|e| format!(",\"{}\",{}", e.name, sha1_base64(&e.data)))
        .collect();
    let info = format!("{BOM}{{0,{{2,{ROOT},AAAA}},{{{}{list}}}}}", entries.len());
    entries.push(entry("configinfo", deflate(info.as_bytes()).unwrap()));
    container(entries)
}

pub struct Dir(pub PathBuf);
impl Dir {
    pub fn new(name: &str) -> Dir {
        let d = std::env::temp_dir().join(format!("v8tool-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("a.cfe"), extension()).unwrap();
        Dir(d)
    }
    pub fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_v8tool"))
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
    pub fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        assert!(
            o.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    }
    pub fn read(&self, p: &str) -> String {
        fs::read_to_string(self.0.join(p)).unwrap()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub const FORM_PATH: &str = "Catalogs/Товары/Forms/ФормаЭлемента/Ext/Form/Module.bsl";
pub const COMMON_PATH: &str = "CommonModules/Общий/Ext/Module.bsl";
pub const RAW_PATH: &str = "Catalogs/Товары/Ext/ManagerModule.bsl";
pub const COMMAND_PATH: &str = "Catalogs/Товары/Commands/Печать/Ext/CommandModule.bsl";
