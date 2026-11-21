//! Le job `demo_content` : le contenu de la démo — tables décrites, dossiers, questions, tableaux
//! de bord, favoris et droits de l'analyste.
//!
//! Le contenu n'est pas retapé : `demo.json` est la liste des appels que faisait `demoContent`
//! (l'ancien `demo.ts`), enregistrée une fois pour toutes ; c'est désormais la source du contenu
//! de démonstration, à modifier directement (un test vérifie ses jetons). Chaque appel est
//! rejoué ici par la même fonction de domaine (`create_question`, `save_group`…) ou le même SQL ;
//! ses arguments portent des jetons `@@…@@` : les identifiants que les appels précédents ont
//! rendus, ceux du payload, et les dates de l'histoire (calculées le jour où le job tourne).
//! Un appel dont un jeton ne vaut rien (colonne absente, `admin` absent du payload) est sauté,
//! comme le `if (!col) return` du TypeScript ; il y a une liste d'appels par combinaison des
//! tables facultatives (les collections MongoDB).

use crate::perms;
use chrono::{Datelike, Duration, NaiveDate, Utc};
use eodia_base::actor::{Actor, Via};
use eodia_base::db::{self, Param};
use eodia_base::{AppError, Shared};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::LazyLock;

static TRACE: LazyLock<Value> = LazyLock::new(|| serde_json::from_str(include_str!("demo.json")).expect("demo.json"));

const TABLE: &str = "SELECT t.id FROM db_table t JOIN datasource d ON d.id = t.datasource_id WHERE d.catalog = $1 AND t.schema_name = $2 AND t.name = $3";

/// What the tokens stand for: `None` when the value is missing (the call is then skipped).
type Bindings = HashMap<String, Option<String>>;

/// `String(value)` of JavaScript, for the payload's ids.
fn js_string(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(_) => true,
    }
}

/// The story's dates (`dayKey`, `weekKey`, `monthKey`): `n` days before today (UTC).
fn date_token(kind: &str, n: i64, today: NaiveDate) -> Option<String> {
    let d = today - Duration::days(n);
    let d = match kind {
        "day" => d,
        "week" => d - Duration::days(d.weekday().num_days_from_monday() as i64),
        "month" => d.with_day(1)?,
        _ => return None,
    };
    Some(d.format("%Y-%m-%d").to_string())
}

fn token(name: &str, b: &Bindings, today: NaiveDate) -> Option<String> {
    if let Some(v) = b.get(name) {
        return v.clone();
    }
    let (kind, n) = name.split_once(':')?;
    date_token(kind, n.parse().ok()?, today)
}

/// The tokens of a text replaced; `None` when one of them has no value.
fn text(s: &str, b: &Bindings, today: NaiveDate) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("@@") {
        let after = &rest[start + 2..];
        let Some(end) = after.find("@@") else { break };
        out.push_str(&rest[..start]);
        out.push_str(&token(&after[..end], b, today)?);
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Some(out)
}

fn resolve(v: &Value, b: &Bindings, today: NaiveDate) -> Option<Value> {
    Some(match v {
        Value::String(s) => Value::String(text(s, b, today)?),
        Value::Array(items) => Value::Array(items.iter().map(|x| resolve(x, b, today)).collect::<Option<_>>()?),
        Value::Object(map) => Value::Object(map.iter().map(|(k, x)| Some((k.clone(), resolve(x, b, today)?))).collect::<Option<_>>()?),
        other => other.clone(),
    })
}

fn str_of(v: &Value) -> String {
    v.as_str().map(String::from).unwrap_or_default()
}

fn id_of(v: &Value) -> Option<String> {
    v.get("id").and_then(Value::as_str).map(String::from)
}

async fn lookup(st: &Shared, catalog: &str, schema: &str, name: &str) -> Result<Option<String>, AppError> {
    let c = st.db().await?;
    let row = db::one(&c, TABLE, &eodia_base::params![catalog, schema, name]).await?;
    Ok(row.as_ref().and_then(|r| r.get("id")).and_then(Value::as_str).map(String::from))
}

/// One call of `demoContent`, its arguments resolved: what it returns, for the later calls.
async fn call(st: &Shared, op: &str, actor: Option<Actor>, args: &[Value]) -> Result<Option<String>, AppError> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Null);
    let actor = || actor.clone().ok_or_else(|| eodia_base::error::internal(format!("{op} : acteur absent")));
    Ok(match op {
        "one" | "exec" => {
            let params: Vec<Param> = arg(1).as_array().cloned().unwrap_or_default().into_iter().map(Param::Json).collect();
            let c = st.db().await?;
            if op == "exec" {
                db::exec(&c, &str_of(&arg(0)), &params).await?;
                None
            } else {
                db::one(&c, &str_of(&arg(0)), &params).await?.as_ref().and_then(|r| r.get("id")).and_then(Value::as_str).map(String::from)
            }
        }
        "createFolder" => id_of(&eodia_content::folders::create_folder(st, &actor()?, &arg(0)).await?),
        "createQuestion" => id_of(&eodia_content::items::create_question(st, &actor()?, &arg(0)).await?),
        "createDashboard" => id_of(&eodia_content::items::create_dashboard(st, &actor()?, &arg(0)).await?),
        "setBookmark" => {
            eodia_content::folders::set_bookmark(st, &actor()?, &str_of(&arg(0)), &str_of(&arg(1)), arg(2).as_bool() == Some(true)).await?;
            None
        }
        "saveGroup" => {
            let input = arg(0);
            Some(perms::save_group(st, &actor()?, None, input["name"].as_str().unwrap_or_default(), input["description"].as_str()).await?)
        }
        "setMembers" => {
            let users: Vec<String> = arg(1).as_array().map(|a| a.iter().map(str_of).collect()).unwrap_or_default();
            perms::set_members(st, &actor()?, &str_of(&arg(0)), &users).await?;
            None
        }
        "setDataPermission" => {
            perms::set_data_permission(st, &actor()?, &arg(0)).await?;
            None
        }
        "setQueryPermission" => {
            perms::set_query_permission(st, &actor()?, &arg(0)).await?;
            None
        }
        "setColumnRule" => {
            perms::set_column_rule(st, &actor()?, &arg(0)).await?;
            None
        }
        "saveRowPolicy" => {
            perms::save_row_policy(st, &actor()?, &arg(0)).await?;
            None
        }
        other => return Err(eodia_base::error::internal(format!("demo.json : appel inconnu {other}"))),
    })
}

/// `demoContent(core, payload)`.
pub async fn demo_content(st: &Shared, payload: &Value) -> Result<Value, AppError> {
    let trace = &*TRACE;
    let today = Utc::now().date_naive();
    let mut b: Bindings = HashMap::new();
    b.insert("user".into(), Some(js_string(payload.get("user"))));
    b.insert("arvor".into(), Some(js_string(payload.get("arvor"))));
    let care = payload.get("care").filter(|v| !v.is_null()).or(payload.get("arvor"));
    b.insert("care".into(), Some(js_string(care)));
    b.insert("analyst".into(), Some(js_string(payload.get("analyst"))));
    b.insert("admin".into(), truthy(payload.get("admin")).then(|| js_string(payload.get("admin"))));

    // Which optional tables are there decides the list of calls.
    let mut key = String::from("tables-");
    for name in trace["optional"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        let mut parts = name.splitn(3, '.');
        let (c, s, n) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        key.push(if lookup(st, c, s, n).await?.is_some() { '1' } else { '0' });
    }
    let optional: Vec<&str> = trace["optional"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let ops = trace["ops"].as_array().cloned().unwrap_or_default();
    let list = trace["variants"][&key].as_array().cloned().unwrap_or_default();

    for index in list {
        let Some(op) = index.as_u64().and_then(|i| ops.get(i as usize)) else { continue };
        let kind = op["op"].as_str().unwrap_or_default();
        let bind = op["bind"].as_str();
        let args = op["args"].as_array().cloned().unwrap_or_default();
        if kind == "table" {
            let (c, s, n) = (str_of(&args[0]), str_of(&args[1]), str_of(&args[2]));
            let id = lookup(st, &c, &s, &n).await?;
            let full = format!("{c}.{s}.{n}");
            if id.is_none() && !optional.contains(&full.as_str()) {
                return Err(AppError::new("INTERNAL", format!("Table de démo absente : {full}")));
            }
            if let Some(bind) = bind {
                b.insert(bind.into(), id);
            }
            continue;
        }
        let actor = match op.get("actor") {
            None => None,
            Some(a) => {
                let (Some(user), Some(space)) = (text(&str_of(&a["user"]), &b, today), text(&str_of(&a["space"]), &b, today)) else {
                    if let Some(bind) = bind {
                        b.insert(bind.into(), None);
                    }
                    continue;
                };
                Some(Actor::new(user, space, Via::System))
            }
        };
        let Some(Value::Array(args)) = resolve(&Value::Array(args), &b, today) else {
            if let Some(bind) = bind {
                b.insert(bind.into(), None);
            }
            continue;
        };
        let out = call(st, kind, actor, &args).await?;
        if let Some(bind) = bind {
            b.insert(bind.into(), out);
        }
    }
    Ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_is_bound_before_use() {
        let ops = TRACE["ops"].as_array().unwrap();
        let fixed = ["user", "admin", "analyst", "arvor", "care"];
        for (key, list) in TRACE["variants"].as_object().unwrap() {
            let mut bound: Vec<String> = fixed.iter().map(|s| s.to_string()).collect();
            for i in list.as_array().unwrap() {
                let op = &ops[i.as_u64().unwrap() as usize];
                let text = op.to_string();
                for part in text.split("@@").skip(1).step_by(2) {
                    let date = part.split_once(':').is_some_and(|(k, n)| ["day", "week", "month"].contains(&k) && n.parse::<i64>().is_ok());
                    assert!(date || bound.iter().any(|b| b == part), "{key} : {part} utilisé avant d'être rendu");
                }
                if let Some(bind) = op["bind"].as_str() {
                    bound.push(bind.into());
                }
            }
        }
    }

    #[test]
    fn story_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap(); // un vendredi
        assert_eq!(date_token("day", 35, today).unwrap(), "2026-10-16");
        assert_eq!(date_token("week", 0, today).unwrap(), "2026-11-16");
        assert_eq!(date_token("week", 4, today).unwrap(), "2026-11-16");
        assert_eq!(date_token("month", 560, today).unwrap(), "2025-05-01");
        let b = Bindings::from([("x".to_string(), Some("1".to_string())), ("y".to_string(), None)]);
        assert_eq!(text("a @@x@@ b @@day:1@@", &b, today).unwrap(), "a 1 b 2026-11-19");
        assert_eq!(text("@@y@@", &b, today), None);
    }
}
