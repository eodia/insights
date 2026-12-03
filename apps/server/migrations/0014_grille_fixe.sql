-- ────────────────────────────────────────────────────────────────────────
-- 0014 — La grille d'un tableau de bord : tassée ou fixe.
--
-- Tassée (« packed », par défaut) : les cartes remontent combler les vides, et une carte
-- conditionnelle masquée laisse les suivantes prendre sa place. Fixe (« fixed ») : chaque carte
-- reste où on l'a posée ; une carte masquée laisse son emplacement vide.
--
-- Appliquée au démarrage, dans sa propre transaction, après toutes les précédentes.
-- Ni transaction explicite, ni CREATE INDEX CONCURRENTLY : elle s'exécute déjà dans une.
-- Une fois publiée, elle ne change plus : la correction va dans la suivante.
-- ────────────────────────────────────────────────────────────────────────

ALTER TABLE dashboard ADD COLUMN IF NOT EXISTS grid text NOT NULL DEFAULT 'packed' CHECK (grid IN ('packed', 'fixed'));
