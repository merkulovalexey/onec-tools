//! Объекты метаданных и модули: GUID записей → пути, как в XML-выгрузке платформы.
use crate::cffile::{plain, CfFile, BOM};
use crate::{container, deflate, scan};
use anyhow::{Context, Result};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

const CONFIGURATION: &str = "9cd510cd-abfc-11d4-9434-004095e12fc7";
const TEMPLATE: &str = "3daea016-69b7-4ed4-9453-127911372fe6";
const RECALCULATION: &str = "274bf899-db0e-4df6-8ab5-67bf6371ec0b";
const SUBSYSTEM: &str = "37f2fa9a-b276-11d4-9435-004095e12fc7";

/// GUID класса → каталог выгрузки. Получено сопоставлением .cf с XML-выгрузками БП 3.0 и УПП 1.3.
const CLASSES: &[(&str, &str)] = &[
    ("0195e80c-b157-11d4-9435-004095e12fc7", "Constants"),
    ("061d872a-5787-460e-95ac-ed74ea3a3e84", "Documents"),
    ("07ee8426-87f1-11d5-b99c-0050bae0a95d", "CommonForms"),
    ("09736b02-9cac-4e3f-b4f7-d3e9576ab948", "Roles"),
    ("0c89c792-16c3-11d5-b96b-0050bae0a95d", "CommonTemplates"),
    ("0fe48980-252d-11d6-a3c7-0050bae0a776", "CommonModules"),
    ("0fffc09c-8f4c-47cc-b41c-8d5c5a221d79", "HTTPServices"),
    ("11bdaf85-d5ad-4d91-bb24-aa0eee139052", "ScheduledJobs"),
    ("13134201-f60b-11d5-a3c7-0050bae0a776", "InformationRegisters"),
    ("15794563-ccec-41f6-a83c-ec5f7b9a5bc1", "CommonAttributes"),
    ("1c57eabe-7349-44b3-b1de-ebfeab67b47d", "CommandGroups"),
    ("238e7e88-3c5f-48b2-8a3b-81ebbecb20ed", "ChartsOfAccounts"),
    ("24c43748-c938-45d0-8d14-01424a72b11e", "SessionParameters"),
    ("2deed9b8-0056-4ffe-a473-c20a6c32a0bc", "AccountingRegisters"),
    ("2f1a5187-fb0e-4b05-9489-dc5dd6412348", "CommonCommands"),
    ("30b100d6-b29f-47ac-aec7-cb8ca8a54767", "ChartsOfCalculationTypes"),
    ("30d554db-541e-4f62-8970-a1c6dcfeb2bc", "FunctionalOptionsParameters"),
    ("36a8e346-9aaa-4af9-bdbd-83be3c177977", "DocumentNumerators"),
    (SUBSYSTEM, "Subsystems"),
    ("39bddf6a-0c3c-452b-921c-d99cfa1c2f1b", "Interfaces"),
    ("3e5404af-6ef8-4c73-ad11-91bd2dfac4c8", "Styles"),
    ("3e63355c-1378-4953-be9b-1deb5fb6bec5", "Tasks"),
    ("3e7bfcc0-067d-11d6-a3c7-0050bae0a776", "FilterCriteria"),
    ("4612bd75-71b7-4a5c-8cc5-2b0b65f9fa0d", "DocumentJournals"),
    ("46b4cd97-fd13-4eaa-aba2-3bddd7699218", "SettingsStorages"),
    ("4e828da6-0f44-4b5b-b1c0-a2b3cfe7bdcc", "EventSubscriptions"),
    ("58848766-36ea-4076-8800-e91eb49590d7", "StyleItems"),
    ("631b75a0-29e2-11d6-a3c7-0050bae0a776", "Reports"),
    ("7dcd43d9-aca5-4926-b549-1842e6a4e8cf", "CommonPictures"),
    ("82a1b659-b220-4d94-a9bd-14d757b95a48", "ChartsOfCharacteristicTypes"),
    ("857c4a91-e5f4-4fac-86ec-787626f1c108", "ExchangePlans"),
    ("8657032e-7740-4e1d-a3ba-5dd6e8afb78f", "WebServices"),
    ("9cd510ce-abfc-11d4-9434-004095e12fc7", "Languages"),
    ("af547940-3268-434f-a3e7-e47d6d2638c3", "FunctionalOptions"),
    ("b64d9a40-1642-11d6-a3c7-0050bae0a776", "AccumulationRegisters"),
    ("bc587f20-35d9-11d6-a3c7-0050bae0a776", "Sequences"),
    ("bf3420b0-f6f9-41a0-b83a-fe9d4ab0b65d", "IntegrationServices"),
    ("bf845118-327b-4682-b5c6-285d2a0eb296", "DataProcessors"),
    ("c045099e-13b9-4fb6-9d50-fca00202971e", "DefinedTypes"),
    ("cc9df798-7c94-4616-97d2-7aa0b7bc515e", "XDTOPackages"),
    ("cf4abea6-37b2-11d4-940f-008048da11f9", "Catalogs"),
    ("d26096fb-7a5d-4df9-af63-47d04771fa9b", "WSReferences"),
    ("f2de87a8-64e5-45eb-a22d-b3aedab050e7", "CalculationRegisters"),
    ("f6a80749-5ad7-400b-8519-39dc5dff2542", "Enums"),
    ("fcd3404e-1523-48ce-9bc0-ecdb822684a1", "BusinessProcesses"),
];

/// Каталог объекта и суффикс записи → файл модуля в Ext.
fn module_file(dir: &str, suffix: &str) -> Option<&'static str> {
    Some(match (dir, suffix) {
        ("", "0") => "OrdinaryApplicationModule",
        ("", "5") => "ExternalConnectionModule",
        ("", "6") => "ManagedApplicationModule",
        ("", "7") => "SessionModule",
        ("CommonModules" | "HTTPServices" | "WebServices" | "IntegrationServices", "0") => "Module",
        ("CommonCommands" | "Commands", "2") => "CommandModule",
        ("Constants", "0") => "ValueManagerModule",
        ("Constants", "1") => "ManagerModule",
        ("Catalogs" | "ChartsOfCalculationTypes", "0") => "ObjectModule",
        ("Catalogs" | "ChartsOfCalculationTypes", "3") => "ManagerModule",
        ("Documents" | "Reports" | "DataProcessors", "0") => "ObjectModule",
        ("Documents" | "Reports" | "DataProcessors", "2") => "ManagerModule",
        ("ExchangePlans", "2") => "ObjectModule",
        ("ExchangePlans", "3") => "ManagerModule",
        ("ChartsOfAccounts", "14") => "ObjectModule",
        ("ChartsOfAccounts", "15") => "ManagerModule",
        ("ChartsOfCharacteristicTypes", "15") => "ObjectModule",
        ("ChartsOfCharacteristicTypes", "16") => "ManagerModule",
        ("BusinessProcesses", "6") | ("Tasks", "6") => "ObjectModule",
        ("BusinessProcesses", "8") | ("Tasks", "7") => "ManagerModule",
        ("InformationRegisters" | "AccumulationRegisters" | "CalculationRegisters", "1") => "RecordSetModule",
        ("InformationRegisters" | "AccumulationRegisters", "2") => "ManagerModule",
        ("AccountingRegisters", "6") => "RecordSetModule",
        ("AccountingRegisters", "7") => "ManagerModule",
        ("Sequences" | "Recalculations", "0") => "RecordSetModule",
        ("DocumentJournals", "1") => "ManagerModule",
        ("Enums" | "FilterCriteria", "0") => "ManagerModule",
        ("SettingsStorages", "8") => "ManagerModule",
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Вложенный контейнер с записью `text`.
    Text,
    /// Текст модуля прямо в записи, без вложенного контейнера.
    Raw,
    /// Обычная форма: вложенный контейнер с записью `module`.
    OrdinaryForm,
    /// Управляемая форма: модуль — третий элемент скобочного списка.
    ManagedForm,
}

/// Каталог для модулей, на владельца которых в метаданных нет ссылок: платформа их не выгружает.
pub const ORPHANS: &str = "_orphans";

pub struct Module {
    /// Путь относительно корня выгрузки, через `/`.
    pub path: String,
    pub entry: usize,
    pub kind: Kind,
    /// Текст в UTF-8 без BOM.
    pub text: String,
}

#[derive(Default)]
pub struct Model {
    /// GUID объекта → путь каталога объекта («Catalogs/Валюты», у конфигурации — пустая строка).
    pub paths: HashMap<String, String>,
    dirs: HashMap<String, &'static str>,
    pub config_name: String,
    pub config_version: Option<String>,
}

struct Child {
    id: String,
    class: String,
    owner: String,
}

#[derive(Default)]
struct Scan {
    children: Vec<Child>,
    /// GUID → (имя, запись, в которой объявлен)
    names: Vec<(String, String, String)>,
    root: Option<String>,
}

fn scan_entry(owner: &str, s: &str, wanted: &HashSet<&str>) -> Scan {
    let mut out = Scan::default();
    for p in scan::braces(s) {
        let r = &s[p + 1..];
        if let Some(class) = r.get(..36).filter(|g| scan::is_guid(g)) {
            if class == CONFIGURATION {
                out.root = Some(owner.to_string());
            }
            let list = &r[36..r.find(['}', '{', '"']).unwrap_or(r.len()).max(36)];
            let mut it = list.split(',').map(str::trim).skip(1);
            if it.next().and_then(|n| n.parse::<usize>().ok()).is_some_and(|n| n > 0) {
                let child = |id: &str| Child {
                    id: id.into(),
                    class: class.into(),
                    owner: owner.into(),
                };
                out.children
                    .extend(it.take_while(|g| scan::is_guid(g)).filter(|g| wanted.contains(g)).map(child));
            }
        } else if let Some(id) = object_id(r).filter(|g| wanted.contains(g)) {
            if let Some((name, _)) = r[40..].strip_prefix("},").map(str::trim_start).and_then(scan::string_at) {
                out.names.push((id.into(), name, owner.into()));
            }
        }
    }
    out
}

/// Заголовок описания объекта: `{1,0,<guid>}`, в объектах старых версий — `{0,0,<guid>}`.
pub fn object_id(s: &str) -> Option<&str> {
    let t = s.strip_prefix("1,0,").or_else(|| s.strip_prefix("0,0,"))?;
    t.get(..36).filter(|g| scan::is_guid(g))
}

/// Имя и GUID конфигурации: первое описание после класса конфигурации.
fn config_head(s: &str) -> Option<(String, String)> {
    let from = s.find(CONFIGURATION)?;
    scan::braces(&s[from..]).find_map(|p| {
        let r = &s[from + p + 1..];
        let id = object_id(r)?;
        let (name, _) = scan::string_at(r[40..].strip_prefix("},")?.trim_start())?;
        Some((id.to_string(), name))
    })
}

fn split(name: &str) -> Option<(&str, &str)> {
    let id = name.get(..36).filter(|g| scan::is_guid(g))?;
    let rest = &name[36..];
    if rest.is_empty() {
        Some((id, ""))
    } else {
        rest.strip_prefix('.').map(|s| (id, s))
    }
}

impl Model {
    pub fn build(cf: &CfFile) -> Result<Model> {
        let wanted: HashSet<&str> = cf.main.entries.iter().filter_map(|e| split(&e.name)).map(|(id, _)| id).collect();
        type Head = (Option<(String, String)>, Option<String>);
        let scans: Vec<(Scan, Head)> = cf
            .main
            .entries
            .par_iter()
            .filter(|e| scan::is_guid(&e.name))
            .map(|e| {
                let data = plain(&e.data).with_context(|| e.name.clone())?.0;
                let text = std::str::from_utf8(&data).with_context(|| e.name.clone())?;
                let s = scan_entry(&e.name, text, &wanted);
                let head = if s.root.is_some() {
                    (config_head(text), config_version(text))
                } else {
                    (None, None)
                };
                Ok((s, head))
            })
            .collect::<Result<_>>()?;

        let mut root = String::new();
        let mut m = Model::default();
        let mut names: HashMap<String, (String, String)> = HashMap::new();
        let mut children: HashMap<String, Child> = HashMap::new();
        for (s, (head, version)) in scans {
            if let Some(r) = s.root {
                root = r;
                m.config_version = version;
                if let Some((id, name)) = head {
                    m.config_name = name;
                    m.dirs.insert(id.clone(), "");
                    m.paths.insert(id, String::new());
                }
            }
            for (id, name, owner) in s.names {
                // Собственное описание объекта важнее упоминания в чужой записи.
                if owner == id || !names.contains_key(&id) {
                    names.insert(id, (name, owner));
                }
            }
            children.extend(s.children.into_iter().map(|c| (c.id.clone(), c)));
        }

        let classes: HashMap<&str, &'static str> = CLASSES.iter().copied().collect();
        // Команды объектов и сама конфигурация: описаны внутри записи владельца, своей записи нет.
        for (id, (_, owner)) in &names {
            if owner != id && *owner != root && !children.contains_key(id) {
                children.insert(
                    id.clone(),
                    Child {
                        id: id.clone(),
                        class: String::new(),
                        owner: owner.clone(),
                    },
                );
            }
        }
        m.paths.insert(root.clone(), String::new());
        for (id, c) in &children {
            let dir = match c.class.as_str() {
                "" => "Commands",
                TEMPLATE => "Templates",
                RECALCULATION => "Recalculations",
                g => classes.get(g).copied().unwrap_or(if c.owner == root { "" } else { "Forms" }),
            };
            if !dir.is_empty() {
                m.dirs.insert(id.clone(), dir);
            }
        }
        for id in children.keys() {
            let (mut parts, mut at, mut depth) = (Vec::new(), id.as_str(), 0);
            while let (Some(c), Some(dir), Some((name, _))) = (children.get(at), m.dirs.get(at), names.get(at)) {
                parts.push(format!("{dir}/{name}"));
                at = &c.owner;
                depth += 1;
                if depth > 64 {
                    break; // защита от циклических ссылок в испорченном файле
                }
            }
            if at == root {
                parts.reverse();
                m.paths.insert(id.clone(), parts.join("/"));
            }
        }
        Ok(m)
    }

    /// Человекочитаемое имя записи для сообщений и сравнения.
    pub fn label(&self, entry: &str) -> String {
        let Some((id, suffix)) = split(entry) else {
            return entry.to_string();
        };
        let path = match self.paths.get(id) {
            Some(p) if p.is_empty() => "Configuration",
            Some(p) => p,
            None => id,
        };
        if suffix.is_empty() {
            path.to_string()
        } else {
            format!("{path} (.{suffix})")
        }
    }

    /// Все модули с текстом. Второй список — модули, поставленные без исходного текста.
    pub fn modules(&self, cf: &CfFile) -> Result<(Vec<Module>, Vec<String>)> {
        let found: Vec<(Option<Module>, Option<String>)> = cf
            .main
            .entries
            .par_iter()
            .enumerate()
            .filter_map(|(i, e)| split(&e.name).filter(|(_, s)| !s.is_empty()).map(|(id, s)| (i, e, id, s)))
            .map(|(i, e, id, suffix)| {
                let dir = self.dirs.get(id).copied();
                let form = suffix == "0" && matches!(dir, Some("Forms" | "CommonForms"));
                if matches!(dir, Some("Templates" | "CommonTemplates" | "CommonPictures" | "Roles")) {
                    return Ok((None, None));
                }
                let data = plain(&e.data).with_context(|| e.name.clone())?.0;
                self.module(i, id, suffix, dir, form, &data).with_context(|| self.label(&e.name))
            })
            .collect::<Result<_>>()?;
        let (mut modules, mut closed) = (Vec::new(), Vec::new());
        for (m, c) in found {
            modules.extend(m);
            closed.extend(c);
        }
        modules.sort_by(|a, b| a.path.cmp(&b.path));
        closed.sort();
        Ok((modules, closed))
    }

    fn module(
        &self,
        entry: usize,
        id: &str,
        suffix: &str,
        dir: Option<&str>,
        form: bool,
        data: &[u8],
    ) -> Result<(Option<Module>, Option<String>)> {
        let base = self.paths.get(id).cloned().unwrap_or_else(|| format!("{ORPHANS}/{id}"));
        let base = if base.is_empty() { base } else { base + "/" };
        let done = |path, kind, text: &str| {
            let text = text.trim_start_matches(BOM);
            Ok((
                (!text.is_empty()).then(|| Module {
                    path,
                    entry,
                    kind,
                    text: text.to_string(),
                }),
                None,
            ))
        };
        if container::is_container(data) {
            let c = container::read(data)?;
            let part = |n: &str| c.entries.iter().find(|e| e.name == n);
            if form {
                if let Some(t) = part("module") {
                    return done(
                        format!("{base}Ext/Form/Module.bsl"),
                        Kind::OrdinaryForm,
                        std::str::from_utf8(&t.data)?,
                    );
                }
            }
            let file = dir.and_then(|d| module_file(d, suffix)).map(|f| format!("{base}Ext/{f}.bsl"));
            if let Some(t) = part("text") {
                let path = file.unwrap_or_else(|| format!("{base}Ext/_unknown.{suffix}.bsl"));
                return done(path, Kind::Text, std::str::from_utf8(&t.data)?);
            }
            if part("image").is_some() {
                return Ok((None, Some(file.unwrap_or_else(|| format!("{base}({suffix})")))));
            }
        } else if form && data.starts_with(BOM.as_bytes()) {
            let s = std::str::from_utf8(data)?;
            if let Some(t) = scan::nth(s, 2).and_then(|r| scan::unquote(&s[r])) {
                return done(format!("{base}Ext/Form/Module.bsl"), Kind::ManagedForm, &t);
            }
        }
        if !form && data.starts_with(BOM.as_bytes()) {
            if let Some(f) = dir.and_then(|d| module_file(d, suffix)) {
                return done(format!("{base}Ext/{f}.bsl"), Kind::Raw, std::str::from_utf8(data)?);
            }
        }
        Ok((None, None))
    }
}

fn config_version(s: &str) -> Option<String> {
    // Версия стоит третьей строкой после описания: …"<поставщик>","<версия>","<адрес обновлений>".
    let from = s.find(CONFIGURATION)?;
    let head = &s[from..];
    let mut i = 0;
    while let Some(q) = head.get(i..)?.find('"').map(|p| i + p) {
        let (v, len) = scan::string_at(&head[q..])?;
        if v.split('.').count() >= 2 && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit())) {
            return Some(v);
        }
        i = q + len;
    }
    None
}

/// Новые сжатые данные записи с заменённым текстом модуля.
pub fn with_text(data: &[u8], kind: Kind, text: &str) -> Result<Vec<u8>> {
    let old = plain(data)?.0;
    let new = match kind {
        Kind::ManagedForm => {
            let s = std::str::from_utf8(&old)?;
            let r = scan::nth(s, 2).context("в форме нет модуля")?;
            [&s[..r.start], &scan::quote(text), &s[r.end..]].concat().into_bytes()
        }
        Kind::Raw => [BOM, text].concat().into_bytes(),
        Kind::Text | Kind::OrdinaryForm => {
            let part = if kind == Kind::Text { "text" } else { "module" };
            let mut c = container::read(&old)?;
            let e = c
                .entries
                .iter_mut()
                .find(|e| e.name == part)
                .with_context(|| format!("нет записи {part}"))?;
            let bom = if e.data.is_empty() || e.data.starts_with(BOM.as_bytes()) {
                BOM
            } else {
                ""
            };
            e.data = Cow::Owned([bom, text].concat().into_bytes());
            container::to_vec(&c)?
        }
    };
    deflate::deflate(&new)
}
