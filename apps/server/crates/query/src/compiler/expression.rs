//! Les mesures personnalisées : une expression d'agrégation écrite à la main,
//! `sum(prix * quantite) / count(DISTINCT client_id)`, lue avant d'entrer dans la requête.
//!
//! Elle reste une seule expression du `SELECT` de la question : ni `;`, ni commentaire qui
//! masquerait la suite, ni parenthèse en trop qui en sortirait, ni sous-requête, ni instruction,
//! ni fenêtre, ni fonction ou référence qualifiée d'un catalogue. Ses colonnes sont résolues
//! parmi celles de la question — la source et ses jointures, telles que la personne les voit — et
//! qualifiées (`"s"."prix"`). Elle doit agréger les lignes, et ne cite une colonne que dans un
//! agrégat. Le reste (droits, lignes filtrées, colonnes masquées) est l'affaire de Trino, qui
//! exécute la requête sous l'identité de la personne.

use super::Error;
use eodia_base::rows::ident;

/// The relations an expression may cite: an alias and the names of its columns.
pub struct Scope<'a> {
    pub base: (&'a str, Vec<&'a str>),
    pub joins: Vec<(&'a str, Vec<&'a str>)>,
}

/// Trino's aggregate functions.
const AGGREGATES: &[&str] = &[
    "any_value",
    "approx_distinct",
    "approx_most_frequent",
    "approx_percentile",
    "approx_set",
    "arbitrary",
    "array_agg",
    "avg",
    "bitwise_and_agg",
    "bitwise_or_agg",
    "bitwise_xor_agg",
    "bool_and",
    "bool_or",
    "checksum",
    "corr",
    "count",
    "count_if",
    "covar_pop",
    "covar_samp",
    "entropy",
    "every",
    "geometric_mean",
    "histogram",
    "kurtosis",
    "listagg",
    "map_agg",
    "map_union",
    "max",
    "max_by",
    "merge",
    "min",
    "min_by",
    "multimap_agg",
    "numeric_histogram",
    "qdigest_agg",
    "reduce_agg",
    "regr_intercept",
    "regr_slope",
    "set_agg",
    "set_union",
    "skewness",
    "stddev",
    "stddev_pop",
    "stddev_samp",
    "sum",
    "tdigest_agg",
    "var_pop",
    "var_samp",
    "variance",
];

/// Words that open a query or a statement: an expression has no use for them.
const FORBIDDEN: &[&str] = &[
    "alter", "analyze", "call", "comment", "commit", "create", "deallocate", "delete", "deny", "describe", "drop", "except", "execute",
    "explain", "grant", "insert", "intersect", "lateral", "merge", "prepare", "refresh", "reset", "revoke", "rollback", "select", "set", "show",
    "start", "table", "truncate", "union", "unnest", "update", "use", "values", "with",
];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Space(String),
    /// A string literal, as written (quotes and doubled apostrophes included).
    Str(String),
    /// A quoted identifier, unescaped.
    Quoted(String),
    Word(String),
    Number(String),
    Punct(char),
}

fn tokenize(src: &str) -> Result<Vec<Tok>, Error> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_whitespace() {
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            out.push(Tok::Space(chars[start..i].iter().collect()));
        } else if c == '\'' || c == '"' {
            let mut value = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None if c == '\'' => return Err(Error::compile("Texte non fermé dans l'expression : il manque une apostrophe.")),
                    None => return Err(Error::compile("Nom entre guillemets non fermé dans l'expression.")),
                    Some(&q) if q == c && chars.get(i + 1) == Some(&c) => {
                        value.push(c);
                        i += 2;
                    }
                    Some(&q) if q == c => {
                        i += 1;
                        break;
                    }
                    Some(&other) => {
                        value.push(other);
                        i += 1;
                    }
                }
            }
            out.push(if c == '\'' { Tok::Str(chars[start..i].iter().collect()) } else { Tok::Quoted(value) });
        } else if (c == '-' && chars.get(i + 1) == Some(&'-')) || (c == '/' && chars.get(i + 1) == Some(&'*')) {
            return Err(Error::compile("Les commentaires ne sont pas permis dans une mesure personnalisée."));
        } else if c == ';' {
            return Err(Error::compile("Une mesure personnalisée est une seule expression, sans « ; »."));
        } else if c.is_alphabetic() || c == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Tok::Word(chars[start..i].iter().collect()));
        } else if c.is_ascii_digit() {
            while i < chars.len() {
                let d = chars[i];
                let sign = (d == '+' || d == '-') && matches!(chars[i - 1], 'e' | 'E');
                if d.is_ascii_digit() || d == '.' || d == 'e' || d == 'E' || sign {
                    i += 1;
                } else {
                    break;
                }
            }
            out.push(Tok::Number(chars[start..i].iter().collect()));
        } else {
            out.push(Tok::Punct(c));
            i += 1;
        }
    }
    Ok(out)
}

fn render(t: &Tok) -> String {
    match t {
        Tok::Space(s) | Tok::Str(s) | Tok::Word(s) | Tok::Number(s) => s.clone(),
        Tok::Quoted(name) => ident(name),
        Tok::Punct(c) => c.to_string(),
    }
}

/// An identifier as cited: unquoted, it matches whatever its case; quoted, exactly.
fn name_of(t: &Tok) -> Option<(&str, bool)> {
    match t {
        Tok::Word(w) => Some((w, false)),
        Tok::Quoted(q) => Some((q, true)),
        _ => None,
    }
}

fn matches(cited: (&str, bool), name: &str) -> bool {
    if cited.1 {
        cited.0 == name
    } else {
        cited.0.eq_ignore_ascii_case(name)
    }
}

/// Whether `expression` cites a column of one of `aliases` (`clients.ville`): a calculated column
/// that reads a join is computed once the tables are joined.
pub fn cites_a_join(expression: &str, aliases: &[&str]) -> bool {
    let Ok(toks) = tokenize(expression) else { return false };
    let sig: Vec<&Tok> = toks.iter().filter(|t| !matches!(t, Tok::Space(_))).collect();
    sig.windows(2).enumerate().any(|(k, w)| {
        let after_dot = k > 0 && *sig[k - 1] == Tok::Punct('.');
        !after_dot && *w[1] == Tok::Punct('.') && name_of(w[0]).is_some_and(|n| aliases.iter().any(|a| matches(n, a)))
    })
}

/// `expression`, checked and its columns qualified, between parentheses: what the `SELECT`
/// of a grouped question measures.
pub fn custom_measure(expression: &str, scope: &Scope) -> Result<String, Error> {
    qualify(expression, scope, true)
}

/// A calculated column that reads a join, checked and its columns qualified, between parentheses:
/// computed on each row of the joined tables.
pub fn joined_column(expression: &str, scope: &Scope) -> Result<String, Error> {
    qualify(expression, scope, false)
}

fn qualify(expression: &str, scope: &Scope, measure: bool) -> Result<String, Error> {
    let text = expression.trim();
    if text.is_empty() {
        return Err(Error::compile(if measure {
            "La mesure personnalisée demande une expression."
        } else {
            "La colonne calculée demande une expression."
        }));
    }
    let mut toks = tokenize(text)?;
    let sig: Vec<usize> = (0..toks.len()).filter(|&i| !matches!(toks[i], Tok::Space(_))).collect();
    let punct = |k: usize, c: char| sig.get(k).is_some_and(|&i| toks[i] == Tok::Punct(c));
    // For each open parenthesis, whether it is an aggregate's.
    let mut parens: Vec<bool> = vec![];
    let mut next_aggregate = false;
    let mut pending = false;
    let mut aggregated = false;
    let mut rewrites: Vec<(usize, usize, String)> = vec![];
    let mut k = 0;
    while k < sig.len() {
        let i = sig[k];
        // Just after an aggregate: its `FILTER (WHERE …)` or `WITHIN GROUP (ORDER BY …)`.
        let after_aggregate = std::mem::take(&mut pending);
        let inside = parens.iter().any(|a| *a);
        let cite = |shown: &str| -> Result<(), Error> {
            if inside || !measure {
                Ok(())
            } else {
                Err(Error::compile(format!("« {shown} » doit être dans une agrégation (sum, max, count…) : une mesure résume les lignes de chaque groupe.")))
            }
        };
        match &toks[i] {
            Tok::Punct('(') => {
                parens.push(next_aggregate);
                next_aggregate = false;
            }
            Tok::Punct(')') => {
                let closed = parens.pop().ok_or_else(|| Error::compile("Parenthèse fermante en trop dans l'expression."))?;
                pending = closed;
            }
            Tok::Word(_) | Tok::Quoted(_) if punct(k + 1, '.') => {
                let mut parts = vec![name_of(&toks[i]).expect("name")];
                let mut end = k;
                while punct(end + 1, '.') {
                    match sig.get(end + 2).and_then(|&j| name_of(&toks[j])) {
                        Some(part) => {
                            parts.push(part);
                            end += 2;
                        }
                        None => break,
                    }
                }
                let shown = parts.iter().map(|p| p.0).collect::<Vec<_>>().join(".");
                if punct(end + 1, '(') {
                    return Err(Error::compile(format!("Fonction qualifiée non permise dans une mesure personnalisée : {shown}")));
                }
                if parts.len() != 2 {
                    return Err(Error::compile(format!("« {shown} » sort de la question : une mesure ne cite que ses colonnes et celles de ses jointures.")));
                }
                let relation = std::iter::once(&scope.base)
                    .chain(scope.joins.iter())
                    .find(|(alias, _)| matches(parts[0], alias))
                    .ok_or_else(|| Error::compile(format!("Jointure inconnue dans l'expression : {}", parts[0].0)))?;
                let column = relation
                    .1
                    .iter()
                    .find(|c| matches(parts[1], c))
                    .ok_or_else(|| Error::compile(format!("Colonne inconnue ou inaccessible : {shown}")))?;
                cite(&shown)?;
                rewrites.push((i, sig[end], format!("{}.{}", ident(relation.0), ident(column))));
                k = end;
            }
            Tok::Word(w) => {
                let lower = w.to_lowercase();
                if FORBIDDEN.contains(&lower.as_str()) {
                    return Err(Error::compile(format!("« {w} » n'est pas permis dans une mesure personnalisée : ni sous-requête, ni instruction.")));
                }
                if lower == "over" {
                    return Err(Error::compile("Les fonctions de fenêtre (OVER) ne sont pas permises dans une mesure personnalisée."));
                }
                let typed = k > 0 && matches!(&toks[sig[k - 1]], Tok::Word(p) if p.eq_ignore_ascii_case("as"));
                if punct(k + 1, '(') {
                    let aggregate = AGGREGATES.contains(&lower.as_str());
                    aggregated |= aggregate;
                    next_aggregate = aggregate || (after_aggregate && (lower == "filter" || lower == "group"));
                } else if after_aggregate && lower == "within" {
                    pending = true;
                } else if !typed {
                    if let Some(column) = scope.base.1.iter().find(|c| c.eq_ignore_ascii_case(w)) {
                        cite(w)?;
                        rewrites.push((i, i, format!("{}.{}", ident(scope.base.0), ident(column))));
                    }
                }
            }
            Tok::Quoted(q) => {
                if let Some(column) = scope.base.1.iter().find(|c| **c == q.as_str()) {
                    cite(q)?;
                    rewrites.push((i, i, format!("{}.{}", ident(scope.base.0), ident(column))));
                }
            }
            _ => {}
        }
        k += 1;
    }
    if !parens.is_empty() {
        return Err(Error::compile("Parenthèses non fermées dans l'expression."));
    }
    if measure && !aggregated {
        return Err(Error::compile("Une mesure personnalisée doit agréger les lignes : sum(…), count(…), avg(…), max(…)…"));
    }
    for (from, to, text) in rewrites.into_iter().rev() {
        toks.splice(from..=to, [Tok::Word(text)]);
    }
    Ok(format!("({})", toks.iter().map(render).collect::<String>()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope<'static> {
        Scope {
            base: ("s", vec!["prix", "quantite", "client_id", "statut", "email", "Montant", "passee_le"]),
            joins: vec![("clients", vec!["id", "ville"])],
        }
    }
    fn ok(e: &str) -> String {
        custom_measure(e, &scope()).unwrap()
    }
    fn err(e: &str) -> String {
        custom_measure(e, &scope()).unwrap_err().to_string()
    }

    #[test]
    fn qualifies_the_columns_it_cites() {
        assert_eq!(ok("sum(prix * quantite) / count(distinct client_id)"), r#"(sum("s"."prix" * "s"."quantite") / count(distinct "s"."client_id"))"#);
        assert_eq!(ok(r#"max("Montant")"#), r#"(max("s"."Montant"))"#);
        assert_eq!(ok("MAX(PRIX)"), r#"(MAX("s"."prix"))"#);
        assert_eq!(ok("count(DISTINCT clients.ville)"), r#"(count(DISTINCT "clients"."ville"))"#);
        assert_eq!(ok("count(DISTINCT s . client_id)"), r#"(count(DISTINCT "s"."client_id"))"#);
    }

    #[test]
    fn keeps_literals_types_and_clauses_as_written() {
        assert_eq!(ok("count_if(statut = 'prix ''payé''')"), r#"(count_if("s"."statut" = 'prix ''payé'''))"#);
        assert_eq!(ok("approx_percentile(prix, 0.9)"), r#"(approx_percentile("s"."prix", 0.9))"#);
        assert_eq!(ok("sum(CAST(quantite AS double)) * 1e-3"), r#"(sum(CAST("s"."quantite" AS double)) * 1e-3)"#);
        assert_eq!(ok("sum(prix) FILTER (WHERE statut = 'payé')"), r#"(sum("s"."prix") FILTER (WHERE "s"."statut" = 'payé'))"#);
        assert_eq!(
            ok("listagg(statut, ', ') WITHIN GROUP (ORDER BY statut)"),
            r#"(listagg("s"."statut", ', ') WITHIN GROUP (ORDER BY "s"."statut"))"#
        );
        assert_eq!(ok("date_diff('day', min(passee_le), max(passee_le))"), r#"(date_diff('day', min("s"."passee_le"), max("s"."passee_le")))"#);
        assert_eq!(ok("CASE WHEN count(*) > 10 THEN 1 ELSE 0 END"), "(CASE WHEN count(*) > 10 THEN 1 ELSE 0 END)");
    }

    #[test]
    fn asks_for_an_aggregate() {
        assert_eq!(err("prix * quantite"), "« prix » doit être dans une agrégation (sum, max, count…) : une mesure résume les lignes de chaque groupe.");
        assert_eq!(err("round(2.5)"), "Une mesure personnalisée doit agréger les lignes : sum(…), count(…), avg(…), max(…)…");
        assert_eq!(err("sum(prix) / quantite"), "« quantite » doit être dans une agrégation (sum, max, count…) : une mesure résume les lignes de chaque groupe.");
        assert_eq!(err("  "), "La mesure personnalisée demande une expression.");
    }

    #[test]
    fn stays_one_expression() {
        assert_eq!(err("sum(prix); DROP TABLE x"), "Une mesure personnalisée est une seule expression, sans « ; ».");
        assert_eq!(err("sum(prix) -- x"), "Les commentaires ne sont pas permis dans une mesure personnalisée.");
        assert_eq!(err("sum(prix) /* x */"), "Les commentaires ne sont pas permis dans une mesure personnalisée.");
        assert_eq!(err("sum(prix)) AS x, max(email"), "Parenthèse fermante en trop dans l'expression.");
        assert_eq!(err("sum((prix)"), "Parenthèses non fermées dans l'expression.");
        assert_eq!(err("count_if(statut = 'x)"), "Texte non fermé dans l'expression : il manque une apostrophe.");
        assert_eq!(err(r#"max("prix)"#), "Nom entre guillemets non fermé dans l'expression.");
    }

    #[test]
    fn reads_nothing_outside_the_question() {
        assert_eq!(err("max((SELECT max(x) FROM t))"), "« SELECT » n'est pas permis dans une mesure personnalisée : ni sous-requête, ni instruction.");
        assert_eq!(err("count(*) + (VALUES 1)"), "« VALUES » n'est pas permis dans une mesure personnalisée : ni sous-requête, ni instruction.");
        assert_eq!(err("sum(x) FROM (TABLE boutique.public.clients)"), "« TABLE » n'est pas permis dans une mesure personnalisée : ni sous-requête, ni instruction.");
        assert_eq!(err("max(boutique.public.clients.email)"), "« boutique.public.clients.email » sort de la question : une mesure ne cite que ses colonnes et celles de ses jointures.");
        assert_eq!(err("max(autre.email)"), "Jointure inconnue dans l'expression : autre");
        assert_eq!(err("max(clients.secret)"), "Colonne inconnue ou inaccessible : clients.secret");
        assert_eq!(err("system.builtin.sum(prix)"), "Fonction qualifiée non permise dans une mesure personnalisée : system.builtin.sum");
        assert_eq!(err("sum(sum(prix)) OVER ()"), "Les fonctions de fenêtre (OVER) ne sont pas permises dans une mesure personnalisée.");
    }
}
