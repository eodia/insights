//! Le compilateur (`packages/compiler/src`) : une question construite à la souris devient une
//! requête Trino ([`builder`]), une question SQL voit ses variables, sections et snippets rendus
//! ([`variables`]). Les règles de ligne vivent dans `eodia_base::rows`, partagées avec l'OPA.
//!
//! Il ne décide d'aucun droit — Trino les applique en interrogeant l'OPA sous l'identité du
//! lecteur — et ne place jamais une valeur autrement qu'en littéral échappé.

pub mod analytics;
pub mod builder;
pub mod dates;
pub mod expression;
pub mod variables;

pub use builder::{compile_builder, ColumnInfo, CompileContext, Compiled, CompiledSource, MetricInfo, TableInfo};
pub use variables::{expand_snippets, is_read_statement, render_sql, snippet_names};

use eodia_base::rows::CompileError;

/// What compiling may throw: a `CompileError` (the question is wrong: 400), a JavaScript
/// `RangeError` (an invalid date reached `toISOString`: Node answers 500), or a `TypeError` (a
/// filter value JavaScript cannot read, `value.some is not a function`: 500 as well).
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    Compile(String),
    Range,
    Type,
}

impl From<analytics::ValueError> for Error {
    fn from(_: analytics::ValueError) -> Self {
        Error::Type
    }
}

impl From<CompileError> for Error {
    fn from(e: CompileError) -> Self {
        Error::Compile(e.0)
    }
}

impl Error {
    pub fn compile(message: impl Into<String>) -> Self {
        Error::Compile(message.into())
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Compile(m) => f.write_str(m),
            Error::Range => f.write_str("Invalid time value"),
            Error::Type => f.write_str("TypeError"),
        }
    }
}
