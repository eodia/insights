//! Les exports de `packages/core/src/query/export.ts`, octet pour octet : CSV (BOM, `;` et `,`
//! entre guillemets), JSON (indenté de deux espaces) et XLSX écrit à la main — un zip « stocké »
//! de six parties XML : une feuille, des chaînes en ligne, un style pour les dates.

use eodia_base::jsnum::js_to_string;
use regex::Regex;
use serde_json::Value;
use std::sync::OnceLock;

/// `JSON.stringify(v)`, numbers written as JavaScript writes them; `indent` spaces when pretty.
pub fn js_stringify(v: &Value, indent: usize) -> String {
    let mut out = String::new();
    write_json(&mut out, v, indent, 0);
    out
}

fn is_index(k: &str) -> bool {
    !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit()) && (k == "0" || !k.starts_with('0')) && k.parse::<u64>().is_ok_and(|n| n < u32::MAX as u64)
}

/// A JavaScript object's own keys in order: integer keys first, ascending, then the others as inserted.
fn js_keys(o: &serde_json::Map<String, Value>) -> Vec<&String> {
    let mut ints: Vec<&String> = o.keys().filter(|k| is_index(k)).collect();
    ints.sort_by_key(|k| k.parse::<u64>().unwrap_or(0));
    ints.extend(o.keys().filter(|k| !is_index(k)));
    ints
}

fn write_json(out: &mut String, v: &Value, indent: usize, level: usize) {
    let pad = |out: &mut String, level: usize| {
        if indent > 0 {
            out.push('\n');
            out.push_str(&" ".repeat(indent * level));
        }
    };
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.is_finite() => out.push_str(&js_to_string(f)),
            _ => out.push_str("null"),
        },
        Value::String(s) => out.push_str(&serde_json::to_string(s).unwrap_or_default()),
        Value::Array(a) => {
            if a.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, level + 1);
                write_json(out, x, indent, level + 1);
            }
            pad(out, level);
            out.push(']');
        }
        Value::Object(o) => {
            if o.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, k) in js_keys(o).into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                pad(out, level + 1);
                out.push_str(&serde_json::to_string(k).unwrap_or_default());
                out.push(':');
                if indent > 0 {
                    out.push(' ');
                }
                write_json(out, &o[k], indent, level + 1);
            }
            pad(out, level);
            out.push('}');
        }
    }
}

/// `String(v)`, objects as their JSON.
fn js_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map(js_to_string).unwrap_or_default(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".into(),
        other => js_stringify(other, 0),
    }
}

fn csv_cell(v: &Value) -> String {
    if v.is_null() {
        return String::new();
    }
    let s = js_text(v);
    if s.contains(['"', ',', ';', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

fn label_of(c: &Value) -> &Value {
    c.get("label").unwrap_or(&Value::Null)
}

/// `toCsv`: a BOM, so Excel reads the accents.
pub fn to_csv(columns: &[Value], rows: &[Value]) -> String {
    let mut lines = vec![columns.iter().map(|c| csv_cell(label_of(c))).collect::<Vec<_>>().join(",")];
    for row in rows {
        let cells = row.as_array().map(|r| r.iter().map(csv_cell).collect::<Vec<_>>()).unwrap_or_default();
        lines.push(cells.join(","));
    }
    format!("\u{FEFF}{}\r\n", lines.join("\r\n"))
}

/// `toJson`: the rows as objects, by column name.
pub fn to_json(columns: &[Value], rows: &[Value]) -> String {
    let objects: Vec<Value> = rows
        .iter()
        .map(|row| {
            let mut o = serde_json::Map::new();
            for (i, c) in columns.iter().enumerate() {
                let name = match c.get("name") {
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => js_text(other),
                    None => "undefined".into(),
                };
                o.insert(name, row.get(i).cloned().unwrap_or(Value::Null));
            }
            Value::Object(o)
        })
        .collect();
    js_stringify(&Value::Array(objects), 2)
}

// ── XLSX ─────────────────────────────────────────────────────────────────────

fn crc32(data: &[u8]) -> u32 {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (n, slot) in t.iter_mut().enumerate() {
            let mut c = n as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
            }
            *slot = c;
        }
        t
    });
    let mut c = 0xffff_ffffu32;
    for b in data {
        c = table[((c ^ u32::from(*b)) & 0xff) as usize] ^ (c >> 8);
    }
    c ^ 0xffff_ffff
}

fn zip(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut locals = vec![];
    let mut centrals = vec![];
    let mut offset: u32 = 0;
    for (name, data) in files {
        let name = name.as_bytes();
        let crc = crc32(data);
        let size = data.len() as u32;
        let mut local = Vec::with_capacity(30);
        local.extend(0x0403_4b50u32.to_le_bytes());
        local.extend(20u16.to_le_bytes());
        local.extend(0x0800u16.to_le_bytes());
        local.extend(0u16.to_le_bytes());
        local.extend(0u32.to_le_bytes());
        local.extend(crc.to_le_bytes());
        local.extend(size.to_le_bytes());
        local.extend(size.to_le_bytes());
        local.extend((name.len() as u16).to_le_bytes());
        local.extend(0u16.to_le_bytes());
        locals.extend(local);
        locals.extend(name);
        locals.extend(data);
        let mut central = vec![0u8; 46];
        central[0..4].copy_from_slice(&0x0201_4b50u32.to_le_bytes());
        central[4..6].copy_from_slice(&20u16.to_le_bytes());
        central[6..8].copy_from_slice(&20u16.to_le_bytes());
        central[8..10].copy_from_slice(&0x0800u16.to_le_bytes());
        central[16..20].copy_from_slice(&crc.to_le_bytes());
        central[20..24].copy_from_slice(&size.to_le_bytes());
        central[24..28].copy_from_slice(&size.to_le_bytes());
        central[28..30].copy_from_slice(&(name.len() as u16).to_le_bytes());
        central[42..46].copy_from_slice(&offset.to_le_bytes());
        centrals.extend(central);
        centrals.extend(name);
        offset += 30 + name.len() as u32 + size;
    }
    let mut end = vec![0u8; 22];
    end[0..4].copy_from_slice(&0x0605_4b50u32.to_le_bytes());
    end[8..10].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[10..12].copy_from_slice(&(files.len() as u16).to_le_bytes());
    end[12..16].copy_from_slice(&(centrals.len() as u32).to_le_bytes());
    end[16..20].copy_from_slice(&offset.to_le_bytes());
    let mut out = locals;
    out.extend(centrals);
    out.extend(end);
    out
}

fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            c => out.push(c),
        }
    }
    out
}

fn column_letter(i: usize) -> String {
    let mut s = vec![];
    let mut n = i + 1;
    while n > 0 {
        let m = (n - 1) % 26;
        s.push((b'A' + m as u8) as char);
        n = (n - 1) / 26;
    }
    s.iter().rev().collect()
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `Date.parse` of the ISO forms (`YYYY[-MM[-DD]][THH:mm[:ss[.sss]]]Z`), in ms; `None`: `NaN`.
pub fn date_parse(s: &str) -> Option<f64> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"^(?i)([+-]\d{6}|\d{4})(?:-(\d{2})(?:-(\d{2}))?)?(?:T(\d{2}):(\d{2})(?::(\d{2})(?:\.(\d+))?)?)?Z$").unwrap()
    });
    let c = re.captures(s)?;
    let year: i64 = c[1].parse().ok()?;
    if &c[1] == "-000000" {
        return None;
    }
    let n = |i: usize, default: i64| c.get(i).map_or(Some(default), |m| m.as_str().parse::<i64>().ok());
    let (month, day, hour, minute, second) = (n(2, 1)?, n(3, 1)?, n(4, 0)?, n(5, 0)?, n(6, 0)?);
    let ms = c.get(7).map_or(0, |m| {
        let digits: String = m.as_str().chars().chain("000".chars()).take(3).collect();
        digits.parse::<i64>().unwrap_or(0)
    });
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || minute > 59 || second > 59 {
        return None;
    }
    if hour > 24 || (hour == 24 && (minute > 0 || second > 0 || ms > 0)) {
        return None;
    }
    let days = days_from_civil(year, month, 1) + day - 1;
    let t = days * 86_400_000 + hour * 3_600_000 + minute * 60_000 + second * 1000 + ms;
    (t.abs() <= 8_640_000_000_000_000).then_some(t as f64)
}

const EXCEL_EPOCH: f64 = -2_209_161_600_000.0;

fn cell(r: &str, v: &Value, kind: &str) -> String {
    match v {
        Value::Null => return String::new(),
        Value::String(s) if s.is_empty() => return String::new(),
        Value::Number(n) => {
            if let Some(f) = n.as_f64().filter(|f| f.is_finite()) {
                return format!("<c r=\"{r}\"><v>{}</v></c>", js_to_string(f));
            }
        }
        Value::Bool(b) => return format!("<c r=\"{r}\" t=\"b\"><v>{}</v></c>", u8::from(*b)),
        Value::String(s) if kind == "date" || kind == "datetime" => {
            let iso = if s.encode_utf16().count() == 10 { format!("{s}T00:00:00Z") } else { format!("{}Z", s.replacen(' ', "T", 1)) };
            if let Some(t) = date_parse(&iso) {
                let style = if kind == "date" { 1 } else { 2 };
                return format!("<c r=\"{r}\" s=\"{style}\"><v>{}</v></c>", js_to_string((t - EXCEL_EPOCH) / 86_400_000.0));
            }
        }
        _ => {}
    }
    format!("<c r=\"{r}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", xml(&js_text(v)))
}

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;
const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const WORKBOOK_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="2"><numFmt numFmtId="164" formatCode="dd/mm/yyyy"/><numFmt numFmtId="165" formatCode="dd/mm/yyyy hh:mm"/></numFmts><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs></styleSheet>"#;

/// The first `n` UTF-16 units of a text (`slice(0, n)`), a cut surrogate pair dropped.
pub fn utf16_prefix(s: &str, n: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for ch in s.chars() {
        units += ch.len_utf16();
        if units > n {
            break;
        }
        out.push(ch);
    }
    out
}

/// `slice(0, 31)`, a cut surrogate pair written as Node's `Buffer` writes a lone one.
fn sheet_prefix(s: &str) -> String {
    let mut out = utf16_prefix(s, 31);
    if out.encode_utf16().count() < 31 && s.encode_utf16().count() > out.encode_utf16().count() {
        out.push('\u{FFFD}');
    }
    out
}

/// `toXlsx`.
pub fn to_xlsx(columns: &[Value], rows: &[Value], sheet_name: &str) -> Vec<u8> {
    let header: String = columns
        .iter()
        .enumerate()
        .map(|(i, c)| cell(&format!("{}1", column_letter(i)), label_of(c), "text").replacen("<c ", "<c s=\"3\" ", 1))
        .collect();
    let header = format!("<row r=\"1\">{header}</row>");
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            let cells: String = row
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, v)| {
                    let kind = columns.get(i).and_then(|c| c.get("type")).and_then(Value::as_str).unwrap_or("text");
                    cell(&format!("{}{}", column_letter(i), r + 2), v, kind)
                })
                .collect();
            format!("<row r=\"{}\">{cells}</row>", r + 2)
        })
        .collect();
    let sheet = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\"><sheetViews><sheetView workbookViewId=\"0\"><pane ySplit=\"1\" topLeftCell=\"A2\" activePane=\"bottomLeft\" state=\"frozen\"/></sheetView></sheetViews><sheetData>{header}{body}</sheetData></worksheet>"
    );
    let workbook = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><workbook xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"><sheets><sheet name=\"{}\" sheetId=\"1\" r:id=\"rId1\"/></sheets></workbook>",
        xml(&sheet_prefix(sheet_name))
    );
    zip(&[
        ("[Content_Types].xml", CONTENT_TYPES.as_bytes().to_vec()),
        ("_rels/.rels", RELS.as_bytes().to_vec()),
        ("xl/workbook.xml", workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels", WORKBOOK_RELS.as_bytes().to_vec()),
        ("xl/styles.xml", STYLES.as_bytes().to_vec()),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table() -> (Vec<Value>, Vec<Value>) {
        let columns = vec![
            json!({ "name": "nom", "label": "Nom; complet", "type": "text" }),
            json!({ "name": "n", "label": "N", "type": "number" }),
            json!({ "name": "le", "label": "Le", "type": "date" }),
        ];
        let rows = vec![json!(["a\"b", 1.5, "2024-01-02"]), json!([null, true, { "x": [1, 2.0] }]), json!(["é<&>", 1e21, ""])];
        (columns, rows)
    }

    #[test]
    fn writes_csv_and_json_as_node() {
        let (columns, rows) = table();
        assert_eq!(
            to_csv(&columns, &rows),
            "\u{FEFF}\"Nom; complet\",N,Le\r\n\"a\"\"b\",1.5,2024-01-02\r\n,true,\"{\"\"x\"\":[1,2]}\"\r\né<&>,1e+21,\r\n"
        );
        assert_eq!(
            to_json(&columns[..2], &rows[..1]),
            "[\n  {\n    \"nom\": \"a\\\"b\",\n    \"n\": 1.5\n  }\n]"
        );
        assert_eq!(js_stringify(&json!({ "b": 1, "2": [], "1": {} }), 0), "{\"1\":{},\"2\":[],\"b\":1}");
    }

    #[test]
    fn parses_dates_as_javascript() {
        for (s, t) in [
            ("2024-01-02T00:00:00Z", Some(1_704_153_600_000.0)),
            ("2024-02-30T00:00:00Z", Some(1_709_251_200_000.0)),
            ("2024-13-01T00:00:00Z", None),
            ("2024-01Z", Some(1_704_067_200_000.0)),
            ("2024-01-02T03:04Z", Some(1_704_164_640_000.0)),
            ("2024-01-02T03:04:05.123456Z", Some(1_704_164_645_123.0)),
            ("2024-01-02T24:00:00Z", Some(1_704_240_000_000.0)),
            ("2024-01-02T03:04:05ZZ", None),
            ("2024-01-02T03:04:60Z", None),
            ("0000-01-01T00:00:00Z", Some(-62_167_219_200_000.0)),
        ] {
            assert_eq!(date_parse(s), t, "{s}");
        }
    }

    #[test]
    fn writes_a_stored_zip() {
        let (columns, rows) = table();
        let bytes = to_xlsx(&columns, &rows, "Résultat");
        assert_eq!(&bytes[0..4], &[0x50, 0x4b, 0x03, 0x04]);
        let end = &bytes[bytes.len() - 22..];
        assert_eq!(&end[0..4], &0x0605_4b50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([end[8], end[9]]), 6);
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("<row r=\"1\"><c s=\"3\" r=\"A1\" t=\"inlineStr\"><is><t xml:space=\"preserve\">Nom; complet</t></is></c>"));
        assert!(text.contains("<c r=\"C2\" s=\"1\"><v>45293</v></c>"));
        assert!(text.contains("<c r=\"B3\" t=\"b\"><v>1</v></c>"));
        assert!(text.contains("<sheet name=\"Résultat\""));
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(column_letter(27), "AB");
    }
}
