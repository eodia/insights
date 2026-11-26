-- ────────────────────────────────────────────────────────────────────────
-- 0012 — La réinitialisation d'un mot de passe par un lien à usage unique.
--
-- Un administrateur de l'instance crée, depuis la fiche d'une personne, un lien qui lui fait
-- choisir un nouveau mot de passe — envoyé par e-mail quand un serveur SMTP est configuré,
-- sinon transmis par l'administrateur. Comme une invitation : seul le condensé du jeton est
-- gardé, le lien expire, ne sert qu'une fois, et un nouveau lien remplace le précédent.
--
-- Appliquée au démarrage, dans sa propre transaction, après toutes les précédentes.
-- Ni transaction explicite, ni CREATE INDEX CONCURRENTLY : elle s'exécute déjà dans une.
-- Une fois publiée, elle ne change plus : la correction va dans la suivante.
-- ────────────────────────────────────────────────────────────────────────

CREATE TABLE IF NOT EXISTS password_reset (
  id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id uuid NOT NULL REFERENCES app_user(id) ON DELETE CASCADE,
  token_hash text NOT NULL UNIQUE,
  created_by uuid REFERENCES app_user(id) ON DELETE SET NULL,
  created_at timestamptz NOT NULL DEFAULT now(),
  expires_at timestamptz NOT NULL,
  used_at timestamptz,
  emailed_at timestamptz
);
CREATE INDEX IF NOT EXISTS password_reset_user_idx ON password_reset (user_id);
