//! Les types de `packages/contracts/src` que plusieurs domaines se passent : la requête d'une
//! question (`QuestionQuery` et ses parties), la visualisation, les filtres d'un tableau de
//! bord, le résultat d'une requête. Mêmes noms JSON ; chaque objet garde dans `extra` les clés
//! qu'il ne connaît pas, pour qu'un JSON lu dans le catalogue se réécrive **à l'identique**.
//!
//! Les entiers sont des `i64` et les nombres libres des [`serde_json::Number`] : `5` reste `5`,
//! jamais `5.0`. Les cartes et paramètres d'un tableau de bord restent des objets JSON
//! ([`Card`]) : le lot « content » les typera s'il en a besoin.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Number, Value};

pub type Extra = Map<String, Value>;

/// `T | null | undefined`: absent (`None`), `null` (`Some(None)`) or a value.
pub mod nullable {
    use super::*;
    pub fn serialize<S: Serializer, T: Serialize>(v: &Option<Option<T>>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(Some(x)) => x.serialize(s),
            _ => s.serialize_none(),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
        Option::<T>::deserialize(d).map(Some)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<String>,
    pub field: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `number | 'auto'`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Bin {
    Width(Number),
    Auto(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Breakout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<String>,
    pub field: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<Bin>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Aggregation {
    #[serde(rename = "fn")]
    pub func: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<ColumnRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    /// For `custom`: a Trino SQL expression aggregating the rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<ColumnFormat>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SourceRef {
    Table { id: String },
    Question { id: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CustomColumn {
    pub name: String,
    pub expression: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Join {
    pub alias: String,
    pub source: SourceRef,
    pub kind: String,
    pub left: ColumnRef,
    pub right: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `string | number | boolean`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FilterValue {
    Text(String),
    Number(Number),
    Bool(bool),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Filter {
    Column { column: ColumnRef, op: String, values: Vec<FilterValue> },
    Sql { sql: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SortTarget {
    Aggregation { index: i64 },
    Breakout { index: i64 },
    Column { column: ColumnRef },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderBy {
    pub target: SortTarget,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuilderQuery {
    pub source: SourceRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expressions: Option<Vec<CustomColumn>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub joins: Option<Vec<Join>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filters: Option<Vec<Filter>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aggregations: Option<Vec<Aggregation>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breakouts: Option<Vec<Breakout>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fields: Option<Vec<ColumnRef>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort: Option<Vec<OrderBy>>,
    #[serde(default, with = "nullable", skip_serializing_if = "Option::is_none")]
    pub limit: Option<Option<i64>>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `string | string[] | (number | null)[]` — and, as a request's record of values or a saved
/// constraint may carry anything (`record(any)`), any other JSON read as JavaScript would
/// (`Other`), or no value at all (`Undefined`, never read from JSON).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParameterValue {
    Text(String),
    Texts(Vec<String>),
    Numbers(Vec<Option<Number>>),
    Other(Value),
    Undefined,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlVariable {
    pub name: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    #[serde(default, with = "nullable", skip_serializing_if = "Option::is_none")]
    pub default: Option<Option<ParameterValue>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_kind: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SqlQuery {
    pub sql: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<SqlVariable>>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NativeQuery {
    pub datasource: String,
    pub sql: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<SqlVariable>>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum QuestionQuery {
    Builder(BuilderQuery),
    Sql(SqlQuery),
    Native(NativeQuery),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Visualization {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Map<String, Value>>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ColumnFormat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number_style: Option<String>,
    #[serde(default, with = "nullable", skip_serializing_if = "Option::is_none")]
    pub decimals: Option<Option<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub separators: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent_ratio: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating_max: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date_pattern: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period_style: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timezone: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `{ column: ColumnRef } | { variable: string }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParameterTarget {
    Column { column: ColumnRef },
    Variable { variable: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardMapping {
    pub parameter: String,
    pub target: ParameterTarget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Constraint {
    pub target: ParameterTarget,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    pub value: ParameterValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableSearch {
    pub text: String,
    pub columns: Vec<String>,
}

/// The body of `POST /api/v1/query`, once `RunQuerySchema` passed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunQueryInput {
    pub query: QuestionQuery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Map<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub constraints: Option<Vec<Constraint>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fresh: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compare: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search: Option<TableSearch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DisplayRule {
    Filter {
        parameter: String,
        test: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<String>,
    },
    Query {
        sql: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        variables: Option<Vec<SqlVariable>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mappings: Option<Vec<CardMapping>>,
    },
    Rows {
        test: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        value: Option<i64>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayCondition {
    #[serde(rename = "match")]
    pub matching: String,
    pub rules: Vec<DisplayRule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardTab {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<DisplayCondition>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DashboardParameter {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, with = "nullable", skip_serializing_if = "Option::is_none")]
    pub default: Option<Option<ParameterValue>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiple: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub units: Option<Vec<String>>,
    /// A category or a text: the catalog column whose values the list offers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values_column: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A dashboard's card, as stored: its kind-specific keys kept as they are.
pub type Card = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResultColumn {
    pub name: String,
    pub label: String,
    pub role: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// What `POST /api/v1/query` answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QueryResult {
    pub columns: Vec<ResultColumn>,
    pub rows: Vec<Vec<Value>>,
    pub truncated: bool,
    pub duration_ms: Number,
    #[serde(flatten)]
    pub extra: Extra,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn round_trip<T: Serialize + for<'de> Deserialize<'de>>(v: Value) {
        let t: T = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{e}: {v}"));
        assert_eq!(serde_json::to_value(&t).unwrap(), v);
    }

    #[test]
    fn keeps_json_as_it_is() {
        round_trip::<QuestionQuery>(json!({
            "kind": "builder", "source": {"kind": "table", "id": "t1"},
            "joins": [{"alias": "c", "source": {"kind": "question", "id": "q"}, "kind": "left", "left": {"field": "client_id"}, "right": "_id"}],
            "filters": [{"column": {"join": "c", "field": "pays"}, "op": "is", "values": ["FR", 3, true]}, {"sql": "1 = 1"}],
            "aggregations": [{"fn": "sum", "column": {"field": "montant"}, "format": {"decimals": null, "number_style": "currency"}}],
            "breakouts": [{"field": "date", "unit": "month"}, {"field": "prix", "bin": "auto"}, {"field": "x", "bin": 2.5}],
            "sort": [{"target": {"kind": "aggregation", "index": 0}, "desc": true}],
            "limit": null,
            "future": {"kept": 1}
        }));
        round_trip::<QuestionQuery>(json!({"kind": "builder", "source": {"kind": "table", "id": "t"}, "limit": 10}));
        round_trip::<QuestionQuery>(json!({"kind": "builder", "source": {"kind": "table", "id": "t"}}));
        round_trip::<QuestionQuery>(json!({"kind": "sql", "sql": "select 1", "variables": [{"name": "d", "label": "D", "type": "date", "default": null}, {"name": "n", "label": "N", "type": "number", "default": [1, null]}]}));
        round_trip::<QuestionQuery>(json!({"kind": "native", "datasource": "ds", "sql": "select 1"}));
        round_trip::<DashboardTab>(json!({"id": "a", "label": "A", "condition": {"match": "any", "rules": [{"kind": "filter", "parameter": "p", "test": "one"}, {"kind": "rows", "test": "some"}]}}));
        round_trip::<RunQueryInput>(json!({"query": {"kind": "sql", "sql": "x"}, "constraints": [{"target": {"variable": "v"}, "type": "text", "value": ["a"]}], "limit": 5}));
    }
}
