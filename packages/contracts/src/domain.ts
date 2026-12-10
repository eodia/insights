/**
 * Le domaine tel que l'API le sert : sources, structure, contenu, utilisateurs.
 * Une seule organisation par instance : aucune notion de tenant.
 */
import type {
  DashboardCard,
  DashboardParameter,
  DashboardTab,
  QuestionQuery,
  ResultColumn,
  Visualization,
} from './analytics'
import type {
  ColumnFormat,
  ColumnValue,
  Fingerprint,
  LookColor,
  SemanticType,
  Visibility,
} from './metadata'
import type { ResolvedTheme } from './themes'

// ── Moteurs ─────────────────────────────────────────────────────────────────

export const ENGINES = [
  'postgresql',
  'mysql',
  'sqlserver',
  'oracle',
  'snowflake',
  'mongodb',
  'iceberg',
  'trino',
] as const
export type Engine = (typeof ENGINES)[number]

/**
 * A source's Trino catalog name. The tiret is allowed, as in Trino's own catalog files
 * (`iceberg-raw-latest`): such a name is cited between double quotes in SQL.
 */
export const CATALOG_NAME_RE = /^[a-z][a-z0-9_-]{0,62}$/

export interface EngineField {
  readonly key: string
  readonly label: string
  /** `choice`: one of `options`, all in sight. */
  readonly type: 'text' | 'number' | 'password' | 'boolean' | 'textarea' | 'choice'
  readonly required?: boolean
  readonly placeholder?: string
  readonly default?: string | number | boolean
  /** Stored encrypted, never sent back to the browser. */
  readonly secret?: boolean
  readonly help?: string
  /** Values the field proposes, any other still accepted. */
  readonly suggestions?: readonly string[]
  readonly options?: readonly { readonly value: string; readonly label: string }[]
  /** Shown, required and kept only while the field `key` holds one of `is`. */
  readonly when?: { readonly key: string; readonly is: readonly string[] }
}

/**
 * The schemas a source keeps to, lower-cased; null: all those Trino sees. MySQL calls its
 * schemas databases, and Trino refuses one in the connection URL: the source's « Base de
 * données » is enforced here instead, by the synchronisation and the access decisions.
 */
export function sourceSchemas(
  engine: Engine,
  config: Readonly<Record<string, unknown>>,
): ReadonlySet<string> | null {
  if (engine !== 'mysql') return null
  const names = String(config.database ?? '')
    .split(',')
    .map((n) => n.trim().toLowerCase())
    .filter(Boolean)
  return names.length ? new Set(names) : null
}

/** Whether a field applies to these settings (its `when`); one that does not is ignored. */
export function fieldApplies(
  field: EngineField,
  settings: Readonly<Record<string, unknown>>,
): boolean {
  if (!field.when) return true
  const v = settings[field.when.key]
  return field.when.is.includes(String(v ?? ''))
}

/** A starting point for a source: field values to adjust, example values included. */
export interface EngineTemplate {
  readonly label: string
  readonly values: Readonly<Record<string, string>>
}

export interface EngineSpec {
  readonly engine: Engine
  readonly label: string
  /** The Trino connector the catalog is created with. */
  readonly connector: string
  readonly fields: readonly EngineField[]
  /** The engine's native SQL can be sent through `system.query`. */
  readonly nativeQuery: boolean
  readonly templates?: readonly EngineTemplate[]
}

const hostPort = (port: number): EngineField[] => [
  { key: 'host', label: 'Hôte', type: 'text', required: true, placeholder: 'db.exemple.fr' },
  { key: 'port', label: 'Port', type: 'number', required: true, default: port },
]

const S3 = [
  'fs.s3.enabled=true',
  's3.endpoint=https://s3.exemple.fr',
  's3.region=eu-west-3',
  's3.path-style-access=true',
  's3.aws-access-key=',
  's3.aws-secret-key=',
]

/** Catalog files of the usual lakehouse connectors, checked against Trino 483. */
const TRINO_TEMPLATES: EngineTemplate[] = [
  {
    label: 'Iceberg · metastore Hive',
    values: {
      connector: 'iceberg',
      properties: [
        'iceberg.catalog.type=hive_metastore',
        'hive.metastore.uri=thrift://metastore:9083',
        ...S3,
      ].join('\n'),
    },
  },
  {
    label: 'Iceberg · catalogue REST',
    values: {
      connector: 'iceberg',
      properties: [
        'iceberg.catalog.type=rest',
        'iceberg.rest-catalog.uri=https://catalogue.exemple.fr',
        'iceberg.rest-catalog.warehouse=',
        ...S3,
      ].join('\n'),
    },
  },
  {
    label: 'Iceberg · AWS Glue',
    values: {
      connector: 'iceberg',
      properties: [
        'iceberg.catalog.type=glue',
        'hive.metastore.glue.region=eu-west-3',
        'fs.s3.enabled=true',
        's3.region=eu-west-3',
      ].join('\n'),
    },
  },
  {
    label: 'Hive',
    values: {
      connector: 'hive',
      properties: ['hive.metastore.uri=thrift://metastore:9083', ...S3].join('\n'),
    },
  },
  {
    label: 'Delta Lake',
    values: {
      connector: 'delta_lake',
      properties: ['hive.metastore.uri=thrift://metastore:9083', ...S3].join('\n'),
    },
  },
  {
    label: 'ClickHouse',
    values: {
      connector: 'clickhouse',
      properties: [
        'connection-url=jdbc:clickhouse://clickhouse.exemple.fr:8123/',
        'connection-user=',
        'connection-password=',
      ].join('\n'),
    },
  },
]

const ICEBERG_FIELDS: EngineField[] = [
  {
    key: 'catalog_type',
    label: 'Catalogue Iceberg',
    type: 'choice',
    required: true,
    default: 'hive_metastore',
    options: [
      { value: 'hive_metastore', label: 'Metastore Hive' },
      { value: 'rest', label: 'Catalogue REST' },
      { value: 'glue', label: 'AWS Glue' },
    ],
  },
  {
    key: 'metastore_uri',
    label: 'URI du metastore',
    type: 'text',
    required: true,
    placeholder: 'thrift://metastore:9083',
    help: 'Plusieurs URI séparées par des virgules.',
    when: { key: 'catalog_type', is: ['hive_metastore'] },
  },
  {
    key: 'rest_uri',
    label: 'URI du catalogue REST',
    type: 'text',
    required: true,
    placeholder: 'https://catalogue.exemple.fr/api/catalog',
    when: { key: 'catalog_type', is: ['rest'] },
  },
  {
    key: 'warehouse',
    label: 'Entrepôt (warehouse)',
    type: 'text',
    placeholder: 'Facultatif',
    when: { key: 'catalog_type', is: ['rest'] },
  },
  {
    key: 'rest_credential',
    label: 'Identifiant OAuth2',
    type: 'password',
    secret: true,
    placeholder: 'client_id:secret',
    help: 'Facultatif : un catalogue ouvert n’en demande pas. Gardé chiffré, comme un mot de passe.',
    when: { key: 'catalog_type', is: ['rest'] },
  },
  {
    key: 'rest_scope',
    label: 'Scope OAuth2',
    type: 'text',
    placeholder: 'PRINCIPAL_ROLE:ALL',
    when: { key: 'catalog_type', is: ['rest'] },
  },
  {
    key: 'rest_token',
    label: 'Jeton OAuth2',
    type: 'password',
    secret: true,
    help: 'À la place de l’identifiant : un jeton déjà délivré.',
    when: { key: 'catalog_type', is: ['rest'] },
  },
  {
    key: 'vended_credentials',
    label: 'Accès au stockage fournis par le catalogue',
    type: 'boolean',
    help: 'Le catalogue REST délivre les accès aux fichiers (vended credentials) : les clés S3 deviennent inutiles.',
    when: { key: 'catalog_type', is: ['rest'] },
  },
  {
    key: 'glue_region',
    label: 'Région Glue',
    type: 'text',
    required: true,
    placeholder: 'eu-west-3',
    when: { key: 'catalog_type', is: ['glue'] },
  },
  {
    key: 's3_endpoint',
    label: 'Endpoint S3',
    type: 'text',
    placeholder: 'https://s3.exemple.fr',
    help: 'Vide pour AWS ; sinon l’adresse de MinIO, Ceph, Scality…',
  },
  {
    key: 's3_region',
    label: 'Région S3',
    type: 'text',
    required: true,
    default: 'us-east-1',
    help: 'Exigée même hors AWS : gardez us-east-1 pour MinIO.',
  },
  { key: 's3_access_key', label: 'Clé d’accès S3', type: 'text' },
  { key: 's3_secret_key', label: 'Clé secrète S3', type: 'password', secret: true },
  {
    key: 's3_path_style',
    label: 'Adresses de type chemin (path-style)',
    type: 'boolean',
    help: 'Nécessaire pour MinIO et la plupart des S3 sur site.',
  },
]

const credentials: EngineField[] = [
  { key: 'user', label: 'Utilisateur', type: 'text', required: true },
  { key: 'password', label: 'Mot de passe', type: 'password', secret: true },
]

export const ENGINE_SPECS: Readonly<Record<Engine, EngineSpec>> = {
  postgresql: {
    engine: 'postgresql',
    label: 'PostgreSQL',
    connector: 'postgresql',
    nativeQuery: true,
    fields: [
      ...hostPort(5432),
      { key: 'database', label: 'Base de données', type: 'text', required: true },
      ...credentials,
      { key: 'ssl', label: 'SSL', type: 'boolean', default: false },
    ],
  },
  mysql: {
    engine: 'mysql',
    label: 'MySQL / MariaDB',
    connector: 'mysql',
    nativeQuery: true,
    fields: [
      ...hostPort(3306),
      {
        key: 'database',
        label: 'Base de données',
        type: 'text',
        placeholder: 'ventes, crm',
        help: 'Seules ces bases sont exposées, séparées par des virgules ; vide, toutes celles que l’utilisateur voit.',
      },
      ...credentials,
      { key: 'ssl', label: 'SSL', type: 'boolean', default: false },
    ],
  },
  sqlserver: {
    engine: 'sqlserver',
    label: 'SQL Server',
    connector: 'sqlserver',
    nativeQuery: true,
    fields: [
      ...hostPort(1433),
      { key: 'database', label: 'Base de données', type: 'text', required: true },
      ...credentials,
      { key: 'encrypt', label: 'Chiffrer la connexion', type: 'boolean', default: true },
      {
        key: 'trust_server_certificate',
        label: 'Faire confiance au certificat du serveur',
        type: 'boolean',
        default: false,
      },
    ],
  },
  oracle: {
    engine: 'oracle',
    label: 'Oracle',
    connector: 'oracle',
    nativeQuery: true,
    fields: [
      ...hostPort(1521),
      {
        key: 'service',
        label: 'Nom de service',
        type: 'text',
        required: true,
        placeholder: 'ORCLPDB1',
      },
      ...credentials,
    ],
  },
  snowflake: {
    engine: 'snowflake',
    label: 'Snowflake',
    connector: 'snowflake',
    nativeQuery: true,
    fields: [
      {
        key: 'account',
        label: 'Compte',
        type: 'text',
        required: true,
        placeholder: 'xy12345.eu-west-1',
      },
      ...credentials,
      { key: 'database', label: 'Base de données', type: 'text', required: true },
      { key: 'warehouse', label: 'Entrepôt', type: 'text', required: true },
      { key: 'role', label: 'Rôle', type: 'text' },
    ],
  },
  mongodb: {
    engine: 'mongodb',
    label: 'MongoDB',
    connector: 'mongodb',
    nativeQuery: false,
    fields: [
      {
        key: 'connection_url',
        label: 'Chaîne de connexion',
        type: 'password',
        required: true,
        secret: true,
        placeholder: 'mongodb://utilisateur:motdepasse@hote:27017/',
      },
    ],
  },
  iceberg: {
    engine: 'iceberg',
    label: 'Apache Iceberg',
    connector: 'iceberg',
    nativeQuery: false,
    fields: ICEBERG_FIELDS,
  },
  trino: {
    engine: 'trino',
    label: 'Connecteur Trino (avancé)',
    connector: '',
    nativeQuery: false,
    fields: [
      {
        key: 'connector',
        label: 'Connecteur',
        type: 'text',
        required: true,
        placeholder: 'iceberg, hive, delta_lake…',
        help: 'La valeur de connector.name dans le fichier du catalogue.',
        suggestions: [
          'iceberg',
          'hive',
          'delta_lake',
          'hudi',
          'clickhouse',
          'elasticsearch',
          'opensearch',
          'kafka',
          'cassandra',
          'bigquery',
          'redshift',
          'druid',
          'pinot',
          'tpch',
          'memory',
        ],
      },
      {
        key: 'properties',
        label: 'Propriétés',
        type: 'textarea',
        secret: true,
        placeholder: 'hive.metastore.uri=thrift://metastore:9083',
        help: 'Une propriété par ligne, au format clé=valeur : le fichier du catalogue, sans connector.name. Une valeur laissée vide est ignorée.',
      },
    ],
    templates: TRINO_TEMPLATES,
  },
}

// ── Utilisateurs ────────────────────────────────────────────────────────────

export interface UserSummary {
  readonly id: string
  readonly name: string
  readonly email: string
  readonly color: LookColor | null
}

export interface Me extends UserSummary {
  /** Administrator of the current space — or of the instance, which administers them all. */
  readonly is_admin: boolean
  /** Administrator of the instance: every space, and the spaces themselves. */
  readonly is_instance_admin: boolean
  /** The groups the person belongs to in the current space. */
  readonly groups: readonly { id: string; name: string }[]
  /** Their personal folder in the current space. */
  readonly personal_folder: string
  readonly locale: string
  /** The space the person works in: what every screen and every query is about. */
  readonly workspace: Workspace
  /** The spaces they can enter. */
  readonly workspaces: readonly Workspace[]
  /** Rights in the current space. */
  readonly can: {
    readonly manage_sources: boolean
    readonly manage_metadata: boolean
    readonly manage_permissions: boolean
    readonly use_sql: boolean
    readonly create_folders: boolean
    /** Its name, its look, its members. */
    readonly manage_workspace: boolean
    /** Creating spaces: the instance's administrators. */
    readonly create_workspaces: boolean
  }
  readonly ai_enabled: boolean
  /**
   * The maps' background chosen by the instance (`MAP_TILES_URL`): a tile URL template, `off`
   * for none — an instance cut off from the internet —, null for the map's own choice.
   */
  readonly map_tiles?: string | null
  readonly map_tiles_attribution?: string | null
  /** `MAP_CARTO_KEY`: CARTO's key, drawing plain maps with its tiles rather than greyed OSM ones. */
  readonly map_carto_key?: string | null
}

// ── Espaces ─────────────────────────────────────────────────────────────────

export type WorkspaceRole = 'admin' | 'member'

/**
 * A space of the instance: a team, a subsidiary. It has its sources (and those shared with
 * it), its folders and their content, its groups and their rights; people belong to one or
 * several.
 */
export interface Workspace {
  readonly id: string
  readonly name: string
  readonly description: string | null
  readonly color: LookColor | null
  /** A lucide name, `emoji:…` or `img:https://…`. */
  readonly icon: string | null
  /** The person's role; null for an instance administrator who is not a member. */
  readonly role: WorkspaceRole | null
  readonly members: number
  readonly archived: boolean
}

export interface WorkspaceMember extends UserSummary {
  readonly role: WorkspaceRole
  readonly added_at: string
}

export interface UserRow extends UserSummary {
  readonly active: boolean
  readonly groups: readonly string[]
  readonly attributes: Readonly<Record<string, string>>
  readonly created_at: string
  readonly last_login_at: string | null
  readonly auth: readonly string[]
}

export type GroupKind = 'admin' | 'all' | 'custom'

export interface Group {
  readonly id: string
  readonly name: string
  readonly kind: GroupKind
  readonly description: string | null
  readonly members: number
}

// ── Sources ─────────────────────────────────────────────────────────────────

export type SyncStatus = 'never' | 'queued' | 'running' | 'ok' | 'failed'

export interface Datasource {
  readonly id: string
  readonly name: string
  readonly engine: Engine
  /** Name of the catalog in Trino: what SQL cites, `catalog.schema.table`. */
  readonly catalog: string
  readonly description: string | null
  /** The connection settings, without any secret. */
  readonly config: Readonly<Record<string, string | number | boolean>>
  /** Which secret fields hold a value. */
  readonly secrets: readonly string[]
  readonly options: DatasourceOptions
  readonly sync: {
    readonly schedule: 'hourly' | 'daily' | 'manual'
    readonly status: SyncStatus
    readonly last_at: string | null
    readonly error: string | null
  }
  readonly stats: { readonly schemas: number; readonly tables: number; readonly columns: number }
  readonly created_at: string
  /** The space it belongs to: its connection, its sync and its metadata are managed there. */
  readonly workspace: { readonly id: string; readonly name: string }
  /** Seen from a space it is shared with: read here, managed in its own. */
  readonly shared: boolean
  /** The spaces it is shared with — told to its own space only. */
  readonly shared_with: readonly { readonly id: string; readonly name: string }[]
}

export interface DatasourceOptions {
  readonly native_sql?: boolean
  readonly timezone?: string
  /** Trino catalog properties set on top of the defaults (metadata cache, pushdown…). */
  readonly trino_properties?: Readonly<Record<string, string>>
  /** Schemas the sync skips. */
  readonly excluded_schemas?: readonly string[]
  /** The only schemas shown and synchronised (all the others are left out); absent: all. */
  readonly schemas?: readonly string[]
  /** Names to show for schemas: `p1_iid_eurus_bd` → « Eurus ». */
  readonly schema_labels?: Readonly<Record<string, string>>
  /**
   * Owners of views (Trino users of the base the catalog comes from) whose views may read this
   * catalog: a view runs with its owner's rights by default (SECURITY DEFINER).
   */
  readonly view_owners?: readonly string[]
  /** Materialized views refreshed by themselves: every so many hours, by `schema.name`. */
  readonly view_refresh?: Readonly<Record<string, number>>
  /**
   * A technical catalog: in Trino for the views of the sources that depend on it, never shown
   * as a source, never synchronised, read by no one directly — only by those views' owners.
   */
  readonly internal?: boolean
  /** The technical catalogs this source's views read (their ids). */
  readonly dependencies?: readonly string[]
  /** Cache TTL in seconds for the results read from this source; null: the instance's. */
  readonly cache_ttl?: number | null
  /**
   * Kept by the host application (`PUT /api/v1/host/source`), not by hand; each person reads it
   * with their own rights there (`HOST_ACCESS_URL`), in every space.
   */
  readonly delegated?: boolean
}

/** A technical catalog a source depends on, as its settings list it. */
export interface SourceDependency {
  readonly id: string
  readonly name: string
  readonly catalog: string
  readonly engine: Engine
  /** The other sources depending on it too. */
  readonly shared_with: readonly string[]
}

/** A comment on a card of a dashboard, read by everyone who opens it. */
export interface CardComment {
  readonly id: string
  readonly card: string
  readonly body: string
  readonly author: UserSummary | null
  readonly created_at: string
  readonly edited_at: string | null
  /** Its author's: they may change or remove it. */
  readonly mine: boolean
}

/** A date — or a span — marked on a chart over time: « grève du 12 ». */
export interface Annotation {
  readonly id: string
  /** On a saved question: wherever it shows. */
  readonly question: string | null
  /** On a card keeping its own query. */
  readonly dashboard: string | null
  readonly card: string | null
  /** `YYYY-MM-DD`. */
  readonly at: string
  readonly end: string | null
  readonly label: string
  readonly color: string | null
  readonly author: UserSummary | null
  readonly mine: boolean
}

/** A dashboard's filters and tab kept under a name — Qlik's bookmarks. */
export interface DashboardSavedView {
  readonly id: string
  readonly name: string
  /** The filters' values, by filter id. */
  readonly values: Readonly<Record<string, unknown>>
  readonly tab: string | null
  /** Seen by everyone who opens the dashboard. */
  readonly shared: boolean
  /** Applied when its author opens the dashboard. */
  readonly is_default: boolean
  readonly mine: boolean
  readonly author: UserSummary | null
}

/** A Trino view of a source, as its catalog defines it. */
export interface SourceView {
  readonly schema: string
  readonly name: string
  /** Its SELECT, as Trino keeps it. */
  readonly definition: string
  /** The table insights describes it as, once synchronised. */
  readonly table: string | null
  /** A materialized view: its result kept, read as a table, refreshed by hand or on a schedule. */
  readonly materialized: boolean
  /** When its result was last computed (a materialized view). */
  readonly fresh_at: string | null
  /** `FRESH`, `STALE`, `UNKNOWN`: whether its result still matches its tables, as Trino says. */
  readonly freshness: string | null
  /** Refreshed by itself every so many hours; `null`: by hand. */
  readonly refresh_hours: number | null
}

/** What reads a view: what an edit or a removal of it would touch. */
export interface ViewImpact {
  readonly questions: readonly {
    readonly id: string
    readonly name: string
    readonly type: string
  }[]
  readonly dashboards: readonly { readonly id: string; readonly name: string }[]
  /** Those of other spaces the source is shared with: counted, not named. */
  readonly elsewhere: number
}

/** A schema of a source as its settings list it: shown or not, and its name to show. */
export interface SourceSchema {
  readonly name: string
  readonly shown: boolean
  /** A schema of the engine's own machinery: hidden whatever is chosen. */
  readonly system: boolean
  readonly label: string | null
  /** Its synchronised tables. */
  readonly tables: number
}

// ── Structure ───────────────────────────────────────────────────────────────

export type ItemStatus = 'active' | 'removed'

export type TableKind = 'table' | 'view' | 'materialized_view'

export interface TableMeta {
  readonly id: string
  readonly datasource: string
  readonly schema: string
  readonly name: string
  /** `catalog.schema.table`, quoted as Trino wants it. */
  readonly qualified: string
  readonly label: string
  readonly description: string | null
  readonly native_comment: string | null
  readonly visibility: Visibility
  readonly entity: string | null
  readonly color: LookColor | null
  readonly icon: string | null
  readonly display_column: string | null
  readonly row_count: number | null
  /** What it is for Trino: a view shows by its own pictogram. */
  readonly kind: TableKind
  readonly status: ItemStatus
  readonly synced_at: string | null
  readonly columns?: readonly ColumnMeta[]
}

export interface ColumnMeta {
  readonly id: string
  readonly table: string
  readonly name: string
  readonly position: number
  /** The Trino type: `varchar`, `decimal(10,2)`, `timestamp(3) with time zone`. */
  readonly type: string
  readonly native_type: string | null
  readonly label: string
  readonly description: string | null
  readonly native_comment: string | null
  readonly visibility: Visibility
  readonly semantic: SemanticType | null
  readonly format: ColumnFormat
  readonly unit: string | null
  readonly pk: boolean
  readonly nullable: boolean
  /** The column this one points to, when a key. */
  readonly fk: { readonly column: string; readonly table: string; readonly name: string } | null
  readonly fingerprint: Fingerprint | null
  readonly has_values: boolean
  readonly status: ItemStatus
  /** The type it had before the last sync, when it changed. */
  readonly type_changed_from: string | null
}

export interface Relation {
  readonly id: string
  readonly from: { readonly table: string; readonly column: string }
  readonly to: { readonly table: string; readonly column: string }
  readonly origin: 'detected' | 'manual'
}

export interface SyncReport {
  readonly schemas: { readonly added: number; readonly removed: number }
  readonly tables: { readonly added: number; readonly removed: number }
  readonly columns: { readonly added: number; readonly removed: number; readonly retyped: number }
  readonly fingerprinted: number
  readonly values: number
  /**
   * What could not be read this time (too slow, or an error): a schema, `schema.table` or
   * `schema.table.column`. Their known structure and values are kept as they were. `items`
   * names the first ones only.
   */
  readonly skipped?: { readonly count: number; readonly items: readonly string[] }
}

export interface JobState {
  readonly id: string
  readonly kind: string
  readonly status: 'queued' | 'running' | 'done' | 'failed'
  readonly progress: { readonly step: string; readonly done: number; readonly total: number }
  readonly error: string | null
  readonly result: unknown
  readonly created_at: string
  readonly finished_at: string | null
}

// ── Contenu ─────────────────────────────────────────────────────────────────

export type ItemKind = 'question' | 'model' | 'metric' | 'dashboard' | 'folder'
export type ContentAccess = 'view' | 'edit' | 'manage'

export interface Folder {
  readonly id: string
  readonly parent: string | null
  readonly name: string
  readonly description: string | null
  readonly color: LookColor | null
  readonly icon: string | null
  /** The owner of a personal folder. */
  readonly personal: string | null
  readonly access: ContentAccess
  readonly path: readonly { readonly id: string; readonly name: string }[]
  /** The theme set on this folder itself (null: it inherits). */
  readonly theme: string | null
  /** The theme it wears: its own, or the nearest parent's. */
  readonly resolved_theme?: ResolvedTheme | null
}

export type QuestionType = 'question' | 'model' | 'metric'

export interface Question {
  readonly id: string
  readonly type: QuestionType
  readonly name: string
  readonly description: string | null
  readonly folder: string | null
  /** The dashboard it was created in, and belongs to: such a question sits in no folder. */
  readonly dashboard: { readonly id: string; readonly name: string } | null
  readonly query: QuestionQuery
  readonly visualization: Visualization
  /** A model's column metadata (labels, semantic types, formats), by result name. */
  readonly columns_meta: Readonly<Record<string, Partial<ResultColumnMeta>>> | null
  readonly cache_ttl: number | null
  readonly created_by: UserSummary | null
  readonly updated_by: UserSummary | null
  readonly created_at: string
  readonly updated_at: string
  readonly access: ContentAccess
  readonly archived: boolean
  /** The theme it wears: its dashboard's, or its folder's. */
  readonly resolved_theme?: ResolvedTheme | null
}

export interface ResultColumnMeta {
  readonly label: string
  readonly description: string
  readonly semantic: SemanticType | null
  readonly format: ColumnFormat
}

export interface Dashboard {
  readonly id: string
  readonly name: string
  readonly description: string | null
  readonly folder: string | null
  readonly tabs: readonly DashboardTab[]
  readonly cards: readonly DashboardCard[]
  readonly parameters: readonly DashboardParameter[]
  /** Seconds between two automatic refreshes; null: never. */
  readonly auto_refresh: number | null
  readonly cache_ttl: number | null
  readonly preload: boolean
  readonly created_by: UserSummary | null
  readonly created_at: string
  readonly updated_at: string
  readonly access: ContentAccess
  readonly archived: boolean
  /** The theme set on the dashboard itself (null: its folder's). */
  readonly theme: string | null
  /** The theme it wears: its own, or its folder's (or a parent's). */
  readonly resolved_theme: ResolvedTheme | null
  /** All the screen's width (`full`), or an A4 page in landscape, centred (`a4`). */
  readonly width: DashboardWidth
  /** Cards packed upwards (`packed`), or each kept where it was put (`fixed`). */
  readonly grid: DashboardGrid
  /** Where it stands — draft, in progress, validated —, signed by who set it; null: none. */
  readonly status: DashboardStatus | null
}

export type DashboardStatusValue = 'draft' | 'in_progress' | 'validated'

export interface DashboardStatus {
  readonly value: DashboardStatusValue
  readonly by: UserSummary | null
  readonly at: string | null
}

/** How wide a dashboard is drawn. */
export type DashboardWidth = 'full' | 'a4'

/** How a dashboard's cards hold on the grid: packed upwards, or each where it was put. */
export type DashboardGrid = 'packed' | 'fixed'

export interface ItemSummary {
  readonly kind: ItemKind
  readonly id: string
  readonly name: string
  readonly description: string | null
  readonly folder: string | null
  readonly viz?: string
  readonly updated_at: string
  readonly updated_by: UserSummary | null
  readonly bookmarked?: boolean
  /** A dashboard's status, when it has one. */
  readonly status?: DashboardStatus
}

export interface Snippet {
  readonly id: string
  readonly name: string
  readonly description: string | null
  readonly content: string
}

/** A query as it ran over a period: a question's, or the same SQL run again. */
export interface QueryPerformance {
  readonly key: string
  readonly question: { readonly id: string; readonly name: string } | null
  /** Its SQL, the last run's. */
  readonly sql: string
  readonly runs: number
  /** Runs served by the cache: not counted in the times. */
  readonly cached: number
  readonly errors: number
  readonly avg_ms: number
  readonly p95_ms: number
  readonly max_ms: number
  /** The time it took Trino, all runs together: where the effort pays most. */
  readonly total_ms: number
  readonly last_at: string
}

export interface PerformanceReport {
  readonly days: number
  readonly runs: number
  readonly cached: number
  readonly errors: number
  readonly avg_ms: number
  readonly p95_ms: number
  /** Runs past the slowness threshold. */
  readonly slow: number
  readonly slow_ms: number
  readonly queries: readonly QueryPerformance[]
}

/** The assistant's advice on a query: what slows it, what to do. */
export interface QueryAdvice {
  /** Markdown: the diagnosis, the actions ranked, a rewritten query when one helps. */
  readonly advice: string
  /** Trino's plan, as EXPLAIN gives it — `null` when it could not be read. */
  readonly plan: string | null
}

export interface QueryExecution {
  readonly id: string
  readonly user: UserSummary | null
  readonly origin:
    | 'editor'
    | 'question'
    | 'card'
    | 'api'
    | 'mcp'
    | 'copilot'
    | 'share'
    | 'home'
    | 'subscription'
    | 'alert'
  readonly question: string | null
  readonly sql: string
  readonly duration_ms: number
  readonly rows: number | null
  readonly error: string | null
  readonly cached: boolean
  readonly at: string
}

export type { ColumnValue, ResultColumn }

/** A person's home page, as they arranged it: a dashboard of their own. */
export interface HomeLayout {
  readonly tabs?: readonly DashboardTab[]
  readonly cards: readonly DashboardCard[]
  readonly parameters?: readonly DashboardParameter[]
}

/** What a version keeps of a dashboard: all one may change, nothing of who may see it. */
export interface DashboardSnapshot {
  readonly name: string
  readonly description: string | null
  readonly tabs: readonly DashboardTab[]
  readonly cards: readonly DashboardCard[]
  readonly parameters: readonly DashboardParameter[]
  readonly theme: string | null
  readonly width: DashboardWidth
  /** Absent from versions kept before it existed. */
  readonly grid?: DashboardGrid
  readonly auto_refresh: number | null
  readonly cache_ttl: number | null
  readonly preload: boolean
}

/** A saved state of a dashboard: who saved it, when — and, for a restore, which one it brought back. */
export interface DashboardVersion {
  readonly id: string
  readonly at: string
  readonly author: UserSummary | null
  /** `restore:<date>` when the version brought back an older one. */
  readonly note: string | null
  readonly snapshot: DashboardSnapshot
}

/** Something to tell a person: someone mentioned them. */
export interface AppNotification {
  readonly id: string
  readonly kind: 'mention'
  readonly actor: UserSummary | null
  readonly dashboard: { readonly id: string; readonly name: string } | null
  readonly question: { readonly id: string; readonly name: string } | null
  readonly card: string | null
  /** The words, the mentions as « @Name ». */
  readonly excerpt: string
  readonly created_at: string
  readonly read: boolean
}
