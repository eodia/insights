//! Un zod minimal (v4.6) : les schémas des entrées de l'API s'écrivent comme en TypeScript
//! (`string().trim().min(1).max(200)`, `object([...])`, `union([...])`…) et produisent les
//! **mêmes** erreurs — codes, chemins, messages anglais de zod, ordre et arrêts compris — que
//! `@hono/zod-openapi` rend dans `{ error: { code: 'INVALID_INPUT', message, details } }`.
//!
//! Règles reproduites (vérifiées contre zod 4.6.7) :
//! - un type faux (`invalid_type`), une valeur hors liste (`invalid_value`) arrêtent le schéma ;
//!   `too_small`, `too_big`, `invalid_format`, `custom` laissent courir les contrôles suivants ;
//! - `max` d'un tableau se contrôle avant ses éléments et arrête tout ;
//! - une union rend le premier succès, sinon la seule option non arrêtée, sinon `invalid_union` ;
//! - un objet ignore (retire) les clés inconnues, sauf `strict()` ;
//! - les longueurs se comptent en unités UTF-16, comme `String.length`.

use regex::Regex;
use serde_json::{json, Map, Value};
use std::sync::Arc;

pub type Refinement = Arc<dyn Fn(&Value) -> bool + Send + Sync>;

#[derive(Clone)]
enum Check {
    Min(f64),
    Max(f64),
    Len(f64),
    Trim,
    Regex { re: Regex, src: String, message: Option<String> },
    Int,
    Positive,
    Url,
    Uuid,
    Email,
    Refine { f: Refinement, message: Option<String> },
}

#[derive(Clone)]
enum Kind {
    String,
    Number,
    Boolean,
    Literal(Value),
    Enum(Vec<String>),
    Array(Box<Schema>),
    Object { fields: Vec<(String, Schema)>, strict: bool },
    Record(Box<Schema>, Box<Schema>),
    Union(Vec<Schema>),
    Discriminated { key: String, options: Vec<Schema> },
    Unknown,
}

/// A schema, as zod's.
#[derive(Clone)]
pub struct Schema {
    kind: Kind,
    checks: Vec<Check>,
    optional: bool,
    nullable: bool,
    default: Option<Value>,
}

/// One problem found, as a zod issue.
#[derive(Debug, Clone)]
struct Issue {
    /// The issue's own keys, in zod's order, before `path` and `message`.
    fields: Vec<(&'static str, Value)>,
    path: Vec<Value>,
    message: String,
    abort: bool,
}

impl Issue {
    fn to_json(&self) -> Value {
        let mut m = Map::new();
        for (k, v) in &self.fields {
            m.insert((*k).into(), v.clone());
        }
        m.insert("path".into(), Value::Array(self.path.clone()));
        m.insert("message".into(), Value::String(self.message.clone()));
        Value::Object(m)
    }
}

fn base(kind: Kind) -> Schema {
    Schema { kind, checks: Vec::new(), optional: false, nullable: false, default: None }
}

pub fn string() -> Schema {
    base(Kind::String)
}
pub fn number() -> Schema {
    base(Kind::Number)
}
pub fn boolean() -> Schema {
    base(Kind::Boolean)
}
pub fn literal(v: impl Into<Value>) -> Schema {
    base(Kind::Literal(v.into()))
}
/// `z.enum([...])`.
pub fn enumeration(values: &[&str]) -> Schema {
    base(Kind::Enum(values.iter().map(|s| s.to_string()).collect()))
}
pub fn array(item: Schema) -> Schema {
    base(Kind::Array(Box::new(item)))
}
pub fn object(fields: Vec<(&str, Schema)>) -> Schema {
    base(Kind::Object { fields: fields.into_iter().map(|(k, s)| (k.to_string(), s)).collect(), strict: false })
}
pub fn record(key: Schema, value: Schema) -> Schema {
    base(Kind::Record(Box::new(key), Box::new(value)))
}
pub fn union(options: Vec<Schema>) -> Schema {
    base(Kind::Union(options))
}
pub fn discriminated_union(key: &str, options: Vec<Schema>) -> Schema {
    base(Kind::Discriminated { key: key.to_string(), options })
}
/// `z.unknown()` (and `z.any()`).
pub fn unknown() -> Schema {
    base(Kind::Unknown)
}
pub fn any() -> Schema {
    base(Kind::Unknown)
}

/// JavaScript's `String(n)` for the numbers of limits.
fn num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e21 {
        format!("{n:.0}")
    } else {
        format!("{n}")
    }
}

fn num_value(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// zod's `parsedType`.
fn received(v: Option<&Value>) -> &'static str {
    match v {
        None => "undefined",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "boolean",
        Some(Value::Number(_)) => "number",
        Some(Value::String(_)) => "string",
        Some(Value::Array(_)) => "array",
        Some(Value::Object(_)) => "object",
    }
}

fn invalid_type(expected: &str, v: Option<&Value>) -> Issue {
    Issue {
        fields: vec![("expected", json!(expected)), ("code", json!("invalid_type"))],
        path: vec![],
        message: format!("Invalid input: expected {expected}, received {}", received(v)),
        abort: true,
    }
}

/// `JSON.stringify` of a primitive, as zod's messages quote values.
fn quoted(v: &Value) -> String {
    match v {
        Value::Number(n) => n.as_f64().map(num).unwrap_or_else(|| n.to_string()),
        other => other.to_string(),
    }
}

fn invalid_value(values: Vec<Value>) -> Issue {
    let message = if values.len() == 1 {
        format!("Invalid input: expected {}", quoted(&values[0]))
    } else {
        format!("Invalid option: expected one of {}", values.iter().map(quoted).collect::<Vec<_>>().join("|"))
    };
    Issue { fields: vec![("code", json!("invalid_value")), ("values", Value::Array(values))], path: vec![], message, abort: true }
}

fn size_issue(small: bool, origin: &str, limit: f64, inclusive: bool, exact: bool) -> Issue {
    let (code, bound, word) = if small { ("too_small", "minimum", "small") } else { ("too_big", "maximum", "big") };
    let mut fields = vec![("origin", json!(origin)), ("code", json!(code)), (bound, num_value(limit)), ("inclusive", json!(inclusive))];
    if exact {
        fields.push(("exact", json!(true)));
    }
    let cmp = if exact {
        "exactly ".to_string()
    } else {
        format!("{}{}", if small { ">" } else { "<" }, if inclusive { "=" } else { "" })
    };
    let message = match origin {
        "string" => format!("Too {word}: expected string to have {cmp}{} characters", num(limit)),
        "array" => format!("Too {word}: expected array to have {cmp}{} items", num(limit)),
        _ => format!("Too {word}: expected {origin} to be {cmp}{}", num(limit)),
    };
    // An array too long stops there (zod checks it before its items).
    Issue { fields, path: vec![], message, abort: origin == "array" && !small }
}

fn custom(message: &Option<String>) -> Issue {
    Issue { fields: vec![("code", json!("custom"))], path: vec![], message: message.clone().unwrap_or_else(|| "Invalid input".into()), abort: false }
}

fn utf16_len(s: &str) -> f64 {
    s.encode_utf16().count() as f64
}

/// JavaScript's `trim`: white space and line terminators, the BOM included.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

fn uuid_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}|00000000-0000-0000-0000-000000000000|ffffffff-ffff-ffff-ffff-ffffffffffff)$").unwrap()
    })
}

const UUID_PATTERN: &str = "/^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}|00000000-0000-0000-0000-000000000000|ffffffff-ffff-ffff-ffff-ffffffffffff)$/";

const EMAIL_PATTERN: &str = r"^(?:[A-Za-z0-9_'+\-]+\.)*[A-Za-z0-9_'+\-]*[A-Za-z0-9_+-]@(?:[A-Za-z0-9][A-Za-z0-9\-]*\.)+[A-Za-z]{2,}$";

fn email_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(EMAIL_PATTERN).unwrap())
}

/// `new URL(s)` holds: a scheme, then something.
fn url_ok(s: &str) -> bool {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"^[A-Za-z][A-Za-z0-9+.\-]*:[^\s]*$").unwrap());
    let s = js_trim(s);
    re.is_match(s) && {
        let rest = &s[s.find(':').unwrap_or(0) + 1..];
        !(rest.starts_with("//") && rest[2..].split(['/', '?', '#']).next().unwrap_or("").is_empty())
            || s.to_ascii_lowercase().starts_with("file:")
    }
}

fn same_literal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

struct Outcome {
    value: Option<Value>,
    issues: Vec<Issue>,
}

fn aborted(issues: &[Issue]) -> bool {
    issues.iter().any(|i| i.abort)
}

fn prefixed(mut issues: Vec<Issue>, key: Value) -> Vec<Issue> {
    for i in &mut issues {
        i.path.insert(0, key.clone());
    }
    issues
}

impl Schema {
    fn with(mut self, c: Check) -> Self {
        self.checks.push(c);
        self
    }
    /// `.min(n)`: characters, items or value.
    pub fn min(self, n: impl Into<f64>) -> Self {
        self.with(Check::Min(n.into()))
    }
    pub fn max(self, n: impl Into<f64>) -> Self {
        self.with(Check::Max(n.into()))
    }
    pub fn length(self, n: impl Into<f64>) -> Self {
        self.with(Check::Len(n.into()))
    }
    pub fn trim(self) -> Self {
        self.with(Check::Trim)
    }
    /// `.regex(/src/, message?)`: `src` as written in TypeScript (its `\d` are ASCII digits).
    pub fn regex(self, src: &str, message: Option<&str>) -> Self {
        let re = Regex::new(&src.replace(r"\d", "[0-9]")).expect("regex");
        self.with(Check::Regex { re, src: src.to_string(), message: message.map(String::from) })
    }
    pub fn int(self) -> Self {
        self.with(Check::Int)
    }
    pub fn positive(self) -> Self {
        self.with(Check::Positive)
    }
    /// `.finite()`: JSON numbers always are.
    pub fn finite(self) -> Self {
        self
    }
    pub fn url(self) -> Self {
        self.with(Check::Url)
    }
    pub fn uuid(self) -> Self {
        self.with(Check::Uuid)
    }
    /// `.email()`: zod's default pattern of an address.
    pub fn email(self) -> Self {
        self.with(Check::Email)
    }
    pub fn refine(self, f: impl Fn(&Value) -> bool + Send + Sync + 'static, message: Option<&str>) -> Self {
        self.with(Check::Refine { f: Arc::new(f), message: message.map(String::from) })
    }
    pub fn optional(mut self) -> Self {
        self.optional = true;
        self
    }
    pub fn nullable(mut self) -> Self {
        self.nullable = true;
        self
    }
    pub fn default(mut self, v: Value) -> Self {
        self.default = Some(v);
        self.optional = true;
        self
    }
    /// `.strict()`: unknown keys are an error.
    pub fn strict(mut self) -> Self {
        if let Kind::Object { strict, .. } = &mut self.kind {
            *strict = true;
        }
        self
    }
    /// `.partial()`: every key optional.
    pub fn partial(mut self) -> Self {
        if let Kind::Object { fields, .. } = &mut self.kind {
            for (_, s) in fields.iter_mut() {
                s.optional = true;
            }
        }
        self
    }
    /// `.extend({...})`: keys added, or replaced.
    pub fn extend(mut self, more: Vec<(&str, Schema)>) -> Self {
        if let Kind::Object { fields, .. } = &mut self.kind {
            for (k, s) in more {
                match fields.iter_mut().find(|(n, _)| n == k) {
                    Some(slot) => slot.1 = s,
                    None => fields.push((k.to_string(), s)),
                }
            }
        }
        self
    }

    /// The literal this schema holds (a discriminated union's options).
    fn literal_of(&self, key: &str) -> Option<Value> {
        match &self.kind {
            Kind::Object { fields, .. } => fields.iter().find(|(k, _)| k == key).and_then(|(_, s)| match &s.kind {
                Kind::Literal(v) => Some(v.clone()),
                _ => None,
            }),
            _ => None,
        }
    }

    fn run(&self, v: Option<&Value>) -> Outcome {
        match v {
            None if self.default.is_some() => return Outcome { value: self.default.clone(), issues: vec![] },
            None if self.optional => return Outcome { value: None, issues: vec![] },
            Some(Value::Null) if self.nullable => return Outcome { value: Some(Value::Null), issues: vec![] },
            _ => {}
        }
        let mut out = self.parse_kind(v);
        if !self.checks.is_empty() && out.value.is_some() {
            self.run_checks(&mut out);
        }
        out
    }

    fn run_checks(&self, out: &mut Outcome) {
        let origin = match &self.kind {
            Kind::String => "string",
            Kind::Array(_) => "array",
            _ => "number",
        };
        for check in &self.checks {
            if aborted(&out.issues) {
                return;
            }
            // An array's `max` was checked before its items.
            if origin == "array" && matches!(check, Check::Max(_)) {
                continue;
            }
            let Some(value) = out.value.as_ref() else { return };
            let size = match value {
                Value::String(s) => Some(utf16_len(s)),
                Value::Array(a) => Some(a.len() as f64),
                Value::Number(n) => n.as_f64(),
                _ => None,
            };
            match check {
                Check::Trim => {
                    if let Value::String(s) = value {
                        let t = js_trim(s).to_string();
                        out.value = Some(Value::String(t));
                    }
                }
                Check::Min(n) => {
                    if size.is_some_and(|s| s < *n) {
                        out.issues.push(size_issue(true, origin, *n, true, false));
                    }
                }
                Check::Max(n) => {
                    if size.is_some_and(|s| s > *n) {
                        out.issues.push(size_issue(false, origin, *n, true, false));
                    }
                }
                Check::Len(n) => {
                    if let Some(s) = size.filter(|s| s != n) {
                        out.issues.push(size_issue(s < *n, origin, *n, true, true));
                    }
                }
                Check::Positive => {
                    if size.is_some_and(|s| s <= 0.0) {
                        out.issues.push(size_issue(true, "number", 0.0, false, false));
                    }
                }
                Check::Int => {
                    let n = size.unwrap_or(f64::NAN);
                    if n.fract() != 0.0 || !n.is_finite() {
                        let mut i = invalid_type("int", Some(value));
                        i.fields.insert(1, ("format", json!("safeint")));
                        out.issues.push(i);
                    } else if n.abs() > 9_007_199_254_740_991.0 {
                        let small = n < 0.0;
                        let limit = if small { -9_007_199_254_740_991.0 } else { 9_007_199_254_740_991.0 };
                        let (code, bound, word, cmp) = if small { ("too_small", "minimum", "small", ">=") } else { ("too_big", "maximum", "big", "<=") };
                        out.issues.push(Issue {
                            fields: vec![
                                ("code", json!(code)),
                                (bound, json!(limit as i64)),
                                ("note", json!("Integers must be within the safe integer range.")),
                                ("origin", json!("int")),
                                ("inclusive", json!(true)),
                            ],
                            path: vec![],
                            message: format!("Too {word}: expected int to be {cmp}{}", num(limit)),
                            abort: true,
                        });
                    }
                }
                Check::Regex { re, src, message } => {
                    if let Value::String(s) = value {
                        if !re.is_match(s) {
                            out.issues.push(Issue {
                                fields: vec![("origin", json!("string")), ("code", json!("invalid_format")), ("format", json!("regex")), ("pattern", json!(format!("/{src}/")))],
                                path: vec![],
                                message: message.clone().unwrap_or_else(|| format!("Invalid string: must match pattern /{src}/")),
                                abort: false,
                            });
                        }
                    }
                }
                Check::Uuid => {
                    if let Value::String(s) = value {
                        if !uuid_re().is_match(s) {
                            out.issues.push(Issue {
                                fields: vec![("origin", json!("string")), ("code", json!("invalid_format")), ("format", json!("uuid")), ("pattern", json!(UUID_PATTERN))],
                                path: vec![],
                                message: "Invalid UUID".into(),
                                abort: false,
                            });
                        }
                    }
                }
                Check::Email => {
                    if let Value::String(s) = value {
                        if !email_re().is_match(s) {
                            out.issues.push(Issue {
                                fields: vec![("origin", json!("string")), ("code", json!("invalid_format")), ("format", json!("email")), ("pattern", json!(format!("/{EMAIL_PATTERN}/")))],
                                path: vec![],
                                message: "Invalid email address".into(),
                                abort: false,
                            });
                        }
                    }
                }
                Check::Url => {
                    if let Value::String(s) = value {
                        if !url_ok(s) {
                            out.issues.push(Issue { fields: vec![("code", json!("invalid_format")), ("format", json!("url"))], path: vec![], message: "Invalid URL".into(), abort: false });
                        }
                    }
                }
                Check::Refine { f, message } => {
                    if !f(value) {
                        out.issues.push(custom(message));
                    }
                }
            }
        }
    }

    fn parse_kind(&self, v: Option<&Value>) -> Outcome {
        let fail = |i: Issue| Outcome { value: None, issues: vec![i] };
        match &self.kind {
            Kind::Unknown => match v {
                Some(v) => Outcome { value: Some(v.clone()), issues: vec![] },
                None => fail(Issue {
                    fields: vec![("code", json!("invalid_type")), ("expected", json!("nonoptional"))],
                    path: vec![],
                    message: "Invalid input: expected nonoptional, received undefined".into(),
                    abort: true,
                }),
            },
            Kind::String => match v {
                Some(Value::String(_)) => Outcome { value: v.cloned(), issues: vec![] },
                _ => fail(invalid_type("string", v)),
            },
            Kind::Number => match v {
                Some(Value::Number(_)) => Outcome { value: v.cloned(), issues: vec![] },
                _ => fail(invalid_type("number", v)),
            },
            Kind::Boolean => match v {
                Some(Value::Bool(_)) => Outcome { value: v.cloned(), issues: vec![] },
                _ => fail(invalid_type("boolean", v)),
            },
            Kind::Literal(l) => match v {
                Some(x) if same_literal(x, l) => Outcome { value: Some(l.clone()), issues: vec![] },
                _ => fail(invalid_value(vec![l.clone()])),
            },
            Kind::Enum(values) => match v {
                Some(Value::String(s)) if values.contains(s) => Outcome { value: v.cloned(), issues: vec![] },
                _ => fail(invalid_value(values.iter().map(|s| json!(s)).collect())),
            },
            Kind::Array(item) => {
                let Some(Value::Array(items)) = v else { return fail(invalid_type("array", v)) };
                for c in &self.checks {
                    if let Check::Max(n) = c {
                        if items.len() as f64 > *n {
                            return Outcome { value: Some(Value::Null), issues: vec![size_issue(false, "array", *n, true, false)] };
                        }
                    }
                }
                let mut issues = Vec::new();
                let mut out = Vec::with_capacity(items.len());
                for (i, x) in items.iter().enumerate() {
                    let r = item.run(Some(x));
                    issues.extend(prefixed(r.issues, json!(i)));
                    out.push(r.value.unwrap_or(Value::Null));
                }
                Outcome { value: Some(Value::Array(out)), issues }
            }
            Kind::Object { fields, strict } => {
                let Some(Value::Object(input)) = v else { return fail(invalid_type("object", v)) };
                let mut issues = Vec::new();
                let mut out = Map::new();
                for (k, s) in fields {
                    let r = s.run(input.get(k));
                    issues.extend(prefixed(r.issues, json!(k)));
                    if let Some(val) = r.value {
                        out.insert(k.clone(), val);
                    }
                }
                if *strict {
                    let unknown: Vec<Value> = input.keys().filter(|k| !fields.iter().any(|(f, _)| f == *k)).map(|k| json!(k)).collect();
                    if !unknown.is_empty() {
                        let message = format!(
                            "Unrecognized key{}: {}",
                            if unknown.len() > 1 { "s" } else { "" },
                            unknown.iter().map(|k| k.to_string()).collect::<Vec<_>>().join(", ")
                        );
                        issues.push(Issue { fields: vec![("code", json!("unrecognized_keys")), ("keys", Value::Array(unknown))], path: vec![], message, abort: false });
                    }
                }
                Outcome { value: Some(Value::Object(out)), issues }
            }
            Kind::Record(key, value) => {
                let Some(Value::Object(input)) = v else { return fail(invalid_type("record", v)) };
                let mut issues = Vec::new();
                let mut out = Map::new();
                for (k, x) in input {
                    // zod never copies `__proto__` into a record: the key is dropped, unchecked.
                    if k == "__proto__" {
                        continue;
                    }
                    let kr = key.run(Some(&json!(k)));
                    if !kr.issues.is_empty() {
                        issues.push(Issue {
                            fields: vec![
                                ("code", json!("invalid_key")),
                                ("origin", json!("record")),
                                ("issues", Value::Array(kr.issues.iter().map(Issue::to_json).collect())),
                            ],
                            path: vec![json!(k)],
                            message: "Invalid key in record".into(),
                            abort: true,
                        });
                        continue;
                    }
                    let r = value.run(Some(x));
                    issues.extend(prefixed(r.issues, json!(k)));
                    if let Some(val) = r.value {
                        out.insert(kr.value.and_then(|k| k.as_str().map(String::from)).unwrap_or_else(|| k.clone()), val);
                    }
                }
                Outcome { value: Some(Value::Object(out)), issues }
            }
            Kind::Union(options) => {
                let mut results = Vec::with_capacity(options.len());
                for o in options {
                    let r = o.run(v);
                    if r.issues.is_empty() {
                        return r;
                    }
                    results.push(r);
                }
                let live: Vec<&Outcome> = results.iter().filter(|r| !aborted(&r.issues)).collect();
                if live.len() == 1 {
                    let r = live[0];
                    return Outcome { value: r.value.clone(), issues: r.issues.clone() };
                }
                let errors = results.iter().map(|r| Value::Array(r.issues.iter().map(Issue::to_json).collect())).collect();
                fail(Issue { fields: vec![("code", json!("invalid_union")), ("errors", Value::Array(errors))], path: vec![], message: "Invalid input".into(), abort: true })
            }
            Kind::Discriminated { key, options } => {
                let Some(Value::Object(input)) = v else {
                    let mut i = invalid_type("object", v);
                    i.fields.swap(0, 1);
                    return fail(i);
                };
                let given = input.get(key);
                if let Some(o) = options.iter().find(|o| o.literal_of(key).is_some_and(|l| given.is_some_and(|g| same_literal(g, &l)))) {
                    return o.run(v);
                }
                let values: Vec<Value> = options.iter().filter_map(|o| o.literal_of(key)).collect();
                let expected = values.iter().map(|v| format!("'{}'", v.as_str().map(String::from).unwrap_or_else(|| quoted(v)))).collect::<Vec<_>>().join(" | ");
                fail(Issue {
                    fields: vec![
                        ("code", json!("invalid_union")),
                        ("errors", json!([])),
                        ("note", json!("No matching discriminator")),
                        ("discriminator", json!(key)),
                        ("options", Value::Array(values)),
                    ],
                    path: vec![json!(key)],
                    message: format!("Invalid discriminator value. Expected {expected}"),
                    abort: true,
                })
            }
        }
    }

    /// `schema.safeParse(value)`: the value as parsed (unknown keys removed, strings trimmed,
    /// defaults filled), or zod's issues.
    pub fn parse(&self, value: &Value) -> Result<Value, Vec<Value>> {
        let out = self.run(Some(value));
        if out.issues.is_empty() {
            Ok(out.value.unwrap_or(Value::Null))
        } else {
            Err(out.issues.iter().map(Issue::to_json).collect())
        }
    }

    /// Parsed, then read as `T`.
    pub fn validate<T: serde::de::DeserializeOwned>(&self, value: &Value) -> Result<T, Invalid> {
        let parsed = self.parse(value).map_err(Invalid)?;
        serde_json::from_value(parsed).map_err(|e| {
            Invalid(vec![json!({ "code": "custom", "path": [], "message": format!("Invalid input: {e}") })])
        })
    }
}

/// The issues of an input refused.
#[derive(Debug, Clone)]
pub struct Invalid(pub Vec<Value>);

impl Invalid {
    /// The message `defaultHook` of `apps/api/src/http.ts` makes of them:
    /// `Entrée invalide — <path|corps> : <message>` for the first three, joined by ` ; `.
    pub fn message(&self) -> String {
        let parts: Vec<String> = self
            .0
            .iter()
            .take(3)
            .map(|i| {
                let path = i["path"]
                    .as_array()
                    .map(|p| p.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join("."))
                    .unwrap_or_default();
                format!("{} : {}", if path.is_empty() { "corps" } else { &path }, i["message"].as_str().unwrap_or(""))
            })
            .collect();
        format!("Entrée invalide — {}", parts.join(" ; "))
    }

    /// `{ error: { code: 'INVALID_INPUT', message, details } }`.
    pub fn body(&self) -> Value {
        json!({ "error": { "code": "INVALID_INPUT", "message": self.message(), "details": self.0 } })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issues(s: &Schema, v: Value) -> String {
        match s.parse(&v) {
            Ok(v) => format!("ok {v}"),
            Err(i) => Value::Array(i).to_string(),
        }
    }

    // Expected outputs: zod 4.6.7 in Node, `JSON.stringify(schema.safeParse(v).error.issues)`.
    #[test]
    fn matches_zod() {
        assert_eq!(
            issues(&object(vec![("a", string())]), json!({})),
            r#"[{"expected":"string","code":"invalid_type","path":["a"],"message":"Invalid input: expected string, received undefined"}]"#
        );
        assert_eq!(
            issues(&string().min(5).max(3), json!("abcd")),
            r#"[{"origin":"string","code":"too_small","minimum":5,"inclusive":true,"path":[],"message":"Too small: expected string to have >=5 characters"},{"origin":"string","code":"too_big","maximum":3,"inclusive":true,"path":[],"message":"Too big: expected string to have <=3 characters"}]"#
        );
        assert_eq!(
            issues(&string().length(3), json!("ab")),
            r#"[{"origin":"string","code":"too_small","minimum":3,"inclusive":true,"exact":true,"path":[],"message":"Too small: expected string to have exactly 3 characters"}]"#
        );
        assert_eq!(issues(&object(vec![("a", string().trim().min(1))]), json!({"a": " x ", "b": 1})), r#"ok {"a":"x"}"#);
        assert_eq!(
            issues(&object(vec![("email", string().email())]), json!({"email": "pas-un-email"})),
            r#"[{"origin":"string","code":"invalid_format","format":"email","pattern":"/^(?:[A-Za-z0-9_'+\\-]+\\.)*[A-Za-z0-9_'+\\-]*[A-Za-z0-9_+-]@(?:[A-Za-z0-9][A-Za-z0-9\\-]*\\.)+[A-Za-z]{2,}$/","path":["email"],"message":"Invalid email address"}]"#
        );
        assert_eq!(issues(&string().email(), json!("o'neil+x@a-b.co")), r#"ok "o'neil+x@a-b.co""#);
        assert!(string().email().parse(&json!("a..b@x.fr")).is_err() && string().email().parse(&json!("é@x.fr")).is_err());
        assert_eq!(
            issues(&string().regex("^a$", None), json!("b")),
            r#"[{"origin":"string","code":"invalid_format","format":"regex","pattern":"/^a$/","path":[],"message":"Invalid string: must match pattern /^a$/"}]"#
        );
        assert_eq!(
            issues(&string().max(3).refine(|v| v == "a", Some("Image")), json!("bbbbb")),
            r#"[{"origin":"string","code":"too_big","maximum":3,"inclusive":true,"path":[],"message":"Too big: expected string to have <=3 characters"},{"code":"custom","path":[],"message":"Image"}]"#
        );
        assert_eq!(
            issues(&number().int().min(0), json!(-1.5)),
            r#"[{"expected":"int","format":"safeint","code":"invalid_type","path":[],"message":"Invalid input: expected int, received number"}]"#
        );
        assert_eq!(
            issues(&number().positive(), json!(0)),
            r#"[{"origin":"number","code":"too_small","minimum":0,"inclusive":false,"path":[],"message":"Too small: expected number to be >0"}]"#
        );
        assert_eq!(
            issues(&enumeration(&["a", "b"]), json!("c")),
            r#"[{"code":"invalid_value","values":["a","b"],"path":[],"message":"Invalid option: expected one of \"a\"|\"b\""}]"#
        );
        assert_eq!(issues(&literal(1), json!(2)), r#"[{"code":"invalid_value","values":[1],"path":[],"message":"Invalid input: expected 1"}]"#);
        assert_eq!(
            issues(&union(vec![object(vec![("kind", literal("table")), ("id", string())]), object(vec![("kind", literal("question")), ("id", string())])]), json!({"kind": "x"})),
            r#"[{"code":"invalid_union","errors":[[{"code":"invalid_value","values":["table"],"path":["kind"],"message":"Invalid input: expected \"table\""},{"expected":"string","code":"invalid_type","path":["id"],"message":"Invalid input: expected string, received undefined"}],[{"code":"invalid_value","values":["question"],"path":["kind"],"message":"Invalid input: expected \"question\""},{"expected":"string","code":"invalid_type","path":["id"],"message":"Invalid input: expected string, received undefined"}]],"path":[],"message":"Invalid input"}]"#
        );
        assert_eq!(
            issues(&union(vec![string().max(2), number(), boolean()]), json!("abc")),
            r#"[{"origin":"string","code":"too_big","maximum":2,"inclusive":true,"path":[],"message":"Too big: expected string to have <=2 characters"}]"#
        );
        let du = discriminated_union("kind", vec![object(vec![("kind", literal("a")), ("x", string())]), object(vec![("kind", literal("b"))])]);
        assert_eq!(
            issues(&object(vec![("q", du.clone())]), json!({"q": {}})),
            r#"[{"code":"invalid_union","errors":[],"note":"No matching discriminator","discriminator":"kind","options":["a","b"],"path":["q","kind"],"message":"Invalid discriminator value. Expected 'a' | 'b'"}]"#
        );
        assert_eq!(issues(&du, json!("zz")), r#"[{"code":"invalid_type","expected":"object","path":[],"message":"Invalid input: expected object, received string"}]"#);
        assert_eq!(
            issues(&record(string().max(2), number()), json!({"abc": 1})),
            r#"[{"code":"invalid_key","origin":"record","issues":[{"origin":"string","code":"too_big","maximum":2,"inclusive":true,"path":[],"message":"Too big: expected string to have <=2 characters"}],"path":["abc"],"message":"Invalid key in record"}]"#
        );
        assert_eq!(
            issues(&object(vec![("a", string())]).strict(), json!({"z": 1, "a": 2})),
            r#"[{"expected":"string","code":"invalid_type","path":["a"],"message":"Invalid input: expected string, received number"},{"code":"unrecognized_keys","keys":["z"],"path":[],"message":"Unrecognized key: \"z\""}]"#
        );
        assert_eq!(
            issues(&object(vec![("a", unknown())]), json!({})),
            r#"[{"code":"invalid_type","expected":"nonoptional","path":["a"],"message":"Invalid input: expected nonoptional, received undefined"}]"#
        );
        assert_eq!(issues(&object(vec![("a", string().max(2).default(json!("xyz"))), ("b", boolean().default(json!(true)))]), json!({})), r#"ok {"a":"xyz","b":true}"#);
        // An array too long: its items are not looked at, nothing else is checked.
        assert_eq!(
            issues(&array(string().max(1)).max(1), json!(["aa", "bb"])),
            r#"[{"origin":"array","code":"too_big","maximum":1,"inclusive":true,"path":[],"message":"Too big: expected array to have <=1 items"}]"#
        );
        assert_eq!(
            issues(&array(string().max(1)).min(5), json!(["aa"])),
            r#"[{"origin":"string","code":"too_big","maximum":1,"inclusive":true,"path":[0],"message":"Too big: expected string to have <=1 characters"},{"origin":"array","code":"too_small","minimum":5,"inclusive":true,"path":[],"message":"Too small: expected array to have >=5 items"}]"#
        );
        assert_eq!(
            issues(&object(vec![("d", number().int().min(-1).max(28).refine(|d| d.as_f64() != Some(0.0), None).optional())]), json!({"d": 0})),
            r#"[{"code":"custom","path":["d"],"message":"Invalid input"}]"#
        );
        assert_eq!(
            issues(&string().url().max(5), json!("zzzzzzzzz")),
            r#"[{"code":"invalid_format","format":"url","path":[],"message":"Invalid URL"},{"origin":"string","code":"too_big","maximum":5,"inclusive":true,"path":[],"message":"Too big: expected string to have <=5 characters"}]"#
        );
        assert!(string().url().parse(&json!("mailto:x")).is_ok());
        assert!(string().uuid().parse(&json!("6f1d2b1e-1c2d-4e5f-8a9b-0c1d2e3f4a5b")).is_ok());
        assert_eq!(issues(&string().nullable().optional(), json!(null)), "ok null");
    }

    #[test]
    fn says_it_as_hono() {
        let e = object(vec![("a", string()), ("b", object(vec![("c", number())]))]).parse(&json!({"b": {}})).unwrap_err();
        assert_eq!(
            Invalid(e).message(),
            "Entrée invalide — a : Invalid input: expected string, received undefined ; b.c : Invalid input: expected number, received undefined"
        );
        assert_eq!(Invalid(string().parse(&json!(1)).unwrap_err()).message(), "Entrée invalide — corps : Invalid input: expected string, received number");
    }
}
