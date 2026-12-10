//! Généré par `tools/gen-constants.mts` depuis `packages/contracts/src` : ne pas modifier à la main.
#![allow(clippy::all)]
use serde_json::Value;
use std::sync::LazyLock;

pub const ADMIN_RIGHTS: &[&str] = &["manage_sources", "manage_metadata", "manage_permissions"];
pub const AGGREGATION_FNS: &[&str] = &["count", "distinct", "sum", "avg", "median", "min", "max", "stddev", "cum_count", "cum_sum", "metric", "custom"];
pub const ALERT_MODES: &[&str] = &["change", "always"];
pub const ALERT_OPS: &[&str] = &["lt", "lte", "gt", "gte", "eq", "ne"];
pub const ALERT_READS: &[&str] = &["first", "last", "sum", "min", "max"];
pub const BAR_FILLS: &[&str] = &["solid", "hatched", "gradient"];
pub const BASEMAPS: &[&str] = &["plain", "tinted", "osm", "soft", "topo", "none"];
pub const BUILTIN_ATTRIBUTES: &[&str] = &["id", "email", "name"];
pub const CARD_KINDS: &[&str] = &["question", "heading", "text", "embed", "filter", "buttons", "link", "variable", "image", "separator", "summary", "block", "group"];
/// `/^[a-z][a-z0-9_-]{0,62}$/`
pub const CATALOG_NAME_RE: &str = "^[a-z][a-z0-9_-]{0,62}$";
pub const CATEGORY_TYPES: &[&str] = &["category", "status", "business_boolean", "country", "region", "city", "zip"];
pub const CHANNEL_KINDS: &[&str] = &["teams", "slack"];
pub const COLOR_SCHEMES: &[&str] = &["eodia", "vif", "ocean", "terre", "doux", "degrade", "custom"];
pub const COLUMN_ACCESS: &[&str] = &["hidden", "masked", "read"];
pub static COLUMN_ACCESS_LABELS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"hidden\":\"Cachée\",\"masked\":\"Masquée\",\"read\":\"Lisible\"}").unwrap());
pub mod column_access_labels {
    pub const HIDDEN: &str = "Cachée";
    pub const MASKED: &str = "Masquée";
    pub const READ: &str = "Lisible";
}
pub const COLUMNLESS_FNS: &[&str] = &["count", "cum_count", "metric", "custom"];
pub const COMPARE_MODES: &[&str] = &["previous_year", "previous_period"];
pub static CONDITION_LIMITS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"rules\":8,\"sql\":20000}").unwrap());
pub mod condition_limits {
    pub const RULES: i64 = 8;
    pub const SQL: i64 = 20000;
}
pub const DASHBOARD_COLUMNS: i64 = 24;
pub const DASHBOARD_FORMAT: &str = "eodia-insights/dashboard";
pub static DASHBOARD_LIMITS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"cards\":60,\"tabs\":12,\"parameters\":16,\"label\":120,\"text\":5000,\"html\":20000,\"variables\":20,\"height\":60}").unwrap());
pub mod dashboard_limits {
    pub const CARDS: i64 = 60;
    pub const TABS: i64 = 12;
    pub const PARAMETERS: i64 = 16;
    pub const LABEL: i64 = 120;
    pub const TEXT: i64 = 5000;
    pub const HTML: i64 = 20000;
    pub const VARIABLES: i64 = 20;
    pub const HEIGHT: i64 = 60;
}
pub const DASHBOARD_ROW_HEIGHT: i64 = 40;
pub const DATA_ACCESS: &[&str] = &["none", "read", "restricted"];
pub static DATA_ACCESS_LABELS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"none\":\"Aucun accès\",\"read\":\"Lecture\",\"restricted\":\"Restreint\"}").unwrap());
pub mod data_access_labels {
    pub const NONE: &str = "Aucun accès";
    pub const READ: &str = "Lecture";
    pub const RESTRICTED: &str = "Restreint";
}
pub const DATE_STYLES: &[&str] = &["default", "short", "long", "relative", "custom"];
pub static DELIVERY_LIMITS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"recipients\":50,\"channels\":5}").unwrap());
pub mod delivery_limits {
    pub const RECIPIENTS: i64 = 50;
    pub const CHANNELS: i64 = 5;
}
pub const DELIVERY_STATUSES: &[&str] = &["ok", "partial", "failed"];
pub static ENGINE_SPECS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"postgresql\":{\"engine\":\"postgresql\",\"label\":\"PostgreSQL\",\"connector\":\"postgresql\",\"nativeQuery\":true,\"fields\":[{\"key\":\"host\",\"label\":\"Hôte\",\"type\":\"text\",\"required\":true,\"placeholder\":\"db.exemple.fr\"},{\"key\":\"port\",\"label\":\"Port\",\"type\":\"number\",\"required\":true,\"default\":5432},{\"key\":\"database\",\"label\":\"Base de données\",\"type\":\"text\",\"required\":true},{\"key\":\"user\",\"label\":\"Utilisateur\",\"type\":\"text\",\"required\":true},{\"key\":\"password\",\"label\":\"Mot de passe\",\"type\":\"password\",\"secret\":true},{\"key\":\"ssl\",\"label\":\"SSL\",\"type\":\"boolean\",\"default\":false}]},\"mysql\":{\"engine\":\"mysql\",\"label\":\"MySQL / MariaDB\",\"connector\":\"mysql\",\"nativeQuery\":true,\"fields\":[{\"key\":\"host\",\"label\":\"Hôte\",\"type\":\"text\",\"required\":true,\"placeholder\":\"db.exemple.fr\"},{\"key\":\"port\",\"label\":\"Port\",\"type\":\"number\",\"required\":true,\"default\":3306},{\"key\":\"database\",\"label\":\"Base de données\",\"type\":\"text\",\"placeholder\":\"ventes, crm\",\"help\":\"Seules ces bases sont exposées, séparées par des virgules ; vide, toutes celles que l’utilisateur voit.\"},{\"key\":\"user\",\"label\":\"Utilisateur\",\"type\":\"text\",\"required\":true},{\"key\":\"password\",\"label\":\"Mot de passe\",\"type\":\"password\",\"secret\":true},{\"key\":\"ssl\",\"label\":\"SSL\",\"type\":\"boolean\",\"default\":false}]},\"sqlserver\":{\"engine\":\"sqlserver\",\"label\":\"SQL Server\",\"connector\":\"sqlserver\",\"nativeQuery\":true,\"fields\":[{\"key\":\"host\",\"label\":\"Hôte\",\"type\":\"text\",\"required\":true,\"placeholder\":\"db.exemple.fr\"},{\"key\":\"port\",\"label\":\"Port\",\"type\":\"number\",\"required\":true,\"default\":1433},{\"key\":\"database\",\"label\":\"Base de données\",\"type\":\"text\",\"required\":true},{\"key\":\"user\",\"label\":\"Utilisateur\",\"type\":\"text\",\"required\":true},{\"key\":\"password\",\"label\":\"Mot de passe\",\"type\":\"password\",\"secret\":true},{\"key\":\"encrypt\",\"label\":\"Chiffrer la connexion\",\"type\":\"boolean\",\"default\":true},{\"key\":\"trust_server_certificate\",\"label\":\"Faire confiance au certificat du serveur\",\"type\":\"boolean\",\"default\":false}]},\"oracle\":{\"engine\":\"oracle\",\"label\":\"Oracle\",\"connector\":\"oracle\",\"nativeQuery\":true,\"fields\":[{\"key\":\"host\",\"label\":\"Hôte\",\"type\":\"text\",\"required\":true,\"placeholder\":\"db.exemple.fr\"},{\"key\":\"port\",\"label\":\"Port\",\"type\":\"number\",\"required\":true,\"default\":1521},{\"key\":\"service\",\"label\":\"Nom de service\",\"type\":\"text\",\"required\":true,\"placeholder\":\"ORCLPDB1\"},{\"key\":\"user\",\"label\":\"Utilisateur\",\"type\":\"text\",\"required\":true},{\"key\":\"password\",\"label\":\"Mot de passe\",\"type\":\"password\",\"secret\":true}]},\"snowflake\":{\"engine\":\"snowflake\",\"label\":\"Snowflake\",\"connector\":\"snowflake\",\"nativeQuery\":true,\"fields\":[{\"key\":\"account\",\"label\":\"Compte\",\"type\":\"text\",\"required\":true,\"placeholder\":\"xy12345.eu-west-1\"},{\"key\":\"user\",\"label\":\"Utilisateur\",\"type\":\"text\",\"required\":true},{\"key\":\"password\",\"label\":\"Mot de passe\",\"type\":\"password\",\"secret\":true},{\"key\":\"database\",\"label\":\"Base de données\",\"type\":\"text\",\"required\":true},{\"key\":\"warehouse\",\"label\":\"Entrepôt\",\"type\":\"text\",\"required\":true},{\"key\":\"role\",\"label\":\"Rôle\",\"type\":\"text\"}]},\"mongodb\":{\"engine\":\"mongodb\",\"label\":\"MongoDB\",\"connector\":\"mongodb\",\"nativeQuery\":false,\"fields\":[{\"key\":\"connection_url\",\"label\":\"Chaîne de connexion\",\"type\":\"password\",\"required\":true,\"secret\":true,\"placeholder\":\"mongodb://utilisateur:motdepasse@hote:27017/\"}]},\"iceberg\":{\"engine\":\"iceberg\",\"label\":\"Apache Iceberg\",\"connector\":\"iceberg\",\"nativeQuery\":false,\"fields\":[{\"key\":\"catalog_type\",\"label\":\"Catalogue Iceberg\",\"type\":\"choice\",\"required\":true,\"default\":\"hive_metastore\",\"options\":[{\"value\":\"hive_metastore\",\"label\":\"Metastore Hive\"},{\"value\":\"rest\",\"label\":\"Catalogue REST\"},{\"value\":\"glue\",\"label\":\"AWS Glue\"}]},{\"key\":\"metastore_uri\",\"label\":\"URI du metastore\",\"type\":\"text\",\"required\":true,\"placeholder\":\"thrift://metastore:9083\",\"help\":\"Plusieurs URI séparées par des virgules.\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"hive_metastore\"]}},{\"key\":\"rest_uri\",\"label\":\"URI du catalogue REST\",\"type\":\"text\",\"required\":true,\"placeholder\":\"https://catalogue.exemple.fr/api/catalog\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"rest\"]}},{\"key\":\"warehouse\",\"label\":\"Entrepôt (warehouse)\",\"type\":\"text\",\"placeholder\":\"Facultatif\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"rest\"]}},{\"key\":\"rest_credential\",\"label\":\"Identifiant OAuth2\",\"type\":\"password\",\"secret\":true,\"placeholder\":\"client_id:secret\",\"help\":\"Facultatif : un catalogue ouvert n’en demande pas. Gardé chiffré, comme un mot de passe.\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"rest\"]}},{\"key\":\"rest_scope\",\"label\":\"Scope OAuth2\",\"type\":\"text\",\"placeholder\":\"PRINCIPAL_ROLE:ALL\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"rest\"]}},{\"key\":\"rest_token\",\"label\":\"Jeton OAuth2\",\"type\":\"password\",\"secret\":true,\"help\":\"À la place de l’identifiant : un jeton déjà délivré.\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"rest\"]}},{\"key\":\"vended_credentials\",\"label\":\"Accès au stockage fournis par le catalogue\",\"type\":\"boolean\",\"help\":\"Le catalogue REST délivre les accès aux fichiers (vended credentials) : les clés S3 deviennent inutiles.\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"rest\"]}},{\"key\":\"glue_region\",\"label\":\"Région Glue\",\"type\":\"text\",\"required\":true,\"placeholder\":\"eu-west-3\",\"when\":{\"key\":\"catalog_type\",\"is\":[\"glue\"]}},{\"key\":\"s3_endpoint\",\"label\":\"Endpoint S3\",\"type\":\"text\",\"placeholder\":\"https://s3.exemple.fr\",\"help\":\"Vide pour AWS ; sinon l’adresse de MinIO, Ceph, Scality…\"},{\"key\":\"s3_region\",\"label\":\"Région S3\",\"type\":\"text\",\"required\":true,\"default\":\"us-east-1\",\"help\":\"Exigée même hors AWS : gardez us-east-1 pour MinIO.\"},{\"key\":\"s3_access_key\",\"label\":\"Clé d’accès S3\",\"type\":\"text\"},{\"key\":\"s3_secret_key\",\"label\":\"Clé secrète S3\",\"type\":\"password\",\"secret\":true},{\"key\":\"s3_path_style\",\"label\":\"Adresses de type chemin (path-style)\",\"type\":\"boolean\",\"help\":\"Nécessaire pour MinIO et la plupart des S3 sur site.\"}]},\"trino\":{\"engine\":\"trino\",\"label\":\"Connecteur Trino (avancé)\",\"connector\":\"\",\"nativeQuery\":false,\"fields\":[{\"key\":\"connector\",\"label\":\"Connecteur\",\"type\":\"text\",\"required\":true,\"placeholder\":\"iceberg, hive, delta_lake…\",\"help\":\"La valeur de connector.name dans le fichier du catalogue.\",\"suggestions\":[\"iceberg\",\"hive\",\"delta_lake\",\"hudi\",\"clickhouse\",\"elasticsearch\",\"opensearch\",\"kafka\",\"cassandra\",\"bigquery\",\"redshift\",\"druid\",\"pinot\",\"tpch\",\"memory\"]},{\"key\":\"properties\",\"label\":\"Propriétés\",\"type\":\"textarea\",\"secret\":true,\"placeholder\":\"hive.metastore.uri=thrift://metastore:9083\",\"help\":\"Une propriété par ligne, au format clé=valeur : le fichier du catalogue, sans connector.name. Une valeur laissée vide est ignorée.\"}],\"templates\":[{\"label\":\"Iceberg · metastore Hive\",\"values\":{\"connector\":\"iceberg\",\"properties\":\"iceberg.catalog.type=hive_metastore\\nhive.metastore.uri=thrift://metastore:9083\\nfs.s3.enabled=true\\ns3.endpoint=https://s3.exemple.fr\\ns3.region=eu-west-3\\ns3.path-style-access=true\\ns3.aws-access-key=\\ns3.aws-secret-key=\"}},{\"label\":\"Iceberg · catalogue REST\",\"values\":{\"connector\":\"iceberg\",\"properties\":\"iceberg.catalog.type=rest\\niceberg.rest-catalog.uri=https://catalogue.exemple.fr\\niceberg.rest-catalog.warehouse=\\nfs.s3.enabled=true\\ns3.endpoint=https://s3.exemple.fr\\ns3.region=eu-west-3\\ns3.path-style-access=true\\ns3.aws-access-key=\\ns3.aws-secret-key=\"}},{\"label\":\"Iceberg · AWS Glue\",\"values\":{\"connector\":\"iceberg\",\"properties\":\"iceberg.catalog.type=glue\\nhive.metastore.glue.region=eu-west-3\\nfs.s3.enabled=true\\ns3.region=eu-west-3\"}},{\"label\":\"Hive\",\"values\":{\"connector\":\"hive\",\"properties\":\"hive.metastore.uri=thrift://metastore:9083\\nfs.s3.enabled=true\\ns3.endpoint=https://s3.exemple.fr\\ns3.region=eu-west-3\\ns3.path-style-access=true\\ns3.aws-access-key=\\ns3.aws-secret-key=\"}},{\"label\":\"Delta Lake\",\"values\":{\"connector\":\"delta_lake\",\"properties\":\"hive.metastore.uri=thrift://metastore:9083\\nfs.s3.enabled=true\\ns3.endpoint=https://s3.exemple.fr\\ns3.region=eu-west-3\\ns3.path-style-access=true\\ns3.aws-access-key=\\ns3.aws-secret-key=\"}},{\"label\":\"ClickHouse\",\"values\":{\"connector\":\"clickhouse\",\"properties\":\"connection-url=jdbc:clickhouse://clickhouse.exemple.fr:8123/\\nconnection-user=\\nconnection-password=\"}}]}}").unwrap());
pub const ENGINES: &[&str] = &["postgresql", "mysql", "sqlserver", "oracle", "snowflake", "mongodb", "iceberg", "trino"];
pub const ERROR_CODES: &[&str] = &["UNAUTHENTICATED", "FORBIDDEN", "CSRF", "NOT_FOUND", "INVALID_INPUT", "CONFLICT", "RATE_LIMITED", "DATA_ACCESS_DENIED", "QUERY_FAILED", "QUERY_TIMEOUT", "QUERY_CANCELLED", "ENGINE_UNAVAILABLE", "CONNECTION_FAILED", "AI_DISABLED", "AI_QUOTA", "SETUP_REQUIRED", "OTHER_WORKSPACE", "INTERNAL"];
pub const FALLBACK_LOCALE: &str = "en";
pub const FILTER_OPS: &[&str] = &["is", "is_not", "contains", "not_contains", "starts_with", "ends_with", "eq", "ne", "gt", "gte", "lt", "lte", "between", "date", "before", "after", "true", "false", "has_any", "has_all", "has_none", "empty", "not_empty"];
pub const FILTER_TESTS: &[&str] = &["one", "some", "none", "equals", "not_equals"];
pub const FOLDER_ACCESS: &[&str] = &["none", "view", "edit", "manage"];
pub static FOLDER_ACCESS_LABELS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"none\":\"Aucun\",\"view\":\"Lecture\",\"edit\":\"Modification\",\"manage\":\"Gestion\"}").unwrap());
pub mod folder_access_labels {
    pub const NONE: &str = "Aucun";
    pub const VIEW: &str = "Lecture";
    pub const EDIT: &str = "Modification";
    pub const MANAGE: &str = "Gestion";
}
pub const FREQUENCIES: &[&str] = &["quarter_hour", "hourly", "daily", "weekly", "monthly"];
pub static GROUP_LIMITS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"panes\":12,\"depth\":4}").unwrap());
pub mod group_limits {
    pub const PANES: i64 = 12;
    pub const DEPTH: i64 = 4;
}
pub const HOME_BLOCKS: &[&str] = &["favorites", "alerts", "recent", "latest", "shortcuts", "tables", "sources"];
pub const JOIN_KINDS: &[&str] = &["left", "inner", "right", "full"];
pub const LOCALE_COOKIE: &str = "eodia-locale";
pub static LOCALE_NAMES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"fr\":\"Français\",\"en\":\"English\",\"es\":\"Español\"}").unwrap());
pub mod locale_names {
    pub const FR: &str = "Français";
    pub const EN: &str = "English";
    pub const ES: &str = "Español";
}
pub const LOCALES: &[&str] = &["fr", "en", "es"];
pub const LOOK_COLORS: &[&str] = &["gray", "red", "orange", "amber", "yellow", "lime", "green", "emerald", "teal", "cyan", "sky", "blue", "indigo", "violet", "purple", "pink", "rose"];
pub const MAP_MODES: &[&str] = &["areas", "points"];
pub const MAP_REGIONS: &[&str] = &["fr-regions", "fr-departements", "world"];
pub const MONEY_TYPES: &[&str] = &["amount", "price", "cost", "discount"];
pub const NUMBER_OPERATORS: &[&str] = &["eq", "between", "gte", "lte"];
pub const NUMBER_STYLES: &[&str] = &["integer", "decimal", "percent", "currency", "duration", "rating", "compact"];
pub const PAPER_SIZES: &[&str] = &["A4", "A3", "Letter"];
pub const PARAMETER_TYPES: &[&str] = &["date", "category", "text", "number", "temporal_unit"];
pub const PERIOD_STYLES: &[&str] = &["default", "number", "short"];
pub const PIVOT_SORTS: &[&str] = &["result", "asc", "desc", "total_desc", "total_asc"];
pub static QUERY_LEVEL_LABELS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"none\":\"Aucune requête\",\"builder\":\"Éditeur visuel\",\"sql\":\"SQL\",\"native\":\"SQL natif\"}").unwrap());
pub mod query_level_labels {
    pub const NONE: &str = "Aucune requête";
    pub const BUILDER: &str = "Éditeur visuel";
    pub const SQL: &str = "SQL";
    pub const NATIVE: &str = "SQL natif";
}
pub const QUERY_LEVELS: &[&str] = &["none", "builder", "sql", "native"];
pub static QUERY_LIMITS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"joins\":4,\"filters\":24,\"aggregations\":12,\"breakouts\":3,\"fields\":80,\"sort\":6,\"rows\":2000,\"sql\":100000,\"variables\":20,\"bytes\":200000}").unwrap());
pub mod query_limits {
    pub const JOINS: i64 = 4;
    pub const FILTERS: i64 = 24;
    pub const AGGREGATIONS: i64 = 12;
    pub const BREAKOUTS: i64 = 3;
    pub const FIELDS: i64 = 80;
    pub const SORT: i64 = 6;
    pub const ROWS: i64 = 2000;
    pub const SQL: i64 = 100000;
    pub const VARIABLES: i64 = 20;
    pub const BYTES: i64 = 200000;
}
pub const ROW_OPS: &[&str] = &["eq", "ne", "in", "not_in", "gt", "gte", "lt", "lte", "contains", "empty", "not_empty"];
pub const ROWS_TESTS: &[&str] = &["some", "none", "at_least", "at_most"];
pub static RULE_ICON_NAMES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"up\":\"arrow-up\",\"down\":\"arrow-down\",\"dot\":\"circle\",\"warn\":\"triangle-alert\",\"check\":\"check\",\"flag\":\"flag\"}").unwrap());
pub mod rule_icon_names {
    pub const UP: &str = "arrow-up";
    pub const DOWN: &str = "arrow-down";
    pub const DOT: &str = "circle";
    pub const WARN: &str = "triangle-alert";
    pub const CHECK: &str = "check";
    pub const FLAG: &str = "flag";
}
pub static SCALE_PALETTES: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"green_red\":[\"#16a34a\",\"#facc15\",\"#dc2626\"],\"red_green\":[\"#dc2626\",\"#facc15\",\"#16a34a\"],\"blue\":[\"#eff6ff\",\"#60a5fa\",\"#1d4ed8\"]}").unwrap());
pub static SEMANTIC_GROUPS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("[{\"key\":\"identity\",\"label\":\"Identité\",\"types\":[\"pk\",\"fk\",\"entity_name\",\"title\"]},{\"key\":\"category\",\"label\":\"Catégorie\",\"types\":[\"category\",\"status\",\"business_boolean\"]},{\"key\":\"text\",\"label\":\"Texte\",\"types\":[\"description\",\"comment\",\"email\",\"url\",\"image_url\",\"avatar_url\",\"phone\",\"json\"]},{\"key\":\"geo\",\"label\":\"Géographie\",\"types\":[\"country\",\"region\",\"city\",\"zip\",\"address\",\"latitude\",\"longitude\"]},{\"key\":\"time\",\"label\":\"Temps\",\"types\":[\"created_at\",\"updated_at\",\"event_at\",\"birth_date\",\"cancelled_at\"]},{\"key\":\"measure\",\"label\":\"Mesure\",\"types\":[\"amount\",\"price\",\"cost\",\"discount\",\"percentage\",\"quantity\",\"score\",\"rating\",\"duration\"]}]").unwrap());
pub static SEMANTIC_LABELS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"pk\":\"Clé primaire\",\"fk\":\"Clé étrangère\",\"entity_name\":\"Nom d'entité\",\"title\":\"Titre\",\"category\":\"Catégorie\",\"status\":\"Statut\",\"business_boolean\":\"Booléen métier\",\"description\":\"Description\",\"comment\":\"Commentaire\",\"email\":\"E-mail\",\"url\":\"URL\",\"image_url\":\"URL d'image\",\"avatar_url\":\"Avatar\",\"phone\":\"Téléphone\",\"json\":\"JSON\",\"country\":\"Pays\",\"region\":\"Région\",\"city\":\"Ville\",\"zip\":\"Code postal\",\"address\":\"Adresse\",\"latitude\":\"Latitude\",\"longitude\":\"Longitude\",\"created_at\":\"Date de création\",\"updated_at\":\"Date de mise à jour\",\"event_at\":\"Date d'événement\",\"birth_date\":\"Date de naissance\",\"cancelled_at\":\"Date d'annulation\",\"amount\":\"Montant\",\"price\":\"Prix\",\"cost\":\"Coût\",\"discount\":\"Remise\",\"percentage\":\"Pourcentage\",\"quantity\":\"Quantité\",\"score\":\"Score\",\"rating\":\"Note\",\"duration\":\"Durée\"}").unwrap());
pub mod semantic_labels {
    pub const PK: &str = "Clé primaire";
    pub const FK: &str = "Clé étrangère";
    pub const ENTITY_NAME: &str = "Nom d'entité";
    pub const TITLE: &str = "Titre";
    pub const CATEGORY: &str = "Catégorie";
    pub const STATUS: &str = "Statut";
    pub const BUSINESS_BOOLEAN: &str = "Booléen métier";
    pub const DESCRIPTION: &str = "Description";
    pub const COMMENT: &str = "Commentaire";
    pub const EMAIL: &str = "E-mail";
    pub const URL: &str = "URL";
    pub const IMAGE_URL: &str = "URL d'image";
    pub const AVATAR_URL: &str = "Avatar";
    pub const PHONE: &str = "Téléphone";
    pub const JSON: &str = "JSON";
    pub const COUNTRY: &str = "Pays";
    pub const REGION: &str = "Région";
    pub const CITY: &str = "Ville";
    pub const ZIP: &str = "Code postal";
    pub const ADDRESS: &str = "Adresse";
    pub const LATITUDE: &str = "Latitude";
    pub const LONGITUDE: &str = "Longitude";
    pub const CREATED_AT: &str = "Date de création";
    pub const UPDATED_AT: &str = "Date de mise à jour";
    pub const EVENT_AT: &str = "Date d'événement";
    pub const BIRTH_DATE: &str = "Date de naissance";
    pub const CANCELLED_AT: &str = "Date d'annulation";
    pub const AMOUNT: &str = "Montant";
    pub const PRICE: &str = "Prix";
    pub const COST: &str = "Coût";
    pub const DISCOUNT: &str = "Remise";
    pub const PERCENTAGE: &str = "Pourcentage";
    pub const QUANTITY: &str = "Quantité";
    pub const SCORE: &str = "Score";
    pub const RATING: &str = "Note";
    pub const DURATION: &str = "Durée";
}
pub const SEMANTIC_TYPES: &[&str] = &["pk", "fk", "entity_name", "title", "category", "status", "business_boolean", "description", "comment", "email", "url", "image_url", "avatar_url", "phone", "json", "country", "region", "city", "zip", "address", "latitude", "longitude", "created_at", "updated_at", "event_at", "birth_date", "cancelled_at", "amount", "price", "cost", "discount", "percentage", "quantity", "score", "rating", "duration"];
pub const SOURCE_LOCALE: &str = "fr";
pub const SQL_FILTER_KINDS: &[&str] = &["date", "datetime", "number", "text"];
pub const SQL_VARIABLE_TYPES: &[&str] = &["text", "number", "date", "filter"];
pub const SUBSCRIPTION_FORMATS: &[&str] = &["pdf", "png", "summary"];
pub static SUMMARY_LIMITS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"cards\":8,\"rows\":40,\"chars\":12000,\"prompt\":2000}").unwrap());
pub mod summary_limits {
    pub const CARDS: i64 = 8;
    pub const ROWS: i64 = 40;
    pub const CHARS: i64 = 12000;
    pub const PROMPT: i64 = 2000;
}
pub const TEMPORAL_EXTRACTIONS: &[&str] = &["hour_of_day", "day_of_week", "day_of_month", "week_of_year", "month_of_year", "quarter_of_year"];
pub const TEMPORAL_UNITS: &[&str] = &["minute", "hour", "day", "week", "month", "quarter", "year"];
pub static TEXT_SCALE: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"sm\":0.85,\"md\":1,\"lg\":1.2,\"xl\":1.45}").unwrap());
pub mod text_scale {
    pub const SM: f64 = 0.85f64;
    pub const MD: f64 = 1f64;
    pub const LG: f64 = 1.2f64;
    pub const XL: f64 = 1.45f64;
}
pub const TEXT_SIZES: &[&str] = &["sm", "md", "lg", "xl"];
pub const THEME_FONTS: &[&str] = &["Inter", "Roboto", "Open Sans", "Lato", "Montserrat", "Poppins", "DM Sans", "Work Sans", "Nunito", "Raleway", "IBM Plex Sans", "Space Grotesk", "Outfit", "Manrope", "Sora", "Bricolage Grotesque", "Syne", "Unbounded", "Archivo", "Big Shoulders Display", "Bebas Neue", "Anton", "Playfair Display", "Merriweather", "Lora", "Source Serif 4", "Fraunces", "DM Serif Display", "JetBrains Mono"];
pub const VISIBILITIES: &[&str] = &["normal", "hidden", "technical"];
pub static VISIBILITY_LABELS: LazyLock<Value> = LazyLock::new(|| serde_json::from_str("{\"normal\":\"Normale\",\"hidden\":\"Masquée\",\"technical\":\"Technique\"}").unwrap());
pub mod visibility_labels {
    pub const NORMAL: &str = "Normale";
    pub const HIDDEN: &str = "Masquée";
    pub const TECHNICAL: &str = "Technique";
}
pub const VISUALIZATIONS: &[&str] = &["table", "scalar", "trend", "progress", "gauge", "bar", "row", "line", "area", "combo", "pie", "scatter", "bubble", "funnel", "radar", "polar", "bar_race", "line_race", "treemap", "sankey", "candlestick", "calendar", "pivot", "map"];
