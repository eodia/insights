# Journal des modifications

## 0.8.4 — 3 décembre 2026

### Nouveautés

- KPI : un picto à côté du chiffre, en tuile, en rond ou seul (sans fond), à gauche ou à droite,
  dans la couleur choisie. Il grandit avec la carte.
- Sources de données : une table s'ouvre sur ses lignes, au centre et sans cadre ; le nombre de
  lignes, Rafraîchir et Explorer passent en bas. La description et les colonnes sont dans un
  volet Documentation à droite, redimensionnable et refermable.
- Statut des tableaux de bord affiché aussi dans les listes : dossiers, accueil, favoris.

### Corrections

- Tableaux de bord : une rangée de KPI se réordonne de nouveau. Lâchée sur le bord d'un KPI, une
  carte se place avant ou après lui ; au milieu, elle s'empile.

## 0.8.3 — 2 décembre 2026

### Nouveautés

- Statut des tableaux de bord (Brouillon, En cours, Validé), choisi dans les Réglages et affiché
  en pastille à côté du titre : « Validé par Marc », avec l'auteur et la date au survol.
  Migration `0013_statut_tableau`.
- Filtres de catégorie : « Valeurs proposées » choisit la colonne du catalogue qui fournit la
  liste. Utile quand les cartes sont des questions SQL reliées par variable, qui ne donnaient
  qu'une saisie libre.
- Listes à recherche : la recherche trouve aussi les mots dans le désordre (« commandes canal »).

## 0.8.2 — 1er décembre 2026

### Corrections

- Filtres de tableau de bord reliés à une colonne d'un modèle avec jointure (`clients.ville`) :
  la colonne était mal enregistrée et la carte n'était pas filtrée. Les cartes déjà reliées
  doivent être reliées à nouveau.
- Liens de partage : les cartes gardent leur titre et leur visualisation (elles s'affichaient
  en tableau, sans titre).
- Colonnes calculées : elles peuvent lire les colonnes des jointures (`jointure.colonne`).
- Bandeau de limite de débit : une seule icône, bouton « Réessayer ».

## 0.8.1 — 30 novembre 2026

### Changement de comportement

- **Copilot sans quota par défaut.** `AI_HOURLY_QUOTA` n'a plus de valeur par défaut : absente
  ou vide, le copilot n'a aucune limite de messages. Définie, elle garde son effet (messages par
  personne et par heure, erreur `AI_QUOTA` au-delà). Une valeur invalide (0, négative, non
  entière) empêche maintenant le serveur de démarrer au lieu de revenir à 60.
  **À faire** : les instances qui comptaient sur l'ancienne limite de 60 doivent définir
  `AI_HOURLY_QUOTA=60` elles-mêmes. Le compose de démonstration garde sa limite de 30.

### Nouveautés

- Tableaux de bord : groupes d'onglets placés n'importe où, imbriqués, avec affichage
  conditionnel par volet.
- KPI empilés par glisser-déposer ; zones de couleur avec une couleur au choix.
- TCD à plusieurs valeurs, une colonne par valeur.
- « Imprimer la carte » dans le style de la carte : la retirer du PDF et des envois programmés.
- Filtres : un clic sur n'importe quel graphique filtre en passant ; liste de valeurs
  redimensionnable, valeurs longues en infobulle ; « Tous » retiré des pastilles.
- Copilot : attente animée puis reprise automatique après une limite de débit du fournisseur.

### Documentation

- Page « Passer à la 0.7 » retirée.
