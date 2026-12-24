//! Лёгкий разбор скобочного формата `{1,"строка",{…}}` без построения дерева.
use std::ops::Range;

/// Обходит позиции `{` вне строк.
pub fn braces(s: &str) -> impl Iterator<Item = usize> + '_ {
    let b = s.as_bytes();
    let (mut i, mut quoted) = (0, false);
    std::iter::from_fn(move || {
        while i < b.len() {
            let at = i;
            i += 1;
            match b[at] {
                b'"' => quoted = !quoted, // удвоенная кавычка переключает дважды
                b'{' if !quoted => return Some(at),
                _ => {}
            }
        }
        None
    })
}

/// Диапазон n-го элемента списка верхнего уровня (вместе с кавычками или скобками).
pub fn nth(s: &str, n: usize) -> Option<Range<usize>> {
    let b = s.as_bytes();
    let open = s.find('{')?;
    let (mut depth, mut quoted, mut index, mut start) = (0usize, false, 0usize, open + 1);
    for (i, &c) in b.iter().enumerate().skip(open) {
        if quoted {
            quoted = c != b'"';
            continue;
        }
        match c {
            b'"' => quoted = true,
            b'{' => depth += 1,
            b',' | b'}' if depth == 1 => {
                if index == n {
                    let raw = &s[start..i];
                    let lead = raw.len() - raw.trim_start().len();
                    return Some(start + lead..start + raw.trim_end().len());
                }
                if c == b'}' {
                    return None;
                }
                index += 1;
                start = i + 1;
            }
            b'}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    None
}

pub fn unquote(s: &str) -> Option<String> {
    Some(s.strip_prefix('"')?.strip_suffix('"')?.replace("\"\"", "\""))
}

pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// Строка в кавычках с начала `s`; возвращает значение и длину литерала.
pub fn string_at(s: &str) -> Option<(String, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'"') {
        return None;
    }
    let mut i = 1;
    while i < b.len() {
        if b[i] == b'"' {
            if b.get(i + 1) != Some(&b'"') {
                return Some((unquote(&s[..=i])?, i + 1));
            }
            i += 1;
        }
        i += 1;
    }
    None
}

pub fn is_guid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Проходит пары `"имя",значение` (configinfo, versions) и заменяет значения, для которых `f` вернула новое.
pub fn rewrite_pairs(s: &str, mut f: impl FnMut(&str, &str) -> Option<String>) -> String {
    let mut out = String::with_capacity(s.len());
    let (mut copied, mut i) = (0, 0);
    while let Some(q) = s[i..].find('"').map(|p| i + p) {
        let Some((name, len)) = string_at(&s[q..]) else { break };
        i = q + len;
        if s.as_bytes().get(i) != Some(&b',') {
            continue;
        }
        let v = i + 1;
        let e = v + s[v..].find([',', '}', '{', '"']).unwrap_or(s.len() - v);
        if let Some(new) = f(&name, &s[v..e]) {
            out.push_str(&s[copied..v]);
            out.push_str(&new);
            copied = e;
        }
        i = e;
    }
    out.push_str(&s[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nth_skips_nested_and_strings() {
        let s = "\u{feff}{4,\r\n{50,\"}\"},\"Сообщить(\"\"a,{\"\");\",{1}}";
        assert_eq!(&s[nth(s, 0).unwrap()], "4");
        assert_eq!(unquote(&s[nth(s, 2).unwrap()]).unwrap(), "Сообщить(\"a,{\");");
        assert_eq!(&s[nth(s, 3).unwrap()], "{1}");
        assert!(nth(s, 4).is_none());
    }

    #[test]
    fn braces_ignore_strings() {
        assert_eq!(braces("{1,\"{\"\"{\",{2}}").count(), 2);
    }

    #[test]
    fn pairs() {
        let s = "{1,2,\"\",aa,\"x\",bb,\"y\",cc}";
        let r = rewrite_pairs(s, |n, v| (n == "x" || v == "aa").then(|| "NEW".into()));
        assert_eq!(r, "{1,2,\"\",NEW,\"x\",NEW,\"y\",cc}");
    }
}
