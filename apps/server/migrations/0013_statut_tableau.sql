-- ────────────────────────────────────────────────────────────────────────
-- 0013 — Le statut d'un tableau de bord : brouillon, en cours ou validé.
--
-- Posé dans ses réglages, montré à côté de son nom. On garde qui l'a posé et quand : un
-- tableau validé se lit « Validé par Marc ». Sans statut (NULL), rien n'est montré.
--
-- Appliquée au démarrage, dans sa propre transaction, après toutes les précédentes.
-- Ni transaction explicite, ni CREATE INDEX CONCURRENTLY : elle s'exécute déjà dans une.
-- Une fois publiée, elle ne change plus : la correction va dans la suivante.
-- ────────────────────────────────────────────────────────────────────────

ALTER TABLE dashboard ADD COLUMN IF NOT EXISTS status text CHECK (status IN ('draft', 'in_progress', 'validated'));
ALTER TABLE dashboard ADD COLUMN IF NOT EXISTS status_by uuid REFERENCES app_user(id) ON DELETE SET NULL;
ALTER TABLE dashboard ADD COLUMN IF NOT EXISTS status_at timestamptz;
