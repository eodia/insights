//! L'accès au catalogue comme `packages/core/src/db.ts` (node-pg) : du SQL paramétré, des lignes
//! rendues en objets JSON **à l'identique** de ce que node-pg donne au code TypeScript —
//! `bigint` et `numeric` en nombres, `uuid` en texte, `timestamptz` en ISO (`…T…Z`, à la
//! milliseconde, comme `Date.toJSON`), `jsonb` en objet, tableaux en tableaux. Porter un
//! `core.db.many(sql, [a, b])` revient à écrire `db::many(&c, sql, &params![a, b])`.
//!
//! ```ignore
//! let c = st.db().await?;
//! let rows = db::many(&c, "SELECT id, name, created_at FROM folder WHERE workspace_id = $1", &params![ws]).await?;
//! // Une transaction :
//! let mut c = st.db().await?;
//! let t = c.transaction().await?;
//! db::exec(&t, "UPDATE …", &params![id]).await?;
//! t.commit().await?;
//! ```

use crate::error::{internal, AppError};
use crate::jsnum::{js_json_number, js_number};
use bytes::{BufMut, BytesMut};
use chrono::{DateTime, Duration, FixedOffset, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone, Utc};
use deadpool_postgres::GenericClient;
use fallible_iterator::FallibleIterator;
use postgres_protocol::types as pgt;
use postgres_types::{to_sql_checked, FromSql, IsNull, Kind, ToSql, Type};
use serde::Serialize;
use serde_json::{Map, Value};
use std::error::Error;

type BoxError = Box<dyn Error + Sync + Send>;

/// A row as node-pg gives it: column → value, in column order (a homonym keeps the last value).
pub type Row = Map<String, Value>;

/// A parameter as node-pg takes one: any JSON value, converted to the type PostgreSQL infers.
#[derive(Debug, Clone)]
pub enum Param {
    Json(Value),
    /// Raw bytes for a `bytea` (a JSON array of bytes works too).
    Bytes(Vec<u8>),
}

/// A parameter from anything serializable: `&str`, numbers, `bool`, `Option<_>`, `Vec<_>`, `Value`…
pub fn p<T: Serialize + ?Sized>(value: &T) -> Param {
    Param::Json(serde_json::to_value(value).unwrap_or(Value::Null))
}

/// `params![a, b, c]`: the parameters of a statement, each taken as node-pg would.
#[macro_export]
macro_rules! params {
    () => { [] as [$crate::db::Param; 0] };
    ($($x:expr),+ $(,)?) => { [$($crate::db::p(&$x)),+] };
}

fn js_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map(crate::jsnum::js_to_string).unwrap_or_else(|| n.to_string()),
        other => other.to_string(),
    }
}

fn as_f64(v: &Value) -> Result<f64, BoxError> {
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(|| "nombre invalide".into()),
        Value::String(s) => js_number(s).ok_or_else(|| format!("nombre invalide : {s}").into()),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        other => Err(format!("nombre attendu : {other}").into()),
    }
}

fn as_int(v: &Value) -> Result<i64, BoxError> {
    let n = as_f64(v)?;
    if n.fract() != 0.0 || !n.is_finite() {
        return Err(format!("entier attendu : {n}").into());
    }
    Ok(n as i64)
}

fn parse_uuid(s: &str) -> Result<[u8; 16], BoxError> {
    let hex: Vec<u8> = s.bytes().filter(|b| *b != b'-').collect();
    if hex.len() != 32 {
        return Err(format!("uuid invalide : {s}").into());
    }
    let mut out = [0u8; 16];
    for (i, pair) in hex.chunks(2).enumerate() {
        let text = std::str::from_utf8(pair)?;
        out[i] = u8::from_str_radix(text, 16).map_err(|_| format!("uuid invalide : {s}"))?;
    }
    Ok(out)
}

fn parse_instant(s: &str) -> Result<DateTime<FixedOffset>, BoxError> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t);
    }
    for f in ["%Y-%m-%d %H:%M:%S%.f%#z", "%Y-%m-%dT%H:%M:%S%.f%#z"] {
        if let Ok(t) = DateTime::parse_from_str(s, f) {
            return Ok(t);
        }
    }
    // No offset: local time, as `new Date('2024-01-02T03:04')` reads it.
    let naive = parse_naive(s)?;
    Local.from_local_datetime(&naive).earliest().map(|t| t.fixed_offset()).ok_or_else(|| format!("instant invalide : {s}").into())
}

fn parse_naive(s: &str) -> Result<NaiveDateTime, BoxError> {
    for f in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"] {
        if let Ok(t) = NaiveDateTime::parse_from_str(s, f) {
            return Ok(t);
        }
    }
    NaiveDate::parse_from_str(s.get(..10).unwrap_or(s), "%Y-%m-%d")
        .map(|d| d.and_time(NaiveTime::MIN))
        .map_err(|_| format!("date invalide : {s}").into())
}

fn encode(v: &Value, ty: &Type, out: &mut BytesMut) -> Result<IsNull, BoxError> {
    if v.is_null() {
        return Ok(IsNull::Yes);
    }
    match ty.kind() {
        Kind::Array(member) => {
            let Value::Array(items) = v else { return Err(format!("tableau attendu pour {ty}").into()) };
            let dims = [pgt::ArrayDimension { len: i32::try_from(items.len())?, lower_bound: 1 }];
            pgt::array_to_sql(
                dims,
                member.oid(),
                items.iter(),
                |e, buf| {
                    Ok(match encode(e, member, buf)? {
                        IsNull::Yes => postgres_protocol::IsNull::Yes,
                        IsNull::No => postgres_protocol::IsNull::No,
                    })
                },
                out,
            )?;
            return Ok(IsNull::No);
        }
        Kind::Domain(inner) => return encode(v, inner, out),
        Kind::Enum(_) => {
            out.put_slice(js_text(v).as_bytes());
            return Ok(IsNull::No);
        }
        _ => {}
    }
    match *ty {
        Type::BOOL => {
            let b = match v {
                Value::Bool(b) => *b,
                Value::String(s) => matches!(s.as_str(), "true" | "t" | "1" | "yes" | "on"),
                other => as_f64(other)? != 0.0,
            };
            pgt::bool_to_sql(b, out);
        }
        Type::INT2 => pgt::int2_to_sql(i16::try_from(as_int(v)?)?, out),
        Type::INT4 => pgt::int4_to_sql(i32::try_from(as_int(v)?)?, out),
        Type::INT8 => pgt::int8_to_sql(as_int(v)?, out),
        Type::OID => pgt::oid_to_sql(u32::try_from(as_int(v)?)?, out),
        Type::FLOAT4 => pgt::float4_to_sql(as_f64(v)? as f32, out),
        Type::FLOAT8 => pgt::float8_to_sql(as_f64(v)?, out),
        Type::NUMERIC => {
            let text = js_text(v);
            let d: rust_decimal::Decimal = text.trim().parse().or_else(|_| rust_decimal::Decimal::from_scientific(text.trim()))?;
            return d.to_sql(ty, out);
        }
        Type::UUID => pgt::uuid_to_sql(parse_uuid(&js_text(v))?, out),
        Type::JSON => out.put_slice(json_text(v).as_bytes()),
        Type::JSONB => {
            out.put_u8(1);
            out.put_slice(json_text(v).as_bytes());
        }
        Type::TIMESTAMPTZ => {
            let t = match v {
                Value::Number(n) => Utc.timestamp_millis_opt(n.as_f64().unwrap_or(0.0) as i64).single().ok_or("instant invalide")?.fixed_offset(),
                other => parse_instant(&js_text(other))?,
            };
            return t.with_timezone(&Utc).to_sql(ty, out);
        }
        Type::TIMESTAMP => return parse_naive(&js_text(v))?.to_sql(ty, out),
        Type::DATE => {
            let text = js_text(v);
            let d = NaiveDate::parse_from_str(text.get(..10).unwrap_or(&text), "%Y-%m-%d").map_err(|_| format!("date invalide : {text}"))?;
            return d.to_sql(ty, out);
        }
        Type::BYTEA => match v {
            Value::Array(items) => {
                let bytes: Result<Vec<u8>, BoxError> = items.iter().map(|b| Ok(u8::try_from(as_int(b)?)?)).collect();
                pgt::bytea_to_sql(&bytes?, out);
            }
            other => pgt::bytea_to_sql(js_text(other).as_bytes(), out),
        },
        Type::INET | Type::CIDR => {
            let text = js_text(v);
            let (addr, mask) = match text.split_once('/') {
                Some((a, m)) => (a.parse::<std::net::IpAddr>()?, Some(m.parse::<u8>()?)),
                None => (text.parse::<std::net::IpAddr>()?, None),
            };
            let full = if addr.is_ipv4() { 32 } else { 128 };
            pgt::inet_to_sql(addr, mask.unwrap_or(full), out);
        }
        // text, varchar, char, name, unknown, citext and the like: the text itself.
        _ => out.put_slice(js_text(v).as_bytes()),
    }
    Ok(IsNull::No)
}

/// A JSON parameter: a string goes as written (node-pg sends it so), anything else serialized.
fn json_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

impl ToSql for Param {
    fn to_sql(&self, ty: &Type, out: &mut BytesMut) -> Result<IsNull, BoxError> {
        match self {
            Param::Json(v) => encode(v, ty, out),
            Param::Bytes(b) if *ty == Type::BYTEA => {
                pgt::bytea_to_sql(b, out);
                Ok(IsNull::No)
            }
            Param::Bytes(b) => encode(&Value::String(String::from_utf8_lossy(b).into_owned()), ty, out),
        }
    }
    fn accepts(_: &Type) -> bool {
        true
    }
    to_sql_checked!();
}

/// A value as node-pg reads it, then as `JSON.stringify` writes it.
pub struct Js(pub Value);

fn iso(t: DateTime<Utc>) -> Value {
    Value::String(t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

const PG_EPOCH_MICROS: i64 = 946_684_800_000_000;

fn decode(ty: &Type, raw: &[u8]) -> Result<Value, BoxError> {
    match ty.kind() {
        Kind::Array(member) => {
            let array = pgt::array_from_sql(raw)?;
            let mut values = array.values();
            let mut out = vec![];
            while let Some(v) = values.next()? {
                out.push(match v {
                    None => Value::Null,
                    Some(bytes) => decode(member, bytes)?,
                });
            }
            return Ok(Value::Array(out));
        }
        Kind::Domain(inner) => return decode(inner, raw),
        Kind::Enum(_) => return Ok(Value::String(std::str::from_utf8(raw)?.to_string())),
        _ => {}
    }
    Ok(match *ty {
        Type::BOOL => Value::Bool(pgt::bool_from_sql(raw)?),
        Type::INT2 => Value::from(pgt::int2_from_sql(raw)?),
        Type::INT4 => Value::from(pgt::int4_from_sql(raw)?),
        Type::OID => Value::from(pgt::oid_from_sql(raw)?),
        Type::INT8 => js_json_number(pgt::int8_from_sql(raw)? as f64),
        Type::FLOAT4 => js_json_number(pgt::float4_from_sql(raw)? as f64),
        Type::FLOAT8 => js_json_number(pgt::float8_from_sql(raw)?),
        Type::NUMERIC => {
            let d = rust_decimal::Decimal::from_sql(ty, raw)?;
            js_number(&d.to_string()).map(js_json_number).unwrap_or(Value::Null)
        }
        Type::UUID => {
            let b = pgt::uuid_from_sql(raw)?;
            let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
            Value::String(format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32]))
        }
        Type::JSON => serde_json::from_slice(raw)?,
        Type::JSONB => serde_json::from_slice(raw.get(1..).unwrap_or_default())?,
        Type::TIMESTAMPTZ => {
            let micros = pgt::timestamp_from_sql(raw)?;
            if micros == i64::MAX || micros == i64::MIN {
                return Ok(Value::Null);
            }
            iso(Utc.timestamp_micros(micros + PG_EPOCH_MICROS).single().ok_or("instant hors limites")?.with_nanosecond_floor())
        }
        Type::TIMESTAMP => {
            let micros = pgt::timestamp_from_sql(raw)?;
            if micros == i64::MAX || micros == i64::MIN {
                return Ok(Value::Null);
            }
            // node-pg reads a timestamp without zone as local time.
            let naive = DateTime::from_timestamp_micros(micros + PG_EPOCH_MICROS).ok_or("instant hors limites")?.naive_utc();
            match Local.from_local_datetime(&naive).earliest() {
                Some(t) => iso(t.with_timezone(&Utc).with_nanosecond_floor()),
                None => Value::Null,
            }
        }
        Type::DATE => {
            // node-pg makes a local midnight of it.
            let days = pgt::date_from_sql(raw)?;
            if days == i32::MAX || days == i32::MIN {
                return Ok(Value::Null);
            }
            let day = NaiveDate::from_ymd_opt(2000, 1, 1).unwrap() + Duration::days(days as i64);
            match Local.from_local_datetime(&day.and_time(NaiveTime::MIN)).earliest() {
                Some(t) => iso(t.with_timezone(&Utc)),
                None => Value::Null,
            }
        }
        Type::TIME => {
            let micros = pgt::time_from_sql(raw)?;
            let t = NaiveTime::MIN + Duration::microseconds(micros);
            Value::String(if micros % 1_000_000 == 0 { t.format("%H:%M:%S").to_string() } else { t.format("%H:%M:%S%.f").to_string() })
        }
        Type::INTERVAL => interval(raw)?,
        Type::BYTEA => serde_json::json!({ "type": "Buffer", "data": pgt::bytea_from_sql(raw) }),
        Type::INET | Type::CIDR => {
            let inet = pgt::inet_from_sql(raw)?;
            let full = if inet.addr().is_ipv4() { 32 } else { 128 };
            Value::String(if inet.netmask() == full && *ty == Type::INET { inet.addr().to_string() } else { format!("{}/{}", inet.addr(), inet.netmask()) })
        }
        _ => Value::String(String::from_utf8_lossy(raw).into_owned()),
    })
}

/// `postgres-interval`'s object, as `JSON.stringify` writes it: only the parts that are not zero.
fn interval(raw: &[u8]) -> Result<Value, BoxError> {
    if raw.len() != 16 {
        return Err("intervalle invalide".into());
    }
    let micros = i64::from_be_bytes(raw[0..8].try_into()?);
    let days = i32::from_be_bytes(raw[8..12].try_into()?);
    let months = i32::from_be_bytes(raw[12..16].try_into()?);
    let mut out = Map::new();
    let mut put = |k: &str, v: i64| {
        if v != 0 {
            out.insert(k.into(), Value::from(v));
        }
    };
    put("years", (months / 12) as i64);
    put("months", (months % 12) as i64);
    put("days", days as i64);
    put("hours", micros / 3_600_000_000);
    put("minutes", (micros / 60_000_000) % 60);
    put("seconds", (micros / 1_000_000) % 60);
    let ms = (micros % 1_000_000) as f64 / 1000.0;
    if ms != 0.0 {
        out.insert("milliseconds".into(), js_json_number(ms));
    }
    Ok(Value::Object(out))
}

trait FloorMillis {
    fn with_nanosecond_floor(self) -> Self;
}

impl FloorMillis for DateTime<Utc> {
    /// A JS `Date` keeps milliseconds: the microseconds are dropped, not rounded.
    fn with_nanosecond_floor(self) -> Self {
        use chrono::Timelike;
        let ns = self.nanosecond();
        self.with_nanosecond(ns - ns % 1_000_000).unwrap_or(self)
    }
}

impl<'a> FromSql<'a> for Js {
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, BoxError> {
        decode(ty, raw).map(Js)
    }
    fn from_sql_null(_: &Type) -> Result<Self, BoxError> {
        Ok(Js(Value::Null))
    }
    fn accepts(_: &Type) -> bool {
        true
    }
}

/// A row as node-pg gives it.
pub fn row_json(row: &tokio_postgres::Row) -> Result<Row, AppError> {
    let mut out = Map::new();
    for (i, col) in row.columns().iter().enumerate() {
        let Js(v) = row.try_get::<_, Js>(i).map_err(internal)?;
        out.insert(col.name().to_string(), v);
    }
    Ok(out)
}

fn refs(params: &[Param]) -> Vec<&(dyn ToSql + Sync)> {
    params.iter().map(|p| p as &(dyn ToSql + Sync)).collect()
}

/// `db.many`: every row. The statement is prepared once per connection.
pub async fn many<C: GenericClient + Sync>(c: &C, sql: &str, params: &[Param]) -> Result<Vec<Row>, AppError> {
    let stmt = c.prepare_cached(sql).await.map_err(internal)?;
    let rows = c.query(&stmt, &refs(params)).await.map_err(internal)?;
    rows.iter().map(row_json).collect()
}

/// `db.one`: the first row, if any.
pub async fn one<C: GenericClient + Sync>(c: &C, sql: &str, params: &[Param]) -> Result<Option<Row>, AppError> {
    Ok(many(c, sql, params).await?.into_iter().next())
}

/// `db.exec`: the number of rows touched.
pub async fn exec<C: GenericClient + Sync>(c: &C, sql: &str, params: &[Param]) -> Result<u64, AppError> {
    let stmt = c.prepare_cached(sql).await.map_err(internal)?;
    c.execute(&stmt, &refs(params)).await.map_err(internal)
}

/// The raw rows, for typed reads (`row.get::<_, String>(0)`).
pub async fn rows<C: GenericClient + Sync>(c: &C, sql: &str, params: &[Param]) -> Result<Vec<tokio_postgres::Row>, AppError> {
    let stmt = c.prepare_cached(sql).await.map_err(internal)?;
    c.query(&stmt, &refs(params)).await.map_err(internal)
}

/// A PostgreSQL error code (`23505`…), to turn a constraint into a readable refusal.
pub fn sql_state(err: &tokio_postgres::Error) -> Option<&str> {
    err.code().map(|c| c.code())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_as_node_pg_sends() {
        let mut b = BytesMut::new();
        assert!(matches!(encode(&Value::Null, &Type::TEXT, &mut b).unwrap(), IsNull::Yes));
        encode(&serde_json::json!(12), &Type::TEXT, &mut b).unwrap();
        assert_eq!(&b[..], b"12");
        b.clear();
        encode(&serde_json::json!("11111111-2222-3333-4444-555555555555"), &Type::UUID, &mut b).unwrap();
        assert_eq!(b.len(), 16);
        b.clear();
        encode(&serde_json::json!({ "a": 1 }), &Type::JSONB, &mut b).unwrap();
        assert_eq!(&b[..], b"\x01{\"a\":1}");
        b.clear();
        assert!(encode(&serde_json::json!(1.5), &Type::INT4, &mut b).is_err());
        b.clear();
        encode(&serde_json::json!(["a", "b"]), &Type::TEXT_ARRAY, &mut b).unwrap();
        assert!(!b.is_empty());
    }

    #[test]
    fn decodes_as_node_pg_reads() {
        let mut b = BytesMut::new();
        pgt::uuid_to_sql(parse_uuid("11111111-2222-3333-4444-555555555555").unwrap(), &mut b);
        assert_eq!(decode(&Type::UUID, &b).unwrap(), serde_json::json!("11111111-2222-3333-4444-555555555555"));
        let mut b = BytesMut::new();
        pgt::int8_to_sql(42, &mut b);
        assert_eq!(decode(&Type::INT8, &b).unwrap(), serde_json::json!(42));
        let mut b = BytesMut::new();
        // 2024-01-02T03:04:05.123456Z
        let t = Utc.with_ymd_and_hms(2024, 1, 2, 3, 4, 5).unwrap() + Duration::microseconds(123_456);
        t.to_sql(&Type::TIMESTAMPTZ, &mut b).unwrap();
        assert_eq!(decode(&Type::TIMESTAMPTZ, &b).unwrap(), serde_json::json!("2024-01-02T03:04:05.123Z"));
        let mut b = BytesMut::new();
        b.put_u8(1);
        b.put_slice(b"{\"x\":[1,2]}");
        assert_eq!(decode(&Type::JSONB, &b).unwrap(), serde_json::json!({ "x": [1, 2] }));
        let d = rust_decimal::Decimal::new(12_3450, 4);
        let mut b = BytesMut::new();
        d.to_sql(&Type::NUMERIC, &mut b).unwrap();
        assert_eq!(decode(&Type::NUMERIC, &b).unwrap(), serde_json::json!(12.345));
    }

    #[test]
    fn interval_as_postgres_interval() {
        let mut raw = vec![];
        raw.extend_from_slice(&(3_723_500_000i64).to_be_bytes());
        raw.extend_from_slice(&2i32.to_be_bytes());
        raw.extend_from_slice(&14i32.to_be_bytes());
        assert_eq!(interval(&raw).unwrap(), serde_json::json!({ "years": 1, "months": 2, "days": 2, "hours": 1, "minutes": 2, "seconds": 3, "milliseconds": 500 }));
    }
}
