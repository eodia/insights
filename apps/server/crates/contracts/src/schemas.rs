//! Les schémas zod de `packages/contracts/src/{schemas,delivery,themes}.ts`, un pour un, mêmes
//! noms (en MAJUSCULES : `RunQuerySchema` → [`RUN_QUERY`]). Les schémas écrits dans les routes
//! (`apps/api/src/routes/*.ts`) se portent dans le crate du domaine avec [`crate::zod`].

use crate::constants::*;
use crate::zod::*;
use serde_json::json;
use std::sync::LazyLock;

type S = LazyLock<Schema>;

fn n(v: i64) -> f64 {
    v as f64
}

fn id() -> Schema {
    string().min(1).max(64)
}
fn name() -> Schema {
    string().trim().min(1).max(200)
}
fn day() -> Schema {
    string().regex(r"^\d{4}-\d{2}-\d{2}$", None)
}
fn color() -> Schema {
    enumeration(LOOK_COLORS).nullable()
}
fn hex() -> Schema {
    string().regex("^#[0-9a-fA-F]{6}$", None)
}

pub static ICON: S = LazyLock::new(|| {
    let img = regex::Regex::new(r"^img:(https?://|data:image/(png|jpeg|webp|gif|svg\+xml);base64,)").unwrap();
    string().max(20_000).refine(
        move |v| v.as_str().is_none_or(|s| !s.starts_with("img:") || img.is_match(s)),
        Some("Image : une adresse https ou une image envoyée."),
    )
});

pub static COLUMN_REF: S = LazyLock::new(|| object(vec![("join", string().max(64).optional()), ("field", string().min(1).max(256))]));

pub static SOURCE_REF: S = LazyLock::new(|| {
    union(vec![
        object(vec![("kind", literal("table")), ("id", id())]),
        object(vec![("kind", literal("question")), ("id", id())]),
    ])
});

fn filter_value() -> Schema {
    union(vec![string().max(2000), number(), boolean()])
}

pub static FILTER: S = LazyLock::new(|| {
    union(vec![
        object(vec![("column", COLUMN_REF.clone()), ("op", enumeration(FILTER_OPS)), ("values", array(filter_value()).max(500))]),
        object(vec![("sql", string().min(1).max(4000))]),
    ])
});

pub static COLUMN_FORMAT: S = LazyLock::new(|| {
    object(vec![
        ("number_style", enumeration(NUMBER_STYLES)),
        ("decimals", number().int().min(0).max(10).nullable()),
        ("currency", string().length(3)),
        ("prefix", string().max(20)),
        ("suffix", string().max(20)),
        ("separators", boolean()),
        ("percent_ratio", boolean()),
        ("duration_unit", enumeration(&["ms", "s", "min", "h", "d"])),
        ("rating_max", number().int().min(1).max(10)),
        ("date_style", enumeration(DATE_STYLES)),
        ("date_pattern", string().max(60)),
        ("period_style", enumeration(PERIOD_STYLES)),
        ("time", enumeration(&["none", "minutes", "seconds"])),
        ("default_unit", enumeration(&["day", "week", "month", "quarter", "year"])),
        ("timezone", string().max(60)),
    ])
    .partial()
});

pub static BUILDER_QUERY: S = LazyLock::new(|| {
    let units: Vec<&str> = TEMPORAL_UNITS.iter().chain(TEMPORAL_EXTRACTIONS).copied().collect();
    object(vec![
        ("kind", literal("builder")),
        ("source", SOURCE_REF.clone()),
        ("expressions", array(object(vec![("name", string().min(1).max(120)), ("expression", string().min(1).max(4000))])).max(20).optional()),
        (
            "joins",
            array(object(vec![
                ("alias", string().min(1).max(64)),
                ("source", SOURCE_REF.clone()),
                ("kind", enumeration(JOIN_KINDS)),
                ("left", COLUMN_REF.clone()),
                ("right", string().min(1).max(256)),
                ("explicit", boolean().optional()),
            ]))
            .max(n(query_limits::JOINS))
            .optional(),
        ),
        ("filters", array(FILTER.clone()).max(n(query_limits::FILTERS)).optional()),
        (
            "aggregations",
            array(object(vec![
                ("fn", enumeration(AGGREGATION_FNS)),
                ("column", COLUMN_REF.clone().optional()),
                ("metric", id().optional()),
                ("expression", string().min(1).max(4000).optional()),
                ("label", string().max(200).optional()),
                ("format", COLUMN_FORMAT.clone().optional()),
            ]))
            .max(n(query_limits::AGGREGATIONS))
            .optional(),
        ),
        (
            "breakouts",
            array(COLUMN_REF.clone().extend(vec![
                ("unit", enumeration(&units).optional()),
                ("bin", union(vec![number().positive(), literal("auto")]).optional()),
            ]))
            .max(n(query_limits::BREAKOUTS))
            .optional(),
        ),
        ("fields", array(COLUMN_REF.clone()).max(n(query_limits::FIELDS)).optional()),
        (
            "sort",
            array(object(vec![
                (
                    "target",
                    union(vec![
                        object(vec![("kind", literal("aggregation")), ("index", number().int().min(0))]),
                        object(vec![("kind", literal("breakout")), ("index", number().int().min(0))]),
                        object(vec![("kind", literal("column")), ("column", COLUMN_REF.clone())]),
                    ]),
                ),
                ("desc", boolean().optional()),
            ]))
            .max(n(query_limits::SORT))
            .optional(),
        ),
        ("limit", number().int().positive().max(1_000_000).nullable().optional()),
    ])
});

pub static PARAMETER_VALUE: S = LazyLock::new(|| {
    union(vec![string().max(2000), array(string().max(2000)).max(500), array(number().nullable()).max(2)])
});

pub static SQL_VARIABLE: S = LazyLock::new(|| {
    object(vec![
        ("name", string().min(1).max(64)),
        ("label", string().max(200)),
        ("type", enumeration(SQL_VARIABLE_TYPES)),
        ("required", boolean().optional()),
        ("default", PARAMETER_VALUE.clone().nullable().optional()),
        ("column", string().max(500).optional()),
        ("column_kind", enumeration(SQL_FILTER_KINDS).optional()),
    ])
});

fn card_mapping() -> Schema {
    object(vec![
        ("parameter", string().min(1).max(64)),
        (
            "target",
            union(vec![
                object(vec![("column", object(vec![("field", string().min(1).max(256)), ("join", string().max(64).optional())]))]),
                object(vec![("variable", string().min(1).max(64))]),
            ]),
        ),
    ])
}

pub static DISPLAY_CONDITION: S = LazyLock::new(|| {
    object(vec![
        ("match", enumeration(&["all", "any"])),
        (
            "rules",
            array(discriminated_union(
                "kind",
                vec![
                    object(vec![
                        ("kind", literal("filter")),
                        ("parameter", string().min(1).max(64)),
                        ("test", enumeration(FILTER_TESTS)),
                        ("value", string().max(500).optional()),
                    ]),
                    object(vec![
                        ("kind", literal("query")),
                        ("sql", string().min(1).max(n(condition_limits::SQL))),
                        ("variables", array(SQL_VARIABLE.clone()).max(n(query_limits::VARIABLES)).optional()),
                        ("mappings", array(card_mapping()).max(16).optional()),
                    ]),
                    object(vec![
                        ("kind", literal("rows")),
                        ("test", enumeration(ROWS_TESTS)),
                        ("value", number().int().min(0).max(1_000_000).optional()),
                    ]),
                ],
            ))
            .max(n(condition_limits::RULES)),
        ),
    ])
});

pub static TAB: S = LazyLock::new(|| {
    object(vec![
        ("id", string().max(60)),
        ("label", string().max(120)),
        ("icon", string().max(200_000).optional()),
        ("color", enumeration(LOOK_COLORS).optional()),
        ("description", string().max(300).optional()),
        ("condition", DISPLAY_CONDITION.clone().optional()),
    ])
});

pub static SQL_QUERY: S = LazyLock::new(|| {
    object(vec![
        ("kind", literal("sql")),
        ("sql", string().min(1).max(n(query_limits::SQL))),
        ("variables", array(SQL_VARIABLE.clone()).max(n(query_limits::VARIABLES)).optional()),
    ])
});

pub static NATIVE_QUERY: S = LazyLock::new(|| {
    object(vec![
        ("kind", literal("native")),
        ("datasource", id()),
        ("sql", string().min(1).max(n(query_limits::SQL))),
        ("variables", array(SQL_VARIABLE.clone()).max(n(query_limits::VARIABLES)).optional()),
    ])
});

pub static QUESTION_QUERY: S =
    LazyLock::new(|| discriminated_union("kind", vec![BUILDER_QUERY.clone(), SQL_QUERY.clone(), NATIVE_QUERY.clone()]));

pub static VISUALIZATION: S =
    LazyLock::new(|| object(vec![("type", enumeration(VISUALIZATIONS)), ("settings", record(string(), unknown()).optional())]));

pub static CONSTRAINT: S = LazyLock::new(|| {
    object(vec![
        ("target", union(vec![object(vec![("column", COLUMN_REF.clone())]), object(vec![("variable", string())])])),
        ("type", enumeration(PARAMETER_TYPES)),
        ("operator", enumeration(&["eq", "between", "gte", "lte"]).optional()),
        ("value", PARAMETER_VALUE.clone()),
    ])
});

pub static TABLE_SEARCH: S =
    LazyLock::new(|| object(vec![("text", string().trim().min(1).max(200)), ("columns", array(string().min(1).max(300)).min(1).max(200))]));

pub static RUN_QUERY: S = LazyLock::new(|| {
    object(vec![
        ("query", QUESTION_QUERY.clone()),
        ("parameters", record(string(), PARAMETER_VALUE.clone().nullable()).optional()),
        ("constraints", array(CONSTRAINT.clone()).max(32).optional()),
        ("fresh", boolean().optional()),
        ("limit", number().int().positive().max(100_000).optional()),
        ("compare", enumeration(COMPARE_MODES).optional()),
        ("search", TABLE_SEARCH.clone().optional()),
    ])
});

pub static TABLE_PATCH: S = LazyLock::new(|| {
    object(vec![
        ("label", string().max(200)),
        ("description", string().max(5000).nullable()),
        ("visibility", enumeration(VISIBILITIES)),
        ("entity", string().max(120).nullable()),
        ("color", color()),
        ("icon", ICON.clone().nullable()),
        ("display_column", string().max(256).nullable()),
    ])
    .partial()
});

pub static COLUMN_PATCH: S = LazyLock::new(|| {
    object(vec![
        ("label", string().max(200)),
        ("description", string().max(5000).nullable()),
        ("visibility", enumeration(VISIBILITIES)),
        ("semantic", enumeration(SEMANTIC_TYPES).nullable()),
        ("format", COLUMN_FORMAT.clone()),
        ("unit", string().max(40).nullable()),
        ("fk", string().max(64).nullable()),
    ])
    .partial()
});

pub static COLUMN_VALUE: S = LazyLock::new(|| {
    object(vec![
        ("value", string().max(2000)),
        ("label", string().max(200).nullable().optional()),
        ("color", color().optional()),
        ("icon", ICON.clone().nullable().optional()),
        ("image_url", string().max(2000).nullable().optional()),
    ])
});

pub static DATASOURCE_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("name", name()),
        ("engine", enumeration(ENGINES)),
        ("catalog", string().regex(CATALOG_NAME_RE, Some("minuscules, chiffres, _ et - ; commence par une lettre")).optional()),
        ("description", string().max(2000).nullable().optional()),
        ("config", record(string(), union(vec![string().max(4000), number(), boolean()]))),
        (
            "options",
            object(vec![
                ("native_sql", boolean().optional()),
                ("timezone", string().max(60).optional()),
                ("trino_properties", record(string(), string().max(400)).optional()),
                ("excluded_schemas", array(string().max(200)).max(200).optional()),
                ("schemas", array(string().max(200)).max(500).optional()),
                ("schema_labels", record(string().max(200), string().max(120)).optional()),
                ("cache_ttl", number().int().min(0).max(31_536_000).nullable().optional()),
            ])
            .optional(),
        ),
        ("schedule", enumeration(&["hourly", "daily", "manual"]).optional()),
    ])
});

pub static DEPENDENCIES_INPUT: S = LazyLock::new(|| object(vec![("ids", array(id()).max(20))]));
pub static MAKE_DEPENDENCY: S = LazyLock::new(|| object(vec![("main", id())]));
pub static CARD_COMMENT_INPUT: S =
    LazyLock::new(|| object(vec![("card", string().min(1).max(64)), ("body", string().trim().min(1).max(4000))]));

pub static ANNOTATION_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("question", id().nullable().optional()),
        ("dashboard", id().nullable().optional()),
        ("card", string().max(64).nullable().optional()),
        ("at", day()),
        ("end", day().nullable().optional()),
        ("label", string().trim().min(1).max(200)),
        ("color", hex().nullable().optional()),
    ])
});

pub static SAVED_VIEW_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("name", string().trim().min(1).max(120)),
        ("values", record(string(), PARAMETER_VALUE.clone().nullable())),
        ("tab", string().max(60).nullable().optional()),
        ("shared", boolean().optional()),
        ("is_default", boolean().optional()),
    ])
});

pub static SOURCE_VIEW_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("schema", string().min(1).max(128)),
        ("name", string().regex("^[A-Za-z_][A-Za-z0-9_]{0,127}$", Some("Lettres, chiffres et « _ », sans commencer par un chiffre."))),
        ("sql", string().min(1).max(100_000)),
        ("replace", boolean().optional()),
        ("materialized", boolean().optional()),
        ("refresh_hours", number().int().min(1).max(168).nullable().optional()),
    ])
});

pub static VIEW_REFRESH_SCHEDULE: S = LazyLock::new(|| object(vec![("hours", number().int().min(1).max(168).nullable())]));
pub static VIEW_OWNERS_INPUT: S = LazyLock::new(|| object(vec![("owners", array(string().min(1).max(200)).max(50))]));
pub static SOURCE_SCHEMAS_INPUT: S = LazyLock::new(|| {
    object(vec![("schemas", array(string().max(200)).max(500)), ("labels", record(string().max(200), string().max(120)))])
});

fn items() -> Schema {
    record(string(), unknown())
}

pub static DASHBOARD_IMPORT: S = LazyLock::new(|| {
    object(vec![
        ("format", literal(DASHBOARD_FORMAT)),
        ("version", literal(1)),
        ("name", name()),
        ("description", string().max(5000).nullable().optional()),
        ("tabs", array(TAB.clone()).max(12).optional()),
        ("cards", array(items()).max(60)),
        ("parameters", array(items()).max(16).optional()),
        ("auto_refresh", number().int().min(0).max(86_400).nullable().optional()),
        ("cache_ttl", number().int().min(0).max(31_536_000).nullable().optional()),
        ("width", enumeration(&["full", "a4"]).optional()),
        ("grid", enumeration(&["packed", "fixed"]).optional()),
    ])
});
pub static DASHBOARD_PASTE: S = LazyLock::new(|| object(vec![("folder", id().nullable().optional()), ("dashboard", unknown())]));

pub static FOLDER_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("name", name()),
        ("parent", id().nullable().optional()),
        ("description", string().max(2000).nullable().optional()),
        ("color", color().optional()),
        ("icon", ICON.clone().nullable().optional()),
        ("theme", id().nullable().optional()),
    ])
});

pub static QUESTION_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("name", name()),
        ("type", enumeration(&["question", "model", "metric"]).optional()),
        ("description", string().max(5000).nullable().optional()),
        ("folder", id().nullable().optional()),
        ("dashboard", id().nullable().optional()),
        ("tab", string().max(60).nullable().optional()),
        ("card", string().max(60).optional()),
        ("query", QUESTION_QUERY.clone()),
        ("visualization", VISUALIZATION.clone()),
        ("columns_meta", record(string(), record(string(), unknown())).nullable().optional()),
        ("cache_ttl", number().int().min(0).nullable().optional()),
    ])
});

pub static DASHBOARD_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("name", name()),
        ("description", string().max(5000).nullable().optional()),
        ("folder", id().nullable().optional()),
        ("tabs", array(TAB.clone()).max(12).optional()),
        ("cards", array(items()).max(60).optional()),
        ("parameters", array(items()).max(16).optional()),
        ("auto_refresh", number().int().min(10).max(86_400).nullable().optional()),
        ("cache_ttl", number().int().min(0).nullable().optional()),
        ("preload", boolean().optional()),
        ("theme", id().nullable().optional()),
        ("width", enumeration(&["full", "a4"]).optional()),
        ("grid", enumeration(&["packed", "fixed"]).optional()),
    ])
});

pub static DATA_PERMISSION: S = LazyLock::new(|| {
    object(vec![
        ("group", id()),
        ("datasource", id()),
        ("schema", string().max(256).nullable()),
        ("table", id().nullable()),
        ("access", enumeration(DATA_ACCESS)),
    ])
});
pub static QUERY_PERMISSION: S =
    LazyLock::new(|| object(vec![("group", id()), ("datasource", id()), ("level", enumeration(QUERY_LEVELS))]));
pub static COLUMN_RULE: S = LazyLock::new(|| {
    object(vec![
        ("group", id()),
        ("column", id()),
        ("access", enumeration(COLUMN_ACCESS)),
        ("mask", string().max(1000).nullable().optional()),
    ])
});

pub static ROW_POLICY_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("group", id()),
        ("table", id()),
        ("match", enumeration(&["all", "any"])),
        (
            "conditions",
            array(object(vec![
                ("column", string().min(1).max(256)),
                ("op", enumeration(ROW_OPS)),
                ("values", array(union(vec![string().max(500), number()])).max(200)),
            ]))
            .min(1)
            .max(12),
        ),
        ("description", string().max(500).nullable().optional()),
    ])
});

pub static FOLDER_PERMISSION: S =
    LazyLock::new(|| object(vec![("group", id()), ("folder", id()), ("access", enumeration(FOLDER_ACCESS))]));

pub static SHARE_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("item_kind", enumeration(&["question", "model", "metric", "dashboard", "folder"])),
        ("item_id", id()),
        ("principal_kind", enumeration(&["user", "group"])),
        ("principal_id", id()),
        ("access", enumeration(&["view", "edit"])),
    ])
});

pub static HOME_LAYOUT: S = LazyLock::new(|| {
    object(vec![
        ("tabs", array(TAB.clone()).max(12).optional()),
        ("cards", array(items()).max(60)),
        ("parameters", array(items()).max(16).optional()),
    ])
});

pub static EXPLAIN_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("query", BUILDER_QUERY.clone()),
        ("constraints", array(items()).max(32).optional()),
        (
            "time",
            object(vec![
                ("field", string().min(1).max(256)),
                ("join", string().max(128).optional()),
                ("unit", enumeration(&["minute", "hour", "day", "week", "month", "quarter", "year"])),
            ]),
        ),
        ("previous", string().min(1).max(64)),
        ("current", string().min(1).max(64)),
        ("labels", object(vec![("previous", string().max(80)), ("current", string().max(80))])),
    ])
});

// ── delivery.ts ─────────────────────────────────────────────────────────────

pub static EXPORT_OPTIONS: S = LazyLock::new(|| {
    object(vec![
        ("tabs", array(string().max(60)).max(50).optional()),
        ("orientation", enumeration(&["portrait", "landscape"]).optional()),
        ("paper", enumeration(PAPER_SIZES).optional()),
        ("cover", boolean().optional()),
        ("title", string().max(200).optional()),
        ("note", string().max(500).optional()),
        ("filters", boolean().optional()),
        ("tab_titles", boolean().optional()),
        ("page_numbers", boolean().optional()),
        ("interactive", boolean().optional()),
    ])
});

pub static SCHEDULE: S = LazyLock::new(|| {
    object(vec![
        ("frequency", enumeration(FREQUENCIES)),
        ("hour", number().int().min(0).max(23)),
        ("minute", number().int().min(0).max(59)),
        ("weekdays", array(number().int().min(1).max(7)).max(7).optional()),
        ("day", number().int().min(-1).max(28).refine(|d| d.as_f64() != Some(0.0), None).optional()),
        ("timezone", string().min(1).max(64)),
    ])
});

pub static CHANNEL_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("id", string().max(60).optional()),
        ("kind", enumeration(CHANNEL_KINDS)),
        ("label", string().min(1).max(120)),
        ("url", string().url().max(2000).optional()),
    ])
});

pub static SUBSCRIPTION_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("dashboard", string().uuid()),
        ("name", string().max(200).default(json!(""))),
        ("schedule", SCHEDULE.clone()),
        ("format", enumeration(SUBSCRIPTION_FORMATS)),
        ("options", EXPORT_OPTIONS.clone().default(json!({}))),
        ("values", record(string(), any()).default(json!({}))),
        ("recipients", array(string().uuid()).max(n(delivery_limits::RECIPIENTS)).default(json!([]))),
        ("channels", array(CHANNEL_INPUT.clone()).max(n(delivery_limits::CHANNELS)).default(json!([]))),
        ("message", string().max(2000).default(json!(""))),
        ("enabled", boolean().default(json!(true))),
    ])
});

pub static ALERT_CONDITION: S = LazyLock::new(|| {
    union(vec![
        object(vec![("kind", literal("rows")), ("test", enumeration(&["some", "none"]))]),
        object(vec![
            ("kind", literal("threshold")),
            ("column", string().min(1).max(256)),
            ("read", enumeration(ALERT_READS)),
            ("op", enumeration(ALERT_OPS)),
            ("value", number().finite()),
        ]),
    ])
});

pub static ALERT_INPUT: S = LazyLock::new(|| {
    object(vec![
        ("question", string().uuid()),
        ("name", string().max(200).default(json!(""))),
        ("condition", ALERT_CONDITION.clone()),
        ("schedule", SCHEDULE.clone()),
        ("mode", enumeration(ALERT_MODES).default(json!("change"))),
        ("email", boolean().default(json!(true))),
        ("channels", array(CHANNEL_INPUT.clone()).max(n(delivery_limits::CHANNELS)).default(json!([]))),
        ("message", string().max(2000).default(json!(""))),
        ("enabled", boolean().default(json!(true))),
    ])
});

// ── themes.ts ───────────────────────────────────────────────────────────────

pub static THEME_SETTINGS: S = LazyLock::new(|| {
    let weights = || union([400, 500, 600, 700, 800].into_iter().map(literal).collect());
    object(vec![
        ("font_heading", enumeration(THEME_FONTS).optional()),
        ("font_body", enumeration(THEME_FONTS).optional()),
        ("title_color", hex().optional()),
        ("title_weight", weights().optional()),
        ("title_case", enumeration(&["normal", "upper"]).optional()),
        ("text_color", hex().optional()),
        ("accent", hex().optional()),
        ("background", hex().optional()),
        ("card_background", hex().optional()),
        ("card_border", hex().optional()),
        ("card_radius", number().int().min(0).max(24).optional()),
        ("card_shadow", enumeration(&["none", "soft", "strong"]).optional()),
        ("scheme", enumeration(COLOR_SCHEMES).optional()),
        ("colors", array(hex()).max(12).optional()),
        ("bar_fill", enumeration(BAR_FILLS).optional()),
        ("bar_radius", number().int().min(0).max(12).optional()),
        ("basemap", enumeration(BASEMAPS).optional()),
        ("logo", string().max(400_000).regex(r"^(https:\/\/|data:image\/(png|jpeg|svg\+xml|webp|gif);base64,)", None).optional()),
        ("logo_height", number().int().min(16).max(96).optional()),
        ("logo_position", enumeration(&["left", "right"]).optional()),
        ("pdf_footer", string().max(300).optional()),
        ("pdf_cover", boolean().optional()),
        ("pdf_orientation", enumeration(&["portrait", "landscape"]).optional()),
    ])
    .strict()
});

pub static THEME_INPUT: S = LazyLock::new(|| object(vec![("name", string().trim().min(1).max(120)), ("settings", THEME_SETTINGS.clone())]));

/// Every schema by its TypeScript name: tests, and the parity tool.
pub fn all() -> Vec<(&'static str, &'static Schema)> {
    vec![
        ("IconSchema", &*ICON),
        ("ColumnRefSchema", &*COLUMN_REF),
        ("SourceRefSchema", &*SOURCE_REF),
        ("FilterSchema", &*FILTER),
        ("ColumnFormatSchema", &*COLUMN_FORMAT),
        ("BuilderQuerySchema", &*BUILDER_QUERY),
        ("SqlVariableSchema", &*SQL_VARIABLE),
        ("DisplayConditionSchema", &*DISPLAY_CONDITION),
        ("SqlQuerySchema", &*SQL_QUERY),
        ("NativeQuerySchema", &*NATIVE_QUERY),
        ("QuestionQuerySchema", &*QUESTION_QUERY),
        ("VisualizationSchema", &*VISUALIZATION),
        ("ConstraintSchema", &*CONSTRAINT),
        ("TableSearchSchema", &*TABLE_SEARCH),
        ("RunQuerySchema", &*RUN_QUERY),
        ("TablePatchSchema", &*TABLE_PATCH),
        ("ColumnPatchSchema", &*COLUMN_PATCH),
        ("ColumnValueSchema", &*COLUMN_VALUE),
        ("DatasourceInputSchema", &*DATASOURCE_INPUT),
        ("DependenciesInputSchema", &*DEPENDENCIES_INPUT),
        ("MakeDependencySchema", &*MAKE_DEPENDENCY),
        ("CardCommentInputSchema", &*CARD_COMMENT_INPUT),
        ("AnnotationInputSchema", &*ANNOTATION_INPUT),
        ("SavedViewInputSchema", &*SAVED_VIEW_INPUT),
        ("SourceViewInputSchema", &*SOURCE_VIEW_INPUT),
        ("ViewRefreshScheduleSchema", &*VIEW_REFRESH_SCHEDULE),
        ("ViewOwnersInputSchema", &*VIEW_OWNERS_INPUT),
        ("SourceSchemasInputSchema", &*SOURCE_SCHEMAS_INPUT),
        ("DashboardImportSchema", &*DASHBOARD_IMPORT),
        ("DashboardPasteSchema", &*DASHBOARD_PASTE),
        ("FolderInputSchema", &*FOLDER_INPUT),
        ("QuestionInputSchema", &*QUESTION_INPUT),
        ("DashboardInputSchema", &*DASHBOARD_INPUT),
        ("DataPermissionSchema", &*DATA_PERMISSION),
        ("QueryPermissionSchema", &*QUERY_PERMISSION),
        ("ColumnRuleSchema", &*COLUMN_RULE),
        ("RowPolicyInputSchema", &*ROW_POLICY_INPUT),
        ("FolderPermissionSchema", &*FOLDER_PERMISSION),
        ("ShareInputSchema", &*SHARE_INPUT),
        ("HomeLayoutSchema", &*HOME_LAYOUT),
        ("ExplainInputSchema", &*EXPLAIN_INPUT),
        ("ExportOptionsSchema", &*EXPORT_OPTIONS),
        ("ScheduleSchema", &*SCHEDULE),
        ("ChannelInputSchema", &*CHANNEL_INPUT),
        ("SubscriptionInputSchema", &*SUBSCRIPTION_INPUT),
        ("AlertConditionSchema", &*ALERT_CONDITION),
        ("AlertInputSchema", &*ALERT_INPUT),
        ("ThemeSettingsSchema", &*THEME_SETTINGS),
        ("ThemeInputSchema", &*THEME_INPUT),
    ]
}
