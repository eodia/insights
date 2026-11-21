//! The assistant's advice on a query (`adviseQuery` of `packages/core/src/query/performance.ts`):
//! its plan read by Trino under the person's own name — what they cannot read, they cannot have
//! analysed —, its times from the history, then the advice.

use std::sync::LazyLock;

use eodia_base::db;
use eodia_base::error::{internal, invalid};
use eodia_base::trino::{self, Statement};
use eodia_base::{params, Actor, AppError, Shared};
use regex::Regex;
use serde_json::{json, Value};

use crate::attachments::js_trim;
use crate::copilot::{js_str, trino_message};
use crate::providers::{provider_for, utf16_prefix};
use crate::summary::ask;

const ADVICE_SYSTEM: &str = "Tu es l'expert des performances de Trino au sein d'eodia insights, un outil de BI où toute requête passe par Trino (connecteurs PostgreSQL, MySQL, SQL Server, Oracle, Snowflake, MongoDB, Iceberg…).
On te donne une requête SQL Trino, son plan (EXPLAIN, estimations) et ses temps mesurés. Réponds en français, en Markdown, brièvement :

## Diagnostic
Deux ou trois phrases : ce qui coûte, d'après le plan (scans complets, jointures, agrégations, échanges entre nœuds, filtres non poussés à la source…).

## Actions
Une liste numérotée, de la plus rentable à la moins, chacune concrète et applicable : filtrer plus tôt ou sur une colonne de partition, ne lire que les colonnes utiles, filtres poussés à la source (types compatibles, pas de fonction sur la colonne filtrée), ordre et type des jointures, approx_distinct et consorts, index ou partitionnement côté source, table Iceberg ou vue matérialisée pour un calcul répété, cache des résultats d'insights (durée de cache de la question ou du tableau de bord), préchargement d'un tableau de bord.
N'invente rien que le plan ou la requête ne montre pas ; dis-le quand la requête est déjà raisonnable.

## Requête réécrite
Seulement si une réécriture aide : la requête complète dans un bloc ```sql, même résultat, mêmes colonnes. Sinon, omets cette section.";

fn answer_in(locale: &str) -> &'static str {
    match locale {
        "en" => "Answer in English, headings included (Diagnosis, Actions, Rewritten query).",
        "es" => "Responde en español, títulos incluidos (Diagnóstico, Acciones, Consulta reescrita).",
        _ => "Réponds en français.",
    }
}

/// A query the plan may be asked of: one statement that reads.
fn read_only(sql: &str) -> Result<String, AppError> {
    static END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r";\s*$").unwrap());
    static COMMENTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"--[^\n]*|/\*[\s\S]*?\*/").unwrap());
    static READ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(select|with|values|table|\()").unwrap());
    let body = END.replace(js_trim(sql), "").to_string();
    let bare = COMMENTS.replace_all(&body, " ");
    if !READ.is_match(js_trim(&bare)) || body.contains(';') {
        return Err(invalid("Seule une requête de lecture (SELECT, WITH…) peut être analysée.", None));
    }
    Ok(body)
}

/// `Math.round`.
fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

pub async fn advise_query(st: &Shared, actor: &Actor, sql: &str, locale: &str) -> Result<Value, AppError> {
    static DENIED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)access denied|permission|not allowed|cannot (select|access)").unwrap());
    let Some(provider) = provider_for(&st.cfg.ai) else {
        return Err(AppError::new("AI_DISABLED", "L'assistant n'est pas configuré sur cette instance (clé de fournisseur absente)."));
    };
    let body = read_only(sql)?;
    let statement = format!("EXPLAIN {body}");
    let user = actor.principal();
    let mut s = Statement::new(&statement, &user);
    s.timeout_ms = 60_000;
    let (plan, plan_error) = match trino::run_statement(st.clone(), s).await {
        Ok(res) => {
            let lines: Vec<String> = res
                .data
                .iter()
                .map(|r| match r.first() {
                    None | Some(Value::Null) => String::new(),
                    v => js_str(v),
                })
                .collect();
            (Some(lines.join("\n")), None)
        }
        Err(e) => {
            let message = trino_message(e);
            if DENIED.is_match(&message) {
                return Err(AppError::new(
                    "DATA_ACCESS_DENIED",
                    "Vous ne pouvez pas lire toutes les tables de cette requête : elle ne peut pas être analysée.",
                ));
            }
            (None, Some(message))
        }
    };
    let c = st.db().await?;
    let stats = db::one(
        &c,
        "SELECT count(*)::int AS runs, avg(duration_ms) FILTER (WHERE NOT cached)::float AS avg_ms, max(duration_ms)::int AS max_ms, max(row_count)::int AS rows
       FROM query_execution WHERE workspace_id = $1 AND md5(sql) = md5($2) AND at > now() - interval '30 days'",
        &params![actor.workspace_id, body],
    )
    .await?;
    drop(c);
    let get = |k: &str| stats.as_ref().and_then(|s| s.get(k)).filter(|v| !v.is_null()).cloned();
    let runs = get("runs").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let measured = if runs != 0.0 {
        format!(
            "Exécutée {} fois en 30 jours : {} ms en moyenne, {} ms au plus, jusqu'à {} lignes.",
            js_str(get("runs").as_ref()),
            eodia_base::jsnum::js_to_string(round(get("avg_ms").and_then(|v| v.as_f64()).unwrap_or(0.0))),
            get("max_ms").map(|v| js_str(Some(&v))).unwrap_or_else(|| "0".into()),
            get("rows").map(|v| js_str(Some(&v))).unwrap_or_else(|| "?".into()),
        )
    } else {
        "Pas encore de mesure dans l’historique.".to_string()
    };
    // The plan is long on big queries: its head says the most.
    let shown_plan = match plan.as_deref().filter(|p| !p.is_empty()) {
        Some(p) if p.encode_utf16().count() > 24_000 => format!("{}\n…", utf16_prefix(p, 24_000)),
        Some(p) => p.to_string(),
        None => format!("(plan indisponible : {})", plan_error.as_deref().unwrap_or("inconnu")),
    };
    let message = format!("Requête :\n```sql\n{body}\n```\n\nTemps : {measured}\n\nPlan :\n```\n{shown_plan}\n```\n\n{}", answer_in(locale));
    let advice = ask(st, actor, &provider, ADVICE_SYSTEM, message, "performance").await.map_err(internal)?;
    let advice = if advice.is_empty() { "Aucun conseil : la requête semble déjà raisonnable.".to_string() } else { advice };
    Ok(json!({ "advice": advice, "plan": plan }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_reading_statement() {
        assert_eq!(read_only("  select 1 ;  ").unwrap(), "select 1 ");
        assert!(read_only("-- c\n/* x */ WITH a AS (SELECT 1) SELECT * FROM a").is_ok());
        assert!(read_only("delete from t").is_err());
        assert!(read_only("select 1; select 2").is_err());
        assert_eq!(round(2.5), 3.0);
    }
}
