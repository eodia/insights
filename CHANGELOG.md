# Journal des modifications

## 0.8.8 — 10 décembre 2026

### Nouveautés

- Cartes : de vraies cartes, zones colorées (pays, régions, départements, communes, codes
  postaux) ou points (latitude et longitude, ou villes reconnues par leur nom). Plusieurs fonds
  au choix avec miniatures, dont un hérité du thème, en clair comme en sombre. Variables
  `MAP_TILES_URL`, `MAP_TILES_ATTRIBUTION` et `MAP_CARTO_KEY`.
- Découpages de cartes propres à chaque espace (Administration › Personnaliser) : des zones qui
  regroupent des départements, ou un GeoJSON importé ou collé, exportable et lisible brut. Les
  données s'y rattachent par le nom de la zone, ses autres noms, son code, le département, la
  commune ou le code postal. API `/api/v1/map-layers`.
- Copilote : il regarde l'écran (capture d'une carte ou d'un tableau de bord, `AI_VISION`),
  privilégie l'éditeur visuel et ne passe au SQL que si nécessaire, et sait utiliser l'API
  Responses d'OpenAI (`AI_OPENAI_RESPONSE_TYPE`).
- IA de l'équipe : compétences, glossaire métier et avis 👍/👎 sur les réponses, que les
  administrateurs retrouvent pour améliorer le copilote.
- « Quoi de neuf » : les nouveautés de la version présentées à la première connexion.
- Graphiques combinés à deux axes Y, chaque mesure en ligne ou en barres. Points de valeur sur
  la course de courbes. Format des périodes au choix : complet, numéro ou court.
- Filtres SQL : une variable `{{canal}}` propose ses valeurs possibles, avec leur volume.
- Piles de KPI : espacement et séparateur discret, impression et PDF fidèles à l'écran.
- Administration regroupée en onglets : Accès (personnes, groupes, permissions), Audit (journal
  et historique) et Personnaliser (thèmes, découpages). Les espaces se gèrent depuis le
  sélecteur d'espace.
- Un titre de carte tronqué s'affiche en entier au survol.

### Corrections

- « Agrandir » une carte de l'accueil ne l'écrase plus et montre son titre.
- Une carte géographique ne passe plus au-dessus des boîtes de dialogue.
- À l'impression : ni curseur de zoom, ni barre d'outils des tableaux, ni valeur de KPI coupée.

## 0.8.7 — 9 décembre 2026

### Performances

- Accueil : les « chiffres clés automatiques » disparaissent (route `/api/v1/home/insights`).
  Ils lançaient, à chaque visite et pour chaque personne, des agrégations mensuelles sur les
  plus grandes tables, que Trino ne pouvait pas déléguer à certaines sources (Oracle) : elles
  rapatriaient les tables entières et saturaient le serveur. Le bloc « À surveiller » ne
  montre plus que les alertes, déclenchées puis en veille.

## 0.8.6 — 4 décembre 2026

### Nouveautés

- Tableaux de bord sur tablette et mobile : les cartes se réorganisent sur deux colonnes, puis
  une seule, et les piles de KPI se replient. L'édition garde la disposition d'origine. Sur
  mobile, le menu s'ouvre en tiroir et les actions de l'en-tête passent sous le titre.
- Graphiques : l'ordre des séries et des valeurs se règle par glisser-déposer ou par un tri.
- Thèmes : « eodia » est le thème dont on hérite par défaut, et la palette suit l'héritage. Une
  question créée dans un tableau de bord ou un dossier reprend son thème. Huit polices
  d'affichage pour les titres (Sora, Bricolage Grotesque, Syne, Unbounded…).
- Tableaux croisés : couleurs du thème, et un message plus lisible quand le filtre écarte tout.

### Corrections

- Le sélecteur de couleur ne se referme plus pendant la saisie d'un code.
- La grille d'un tableau de bord occupe de nouveau toute la largeur.
- Le logo de l'en-tête est centré verticalement et mieux espacé du titre.
## 0.8.5 — 3 décembre 2026

### Nouveautés

- Tableau croisé hiérarchique : plusieurs niveaux en lignes et en colonnes (région › rayon,
  année › semestre), un sous-total par groupe, repli et dépli d'un clic ou en entier. Dans les
  réglages, les niveaux se réordonnent par glisser-déposer, passent des lignes aux colonnes, et
  chacun se trie et se filtre dans son groupe. Les sous-totaux se masquent.
- Tableaux de bord : grille fixe en option dans les Réglages, les cartes ne se tassent plus et
  la grille montre où les poser.
- Piles de KPI : un titre, une disposition en colonne ou côte à côte, des KPI réordonnés dans la
  pile ou sortis de celle-ci.
- Pendant un glisser, une carte tenue un instant au-dessus ou au-dessous d'une autre lui fait de
  la place.
- Barre de progression : min et max réglables, objectif en curseur, couleurs conditionnelles et
  fond de carte conditionnel.
- Graphiques : valeurs affichées sur toutes les marques, au choix.

### Corrections

- Les Réglages d'un tableau de bord défilent quand ils sont longs.
- La liste des mentions ne déborde plus dans les commentaires.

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
