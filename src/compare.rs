//! Сравнение двух файлов: модули — по тексту, остальные записи — по распакованному содержимому.
use crate::cffile::{content, CfFile};
use crate::meta::{with_text, Kind, Model, Module};
use anyhow::Result;
use std::collections::{BTreeMap, HashMap};

/// Путь или имя объекта → знак (`+`, `-`, `~`) и построчные отличия модуля, если их просили.
pub type Changes = BTreeMap<String, (char, String)>;

pub fn compare(a: &CfFile, b: &CfFile, text: bool) -> Result<Changes> {
    let (ma, mb) = (Model::build(a)?, Model::build(b)?);
    let (ta, tb) = (ma.modules(a)?.0, mb.modules(b)?.0);
    let (ia, ib) = (a.index(), b.index());
    let mut lines = Changes::new();

    let olds: HashMap<&str, &str> = ta.iter().map(|m| (m.path.as_str(), m.text.as_str())).collect();
    let news: HashMap<&str, &str> = tb.iter().map(|m| (m.path.as_str(), m.text.as_str())).collect();
    for m in &tb {
        match olds.get(m.path.as_str()) {
            None => drop(lines.insert(m.path.clone(), ('+', String::new()))),
            Some(o) if *o != m.text => {
                let body = if text {
                    let d = similar::TextDiff::from_lines(*o, m.text.as_str());
                    d.unified_diff().context_radius(3).to_string().replace('\r', "")
                } else {
                    String::new()
                };
                lines.insert(m.path.clone(), ('~', body));
            }
            _ => {}
        }
    }
    for m in ta.iter().filter(|m| !news.contains_key(m.path.as_str())) {
        lines.insert(m.path.clone(), ('-', String::new()));
    }

    // Остальные записи: свойства объектов, макеты, формы без модуля. Модули уже показаны выше.
    let pure = |ms: &[Module], cf: &CfFile| -> std::collections::HashSet<String> {
        ms.iter()
            .filter(|m| matches!(m.kind, Kind::Text | Kind::Raw))
            .map(|m| cf.main.entries[m.entry].name.clone())
            .collect()
    };
    let (pa, pb) = (pure(&ta, a), pure(&tb, b));
    let form_texts = |ms: &[Module]| -> HashMap<usize, String> {
        ms.iter()
            .filter(|m| matches!(m.kind, Kind::ManagedForm | Kind::OrdinaryForm))
            .map(|m| (m.entry, m.text.clone()))
            .collect()
    };
    let (fa, fb) = (form_texts(&ta), form_texts(&tb));
    for (name, &j) in &ib {
        if matches!(*name, "configinfo" | "versions" | "version") || pb.contains(*name) {
            continue;
        }
        let label = mb.label(name);
        let Some(&i) = ia.get(name) else {
            lines.insert(label, ('+', String::new()));
            continue;
        };
        let (da, db) = (&a.main.entries[i].data, &b.main.entries[j].data);
        if da == db {
            continue;
        }
        // В записи формы лежит и модуль: сравниваем её с одинаковым текстом модуля.
        if let (Some(old_text), Some(m)) = (fa.get(&i), tb.iter().find(|m| m.entry == j && fb.contains_key(&j))) {
            if with_text(da, m.kind, old_text)? == with_text(db, m.kind, old_text)? {
                continue;
            }
        }
        if content(da)? != content(db)? {
            lines.insert(label, ('~', String::new()));
        }
    }
    for name in ia.keys().filter(|n| !ib.contains_key(**n) && !pa.contains(**n)) {
        lines.insert(ma.label(name), ('-', String::new()));
    }
    Ok(lines)
}
