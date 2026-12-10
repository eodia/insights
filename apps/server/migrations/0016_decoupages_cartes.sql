-- ────────────────────────────────────────────────────────────────────────
-- 0016 — Découpages de cartes : des zones propres à l'espace — caisses, secteurs, agences —
-- faites de départements regroupés ou importées en GeoJSON, que toutes les cartes de l'espace
-- peuvent colorer.
--
-- Appliquée au démarrage, dans sa propre transaction, après toutes les précédentes.
-- Ni transaction explicite, ni CREATE INDEX CONCURRENTLY : elle s'exécute déjà dans une.
-- Une fois publiée, elle ne change plus : la correction va dans la suivante.
-- ────────────────────────────────────────────────────────────────────────


CREATE TABLE IF NOT EXISTS map_layer (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  workspace_id uuid NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name text NOT NULL,
  -- 'departements' : chaque zone regroupe des départements ; 'geojson' : contours importés.
  source text NOT NULL DEFAULT 'departements' CHECK (source IN ('departements', 'geojson')),
  -- [{ "id", "name", "code", "aliases": [], "departements": ["35", …] }]
  zones jsonb NOT NULL DEFAULT '[]',
  -- FeatureCollection : une entité par zone, propriétés { id, fr, k }.
  shape jsonb NOT NULL DEFAULT '{"type":"FeatureCollection","features":[]}',
  created_by uuid REFERENCES app_user(id) ON DELETE SET NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS map_layer_name_idx ON map_layer (workspace_id, lower(name));