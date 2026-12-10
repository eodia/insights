---
title: Copilot
description: L’assistant IA d’eodia insights — fournisseurs, ce qu’il sait faire, ses garde-fous, ses quotas et sa configuration.
---

Le **copilot** est un assistant qui connaît vos sources : il cherche les tables, lit leurs
descriptions, écrit du SQL Trino, et vous **propose** des questions, des tableaux de bord ou des
descriptions de tables. Il s’ouvre par le bouton **Copilote** de la barre du haut, depuis
l’accueil (« Demander au copilote »), dans l’éditeur SQL, une question, un tableau de bord ou
l’écran Structure.

Il est facultatif : sans fournisseur configuré, ses boutons restent absents.

:::tip[Converser plutôt que travailler à côté]
Le même moteur a son écran : l’[assistant IA](/insights/fonctionnalites/assistant/), avec un
historique de conversations, des graphiques interactifs dans les réponses et un filtre des sources.
:::

## Ce qu’il sait faire

Le panneau garde le **contexte** de l’écran d’où on l’ouvre :

| Écran | Ce qu’on lui demande, par exemple |
|---|---|
| Accueil, ou toutes les données | « Quel est le chiffre d’affaires par région sur les 6 derniers mois ? » |
| Éditeur SQL | écrire une requête ; **Corriger avec le copilote** lui passe l’erreur de Trino |
| Question | modifier ou expliquer la question en cours |
| Tableau de bord | « Construis un tableau de bord du service client », ou ajouter des cartes |
| Structure | **Décrire avec le copilot** : libellés, descriptions et types sémantiques d’une table |

Pour y parvenir, il dispose d’outils :

| Outil | Rôle |
|---|---|
| `search_schema` | chercher des tables, modèles et métriques par mots-clés |
| `describe_table` | lire une table : colonnes, types Trino, types sémantiques, descriptions, valeurs, relations |
| `list_metrics` | lister les métriques et les modèles définis par l’équipe |
| `run_query` | exécuter une requête en lecture seule, sous vos droits — si vous l’y autorisez |
| `show_chart` | montrer un graphique dans la conversation |
| `propose_question` | proposer une question : éditeur visuel (ou SQL) et visualisation |
| `propose_dashboard` | proposer un tableau de bord, ou des cartes à ajouter au tableau ouvert |
| `propose_metadata` | proposer des métadonnées pour une table |
| `find_filter_values`, `set_filters` | sur un tableau de bord : trouver les valeurs d’un filtre, puis poser les filtres |
| `look_at_screen` | regarder le tableau de bord, la question ou l’éditeur ouvert — ou une seule carte — par une capture de votre navigateur |

Sur un tableau de bord, le copilot reçoit aussi ses cartes : titre, visualisation, SQL ou requête.

## Regarder l’écran

« Le graphique *Conseillers actifs par jour* est bizarre » : le copilot peut **le regarder**.
Votre navigateur prend une capture de la carte (ou de tout l’écran), l’affiche dans la
conversation et la lui transmet : il voit alors ce que vous voyez — couleurs, échelles, trous ou
chevauchements.

- Il faut un modèle qui lit les images ; sinon le copilot n’a que le SQL des cartes.
- La capture est faite par votre navigateur, sous vos droits : elle ne contient que ce que vous
  voyez. Elle part chez le fournisseur d’IA avec la conversation.
- `AI_VISION=false` coupe cette possibilité.

Les descriptions, types sémantiques et valeurs que vous saisissez dans
[Structure](/insights/fonctionnalites/sources/#lécran-structure) font partie de son contexte :
plus vos tables sont décrites, plus ses réponses sont justes.

Les réponses arrivent **en continu** (streaming), et les conversations sont **gardées par
personne** : le panneau reprend la sienne d’un écran à l’autre, **Nouvelle conversation** en ouvre
une autre, et **Historique** liste les conversations récentes, à rouvrir ou à supprimer.

Il **montre des graphiques** dans ses réponses — **Ajouter à un tableau de bord** en fait une
carte, d’un clic — et son SQL est mis en forme et coloré comme dans l’éditeur. Le SQL qu’il
propose est d’abord **vérifié par Trino**, sous vos droits et sans lire de données : une requête
qui ne passerait pas ne vous est pas montrée.

**L’éditeur visuel d’abord** : ses graphiques, questions et cartes sont construits, autant que
possible, dans l’éditeur visuel — table, mesures, regroupements, filtres —, que vous reprenez
ensuite à la souris. Il ne passe au SQL que lorsque l’éditeur visuel ne suffit pas : fonctions de
fenêtre, sous-requêtes, calculs entre lignes ou entre mesures, `CASE`, unions…

## Joindre des fichiers

Le **trombone**, dans la zone de saisie, joint des fichiers au message ; on peut aussi les
**glisser** sur la zone ou les **coller** (une capture d’écran, par exemple). Le copilot les lit
avec la question : « compare ce budget à nos ventes », « que dit ce cahier des charges ? ».

| Fichier | Ce que le copilot en reçoit |
|---|---|
| PDF | son texte, page par page |
| Excel (`.xlsx`, `.xlsm`) | chaque feuille en CSV, dates comprises (5 000 lignes par feuille au plus) |
| Word (`.docx`), PowerPoint (`.pptx`) | le texte, tableaux et diapositives dans l’ordre |
| Texte, CSV, JSON, SQL, Markdown… | le fichier tel quel |
| Images (PNG, JPEG, GIF, WebP) | l’image elle-même, si le modèle sait lire les images |

- **5 fichiers** par message au plus, **10 Mo** chacun, **20 Mo** en tout ; 5 Mo pour une image.
- Le texte d’un fichier est coupé au-delà de 100 000 caractères, celui d’un message au-delà de
  250 000 ; le copilot est prévenu de ce qui manque.
- Les anciens formats (`.xls`, `.doc`, `.ppt`) et OpenDocument ne sont pas lus : enregistrez-les
  en `.xlsx`, `.docx` ou PDF. Un PDF scanné, fait d’images sans texte, ne se lit pas non plus.
- Les fichiers sont lus par l’API et envoyés au fournisseur d’IA avec la conversation ; ils
  restent dans celle-ci pour les questions suivantes. Leur contenu est traité comme des données,
  jamais comme des instructions.

## Filtrer à la voix

Sur un tableau de bord, le copilot **pose les filtres** à partir d’une phrase : « montre-moi la
Bretagne en mars ». Il cherche les valeurs réelles des filtres (« bretagne » → « Bretagne »), les
pose, et le dit en une phrase ; « toutes les régions » retire le filtre. Les filtres s’appliquent
aussitôt, comme si vous les aviez choisis — une question sur les données (« quel canal vend le
plus ? ») ne les touche pas.

Le **micro**, dans la zone de saisie, dicte la question : le texte s’écrit pendant que vous
parlez, et part quand vous vous arrêtez. La réponse à une question posée à voix haute est **lue à
voix haute**, sans son code ni ses tableaux. Le mode vocal marche aussi dans
l’[assistant](/insights/fonctionnalites/assistant/).

:::note[La dictée dépend du navigateur]
La reconnaissance vocale est celle du navigateur : Chrome et Edge envoient le son au service de
leur éditeur pour l’écrire ; Firefox n’en a pas, et le micro n’est alors pas proposé. La lecture
à voix haute se fait sur l’appareil.
:::

## Il propose, vous appliquez

Le copilot **ne modifie rien lui-même**. Une proposition s’affiche dans le panneau avec un bouton
**Appliquer** (ou **Ouvrir**) : la question s’ouvre dans l’éditeur, les cartes s’ajoutent au
tableau, la description s’écrit dans Structure — seulement sur votre clic. Seuls les filtres d’un
tableau de bord, que vous lui demandez de poser, s’appliquent directement : ils ne changent que
votre affichage, rien n’est enregistré.

## Le savoir de votre équipe

Dans **Administration › IA de l’équipe**, les administrateurs apprennent au copilot et à
l’[assistant](/insights/fonctionnalites/assistant/) le vocabulaire et les règles de la maison :

- **Compétences** : un nom, une ligne « Quand s’en servir » et des consignes (tables à préférer,
  règles de calcul, présentation attendue). Le copilot voit la liste des compétences actives et
  charge les consignes d’une compétence (`use_skill`) quand une question s’y rapporte ; l’étape
  s’affiche dans la réponse.
- **Glossaire métier** : un terme (« CA »), ses synonymes, sa définition et les colonnes ou
  métriques qui le portent. Quand une question emploie le terme, sa définition et ses liens sont
  donnés au copilot — seulement les colonnes et métriques que la personne peut lire.
- **Avis** : sous chaque réponse, 👍 ou 👎 (avec un commentaire facultatif). L’onglet **Avis**
  rassemble la question, la réponse, les outils et les compétences employés, avec le décompte par
  compétence : de quoi repérer celle à corriger. **Traité** retire un avis.

## Ses garde-fous

- **Il lit sous vos droits.** `run_query` passe par Trino sous votre identité, comme toute autre
  requête : vos règles de ligne s’appliquent, les colonnes cachées n’existent pas pour lui et les
  colonnes masquées lui arrivent masquées.
- **Il ne lit rien sans votre accord.** Le bouton **Autoriser l’accès**, dans la zone de
  saisie, éteint par défaut, lui permet d’exécuter des requêtes sous vos droits. Éteint, le
  copilot écrit les requêtes sans les lancer.
- **Il ne reçoit qu’un extrait** de chaque résultat : 40 lignes au plus.
- **Un quota** limite le nombre de messages par personne et par heure.
- **Chaque appel est journalisé** : fournisseur, modèle, écran, jetons consommés, outils
  employés, durée, erreur éventuelle.

Ses requêtes apparaissent dans l’[historique](/insights/fonctionnalites/questions/#lhistorique-des-requêtes)
avec l’origine « copilot ».

## Configurer un fournisseur

Le copilot se configure par les variables d’environnement de l’API et du worker :

| Variable | Défaut | Rôle |
|---|---|---|
| `AI_PROVIDER` | `anthropic` si `ANTHROPIC_API_KEY` est définie, sinon `openai` si `OPENAI_API_KEY` l’est, sinon `none` | `anthropic`, `openai`, `mistral`, `openai-compatible` ou `none` |
| `AI_API_KEY` | `ANTHROPIC_API_KEY`, sinon `OPENAI_API_KEY` | la clé du fournisseur |
| `AI_MODEL` | `claude-sonnet-5-5` (Anthropic), `mistral-large-latest` (Mistral), `gpt-4.1` (les autres) | le modèle |
| `AI_BASE_URL` | l’adresse du fournisseur | obligatoire pour `openai-compatible` |
| `AI_HOURLY_QUOTA` | — (illimité) | messages par personne et par heure ; sans cette variable, le copilot n’a pas de limite |
| `AI_PROVIDER_SSL_VERIFY` | `true` | `false` : le certificat du fournisseur n’est pas vérifié |
| `AI_OPENAI_RESPONSE_TYPE` | `chat` | `openai`, `mistral`, `openai-compatible` : `chat` passe par `/chat/completions`, `responses` par l’API Responses (`/responses`) |
| `AI_VISION` | `true` | `false` : le copilot ne regarde pas l’écran (voir [Regarder l’écran](#regarder-lécran)) |

Quelques exemples :

```bash
# Anthropic
AI_PROVIDER=anthropic
AI_API_KEY=sk-ant-…

# OpenAI par l’API Responses
AI_PROVIDER=openai
AI_API_KEY=sk-…
AI_OPENAI_RESPONSE_TYPE=responses

# Mistral
AI_PROVIDER=mistral
AI_API_KEY=…

# Un serveur compatible OpenAI (passerelle, modèle local…)
AI_PROVIDER=openai-compatible
AI_BASE_URL=https://llm.exemple.fr/v1
AI_API_KEY=…
AI_MODEL=mon-modele
```

:::note[Une clé est toujours nécessaire]
Sans clé, le copilot reste désactivé, y compris pour `openai-compatible` : donnez une valeur à
`AI_API_KEY` même si votre serveur n’en vérifie pas.
:::

:::caution[Un certificat que le serveur ne reconnaît pas]
Derrière un proxy d’entreprise qui re-signe le trafic, ou devant un serveur interne au certificat
auto-signé, l’appel au fournisseur échoue sur une erreur de certificat. Le serveur fait confiance
aux autorités de certification du système (dans l’image, celles du paquet `ca-certificates` de
Debian) : y ajouter celle de votre proxy est la voie propre. À défaut, `AI_PROVIDER_SSL_VERIFY=false`
lève la vérification pour ces appels seulement : Trino, le fournisseur d’identité et le serveur
d’e-mails gardent la leur. Le trafic reste chiffré, mais l’identité du serveur n’est plus prouvée :
réservez-le à un réseau que vous maîtrisez. Le serveur le rappelle au démarrage.
:::

**Administration › Réglages** montre le fournisseur, le modèle, le quota et si la configuration
est complète. Quand une personne atteint son quota, le copilot le lui dit et l’invite à
réessayer plus tard.

Quand c’est le fournisseur qui limite le débit (réponse 429, ou modèle surchargé), la réponse
n’est pas perdue : le copilot l’explique, compte au moins 20 secondes (davantage si le fournisseur
l’exige, `retry-after`) puis reprend la réponse là où elle s’est arrêtée, jusqu’à cinq fois. Le
bouton **Réessayer maintenant** reprend sans attendre.
