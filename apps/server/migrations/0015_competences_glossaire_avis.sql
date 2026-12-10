-- ────────────────────────────────────────────────────────────────────────
-- 0015 — Le copilote apprend le métier : compétences (consignes écrites par un administrateur,
-- que le modèle charge quand la demande s'y prête), glossaire (les mots de l'équipe reliés aux
-- colonnes et métriques) et avis 👍/👎 sur ses réponses, que les administrateurs relisent.
--
-- Appliquée au démarrage, dans sa propre transaction, après toutes les précédentes.
-- Ni transaction explicite, ni CREATE INDEX CONCURRENTLY : elle s'exécute déjà dans une.
-- Une fois publiée, elle ne change plus : la correction va dans la suivante.
-- ────────────────────────────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS ai_skill (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  workspace_id uuid NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  name text NOT NULL,
  -- Quand s'en servir : ce que le modèle lit pour décider de la charger.
  description text NOT NULL DEFAULT '',
  instructions text NOT NULL DEFAULT '',
  enabled boolean NOT NULL DEFAULT true,
  created_by uuid REFERENCES app_user(id) ON DELETE SET NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS ai_skill_name_idx ON ai_skill (workspace_id, lower(name));

CREATE TABLE IF NOT EXISTS ai_glossary (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  workspace_id uuid NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  term text NOT NULL,
  synonyms text[] NOT NULL DEFAULT '{}',
  definition text NOT NULL DEFAULT '',
  -- [{ "kind": "column", "id": <db_column.id> } | { "kind": "metric", "id": <question.id> }]
  refs jsonb NOT NULL DEFAULT '[]',
  created_by uuid REFERENCES app_user(id) ON DELETE SET NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS ai_glossary_term_idx ON ai_glossary (workspace_id, lower(term));

CREATE TABLE IF NOT EXISTS ai_feedback (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  workspace_id uuid NOT NULL REFERENCES workspace(id) ON DELETE CASCADE,
  user_id uuid REFERENCES app_user(id) ON DELETE SET NULL,
  conversation_id uuid REFERENCES ai_conversation(id) ON DELETE SET NULL,
  -- Rang de la réponse dans la conversation (0 pour la première).
  turn int NOT NULL,
  rating smallint NOT NULL CHECK (rating IN (-1, 1)),
  comment text NOT NULL DEFAULT '',
  -- Ce qui a été demandé et répondu, gardé même si la conversation est effacée.
  question text NOT NULL DEFAULT '',
  answer text NOT NULL DEFAULT '',
  tools text[] NOT NULL DEFAULT '{}',
  skills text[] NOT NULL DEFAULT '{}',
  context_kind text,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS ai_feedback_turn_idx ON ai_feedback (conversation_id, turn);
CREATE INDEX IF NOT EXISTS ai_feedback_workspace_idx ON ai_feedback (workspace_id, created_at DESC);
