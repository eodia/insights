//! `GET /api/v1/history` and `GET /api/v1/performance`, as `packages/core/src/query/history.ts`
//! and `performance.ts`: the executions of the space — a person's own, everyone's for its
//! administrators who ask —, and the costliest queries of a period.

use eodia_base::db;
use eodia_base::decide::is_admin;
use eodia_base::db::Param;
use eodia_base::jsnum::{js_json_number, js_to_string};
use eodia_base::users::summary_of;
use eodia_base::{Actor, AppError, Shared};
use serde_json::{json, Value};

/// `history`'s options.
#[derive(Debug, Clone, Default)]
pub struct HistoryOptions {
    pub all: bool,
    pub origin: Option<String>,
    pub limit: Option<u32>,
    /// An execution id: the older ones only.
    pub before: Option<i64>,
    pub errors: bool,
}

/// `history`: the latest executions of the space, newest first.
pub async fn history(st: &Shared, actor: &Actor, opts: &HistoryOptions) -> Result<Vec<Value>, AppError> {
    let snap = st.snapshot().await?;
    let mut params: Vec<Param> = vec![db::p(&actor.workspace_id)];
    let mut wheres = vec!["workspace_id = $1".to_string()];
    if !(opts.all && is_admin(&snap, &actor.principal())) {
        params.push(db::p(&actor.user_id));
        wheres.push(format!("user_id = ${}", params.len()));
    }
    if let Some(origin) = opts.origin.as_deref().filter(|o| !o.is_empty()) {
        params.push(db::p(origin));
        wheres.push(format!("origin = ${}", params.len()));
    }
    if let Some(before) = opts.before.filter(|b| *b != 0) {
        params.push(db::p(&before));
        wheres.push(format!("id < ${}", params.len()));
    }
    if opts.errors {
        wheres.push("error IS NOT NULL".into());
    }
    params.push(db::p(&opts.limit.unwrap_or(100).min(500)));
    let sql = format!(
        "SELECT id, user_id, origin, question_id, sql, duration_ms, row_count, error, cached, at FROM query_execution\n     WHERE {} ORDER BY id DESC LIMIT ${}",
        wheres.join(" AND "),
        params.len()
    );
    let c = st.db().await?;
    let rows = db::many(&c, &sql, &params).await?;
    drop(c);
    let ids: Vec<Option<&str>> = rows.iter().map(|r| r.get("user_id").and_then(Value::as_str)).collect();
    let users = summary_of(st, &ids).await?;
    Ok(rows
        .iter()
        .map(|r| {
            let user = r.get("user_id").and_then(Value::as_str).filter(|u| !u.is_empty()).and_then(|u| users.get(u));
            json!({
                "id": match &r["id"] { Value::String(s) => s.clone(), Value::Number(n) => n.as_f64().map(js_to_string).unwrap_or_default(), other => other.to_string() },
                "user": user.map_or(Value::Null, |u| Value::Object(u.clone())),
                "origin": r["origin"],
                "question": r["question_id"],
                "sql": r["sql"],
                "duration_ms": r["duration_ms"],
                "rows": r["row_count"],
                "error": r["error"],
                "cached": r["cached"],
                "at": r["at"],
            })
        })
        .collect())
}

/// A run past this is slow: the time a reader stops waiting and starts wondering.
pub const SLOW_MS: i64 = 5000;

/// `Math.round`.
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}

fn rounded(v: Option<&Value>) -> Value {
    js_json_number(js_round(v.and_then(Value::as_f64).unwrap_or(0.0)))
}

fn count(v: Option<&Value>) -> Value {
    v.filter(|v| !v.is_null()).cloned().unwrap_or(json!(0))
}

/// `performance`: what a period's queries cost — `days` already a number (`NaN` refused before).
pub async fn performance(st: &Shared, actor: &Actor, days: Option<f64>, all: bool) -> Result<Value, AppError> {
    let days = js_round(days.unwrap_or(7.0)).clamp(1.0, 90.0);
    let snap = st.snapshot().await?;
    let everyone = all && is_admin(&snap, &actor.principal());
    let mut params: Vec<Param> = vec![db::p(&actor.workspace_id), db::p(&js_json_number(days))];
    if !everyone {
        params.push(db::p(&actor.user_id));
    }
    let scope = format!(
        "workspace_id = $1 AND at > now() - make_interval(days => $2::int){}",
        if everyone { "" } else { " AND user_id = $3" }
    );
    let c = st.db().await?;
    let totals = db::one(
        &c,
        &format!(
            "SELECT count(*)::int AS runs,
            count(*) FILTER (WHERE cached)::int AS cached,
            count(*) FILTER (WHERE error IS NOT NULL)::int AS errors,
            avg(duration_ms) FILTER (WHERE NOT cached)::float AS avg_ms,
            percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE NOT cached)::float AS p95_ms,
            count(*) FILTER (WHERE NOT cached AND duration_ms >= {SLOW_MS})::int AS slow
       FROM query_execution WHERE {scope}"
        ),
        &params,
    )
    .await?
    .unwrap_or_default();
    let rows = db::many(
        &c,
        &format!(
            "SELECT g.*, q.name AS question_name FROM (
       SELECT COALESCE(question_id::text, md5(sql)) AS key,
              (array_agg(question_id))[1] AS question_id,
              (array_agg(sql ORDER BY at DESC))[1] AS sql,
              count(*)::int AS runs,
              count(*) FILTER (WHERE cached)::int AS cached,
              count(*) FILTER (WHERE error IS NOT NULL)::int AS errors,
              avg(duration_ms) FILTER (WHERE NOT cached)::float AS avg_ms,
              percentile_cont(0.95) WITHIN GROUP (ORDER BY duration_ms) FILTER (WHERE NOT cached)::float AS p95_ms,
              max(duration_ms) FILTER (WHERE NOT cached)::int AS max_ms,
              sum(duration_ms) FILTER (WHERE NOT cached)::float AS total_ms,
              max(at) AS last_at
         FROM query_execution WHERE {scope}
        GROUP BY 1
     ) g LEFT JOIN question q ON q.id = g.question_id
     ORDER BY g.total_ms DESC NULLS LAST, g.runs DESC
     LIMIT 60"
        ),
        &params,
    )
    .await?;
    let present = |v: &Value| !v.is_null() && v.as_str() != Some("");
    let queries: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "key": r["key"],
                "question": if present(&r["question_id"]) && present(&r["question_name"]) {
                    json!({ "id": r["question_id"], "name": r["question_name"] })
                } else {
                    Value::Null
                },
                "sql": r["sql"],
                "runs": r["runs"],
                "cached": r["cached"],
                "errors": r["errors"],
                "avg_ms": rounded(r.get("avg_ms")),
                "p95_ms": rounded(r.get("p95_ms")),
                "max_ms": count(r.get("max_ms")),
                "total_ms": rounded(r.get("total_ms")),
                "last_at": r["last_at"],
            })
        })
        .collect();
    Ok(json!({
        "days": js_json_number(days),
        "runs": count(totals.get("runs")),
        "cached": count(totals.get("cached")),
        "errors": count(totals.get("errors")),
        "avg_ms": rounded(totals.get("avg_ms")),
        "p95_ms": rounded(totals.get("p95_ms")),
        "slow": count(totals.get("slow")),
        "slow_ms": SLOW_MS,
        "queries": queries,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_as_javascript() {
        assert_eq!(js_round(2.5), 3.0);
        assert_eq!(js_round(-2.5), -2.0);
        assert_eq!(js_round(-0.4), 0.0);
        assert_eq!(rounded(None), json!(0));
        assert_eq!(rounded(Some(&json!(12.49))), json!(12));
    }
}
