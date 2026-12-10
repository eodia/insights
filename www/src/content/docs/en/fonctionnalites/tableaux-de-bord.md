---
title: Dashboards
description: Cards, associative filters, tabs, forecasts, auto-refresh and result caching.
---

A **dashboard** arranges cards on a **24-column** grid, split into tabs if needed, and filtered
together. Each card runs in Trino under the permissions of the person viewing it: two people with
different permissions see different numbers on the same dashboard.

## Editing a dashboard

**Edit** opens a **draft**: nothing is visible to others until **Save**, and
**Cancel** discards the changes. In it, you move and resize
cards with the mouse, and add tabs, cards and filters.

| Limit | Value |
|---|---|
| Cards | 60 |
| Tabs | 12 |
| Filters | 16 |

## Cards

| Card | Content |
|---|---|
| **Question** | a saved question, model or metric, with its visualization — or a different one, specific to the card |
| **Title** | a section heading: size, weight, alignment, font, colour, capitals, subtitle, and a highlight (line beneath, bar on the left, colour band) — the brush next to the title, in edit mode |
| **Text** | Markdown; `{{filter_id}}` displays a filter's value |
| **Filter pane** | a filter's list, laid in the grid |
| **Buttons** | a row of buttons, one per value of a category filter (“Web · Mobile · Marketplace”): a click chooses it, **All** clears it; values the other filters exclude fade |
| **Variable** | a number the reader sets, with a slider or the keyboard — an objective, a rate: the value of a number filter, which SQL questions cite as `{{objective}}` |
| **Link to a dashboard** | a button or a tile opening another dashboard (and one of its tabs); the filters chosen go to the filters of the same name there |
| **AI summary** | a few lines the assistant writes from the chosen cards, filters applied, as instructed; rewritten when the filters change |
| **Image** | a logo, a diagram, a photo, by its URL; a click may open a page |
| **Separator** | a line (solid, dashed, dotted) or just room |
| **Embedded page** | a page from elsewhere, by its URL |

In edit mode, the header takes a tint and a floating bar, at the bottom, adds cards: **Question**,
**Title**, **Text**, **Filter pane**, **Buttons**, and **More** for the others. A card's settings
(its filter, its link, its image, its instruction…) are in its menu, **Settings…**.

**Card style…**, in the same menu, changes its background: **Normal**, **Highlight** (a subtle
gradient of the theme's colour), **Dark** (a black card, for a key figure), or a colour of your
choice — transparent included. Texts and chart adapt to it.

**The AI summary** reads, for each chosen card (eight at most), a few dozen rows of its result —
with the rights of whoever looks, filters applied — and nothing else: enough to say what matters
without spending too much. The same text is kept ten minutes for the same filters; **Rewrite**
asks for a new one. An AI provider must be configured.

**Add a question** searches the questions, models and metrics you can
read; each one shows its folder. A question can also come from its own screen (**Add to a
dashboard**) or from a suggestion by the
[copilot](/insights/en/fonctionnalites/copilot/).

A card's title opens its question. Its menu lets you **refresh** it, **expand** it to full
screen, **open the question**, **duplicate** it, **remove** it — removing a card does not delete
the question —, and **move** it:

- **To tab ›** sends it to another tab of the same dashboard;
- **To another dashboard…** places it on another dashboard,
  in the chosen tab. Its links to filters stay behind: filters are not the same from one
  dashboard to another.

A duplicated card — on its own, or with its tab — is an **independent copy**: it keeps its own
query, and editing it makes it a question of its own. The original does not change.

The open tab is part of the URL (`?tab=…`): a link opens the right tab, and the browser’s
**Back** / **Forward** buttons move from one tab to another.

### A question created in the dashboard

**New question**, in **Add a question** or in the dashboard’s **…** menu,
opens the editor; when you save, the card is placed in the tab you started from and the
dashboard reopens. This question **belongs to the dashboard**:

- it does not appear in any folder or in search;
- it takes the dashboard’s permissions (sharing the dashboard shares it too);
- it is copied with the dashboard and deleted with it; removing its card archives it, putting
  the card back restores it;
- **Move…**, in the editor, files it in a folder (it becomes a question like any
  other) or sends it to another dashboard.

## Filters

**Filter** adds a filter to the dashboard. Five types:

| Type | Value | Connects to |
|---|---|---|
| **Period** | a predefined period (`This month`, `Last 12 months`…) or a specific one | a date column |
| **Category** | one or more values, chosen from the list of the column’s values | a text, number or boolean column |
| **Text** | a text, searched for in the column | a text column |
| **Number** | equal to, between, at least, at most | a numeric column |
| **Date granularity** | day, week, month… among those offered | a grouped date column |

Each filter has a label, an identifier (`{{periode}}`) and a **default value** (**use the current value**
takes the one currently displayed). A category
filter may or may not accept multiple values.

**Configuring a filter.** In edit mode, select a filter: a panel shows its type, its name,
whether it accepts multiple values, its default value (**use the current value**) and how many
cards it drives.

**Connecting a filter to cards.** Each card offers the column the filter restricts — a column of
its table or of a related table — or, for a SQL question, one of its
[variables](/insights/en/fonctionnalites/questions/#variables). **Link all cards** does it all at once: it lists the columns the cards have in common, with the
number of cards that have each one, and suggests the one bearing the filter’s name. **Unlink
all** removes the links. A card that is not connected ignores the filter.

**Values offered.** A category filter’s list shows the values of the column the cards tie it
to. For a SQL question tied through a variable, it is the column of that name (the one the
variable filters, or the one the query compares with `{{variable}}`) in a table the query reads.
If none fits, choose in the filter’s panel the catalog column to read its values from
(otherwise, the filter asks for typed values).

### Associative filters

A category filter’s list reads at a glance:

| Color | What it is |
|---|---|
| **Green** | the selected values |
| **White** | the possible values: the other filters leave them some rows |
| **Gray**, below | the values excluded by the other filters |

Each value shows its rows within the scope of the other filters (and its total), with a
proportional bar; the filter’s header and chip show **the share of rows** the selection keeps
(“74 %”). The values come from the data, read under your permissions; the colors and icons are
the ones defined in [Structure](/insights/en/fonctionnalites/sources/).

| Action | Effect |
|---|---|
| Click | selects or deselects the value |
| **Shift** + click | selects the range from the last value clicked |
| **Ctrl** (⌘) + click | keeps only this value |
| ↑ ↓, **Space** | move, select |
| **Shift** + ↑ ↓ | extend the selection |
| **Ctrl** + **A** | all possible values |
| **Delete** | no value |
| **Enter** | close |

The **All**, **Excluded** (the grayed-out values), **Invert** and **Clear**
buttons do the rest. Selections apply as you go; the list keeps the
order it had when opened. Only filters set on the **same table** restrict the possible values.

### Click a chart to filter

Outside edit mode, clicking a bar, a slice or a point applies its value to the filter connected
to that column: clicking the “Web” bar filters the whole dashboard on that channel.

- **Shift** (or **Ctrl**, ⌘) + click **adds** the category to the selection, or removes it;
- clicking the only selected category removes the filter;
- on a period, **Shift** + click extends the period to the one clicked.

The chart the selection starts from is not restricted by it: it keeps all its categories, with
the unselected ones faded, so you can add more. The other cards are filtered.

:::note[The server decides what a card filters]
The filters a card receives are read from the saved dashboard, on the server side: a caller sends
values, never the list of columns to filter. A shared link therefore cannot be used to hijack a
card.
:::

### A filter pane in the grid

**Filter pane** (in edit mode) lays a card showing a dashboard filter as it is: a category
filter's green, white and grey associative list, or the choice of a period, a number, a text.
What is chosen there is the filter's value: the top bar, the other cards and clicks on charts
follow, and the pane follows them in turn.

## Display conditions

A card — or a whole tab — can show only under a condition: in edit mode, the card's
⋯ menu › **Display condition…**, or the eye next to the tab's name. Three kinds of rules, to
combine (**all** or **at least one**):

| Rule | Example |
|---|---|
| **On a filter** | *Status* has exactly one value chosen, at least one, none; is, or is not, a given value |
| **SQL query** | `SELECT count(*) > 5000 FROM boutique.public.commandes WHERE {{statut}}`: yes if the first value is true |
| **On the card's result** | has at least one row, none, at least or at most N rows |

When the condition does not hold, the card or the tab **disappears**; a card below moves up. A
rule on a filter is read without a query, and a card it hides does not run its own. In a SQL
query, `{{name}}` receives a filter's value, as a condition on the column given; the query runs
with the rights of whoever looks, a shared link included. In edit mode, everything stays visible:
a **Conditional** or **Hidden** badge tells where each card stands.

## Card charts

Each card is configured like a question: shape (including **radar**), palette, colors per series,
highlighting, average, sorting, top N… — see
[Visualizations](/insights/en/fonctionnalites/visualisations/) — and can **extend its trend**:
see [Forecasts](/insights/en/fonctionnalites/previsions/).

**A goal on a key figure.** A **Number** or **Trend** card takes a **goal** (a value to reach, a
label, and whether lower is better): a gauge under the figure shows where it stands — “82% of
goal”, then **Goal reached** in green. The card's menu › **Alerts…** then offers, in one click, to
**be told when the goal is no longer met**.

## Explaining a change

**Why is it moving?**, in a card's menu or on a right click on a point of a curve over time,
compares the period — the latest, or the one clicked — with the one before. The difference is
broken down **column by column**: for each, the values that moved it most, with their change and
their share of the difference; the column that explains it best comes first. On top, the AI
writes a short conclusion from these figures (without an AI provider, a conclusion drawn from the
figures alone).

It is computed under your permissions, with the dashboard's filters applied. It is offered only
for cards whose question — built with the visual editor — moves along a date.

## Drilling down

Outside edit mode, a right click on a bar or a point of a question built with the visual editor
opens its detail, **within the card**:

- **Drill into this period** goes one time unit down: a year opens on its months, a month on its
  days;
- **Break down by…** splits the clicked value by another column of its table — “Brittany” by
  city, by product.

A breadcrumb shows under the title (“All › 2026 › March”): each step leads back to it, **All**
returns to the start. Drilling lives in the card only: the saved question is not changed, and
the other cards are not filtered.

## Refresh and display

- **Auto-refresh**: the timer in the toolbar — never, every minute, every 5 or 15 minutes, or
  every hour; its gauge fills up until the next refresh.
- **Refresh** reruns the cards, bypassing the cache. Cards stay on screen while they are
  recomputed: their marks slide to the new values, as when you change a filter.
- **Export to PDF**: an A4 layout in the dashboard's [theme](/insights/en/fonctionnalites/themes/),
  with a cover page, applied filters and page numbers.
- **⋯ › Presentation mode**, for a meeting room or a wall display: the dashboard full screen,
  its tabs following one another (every 15, 30, 60 or 120 seconds), its figures refreshing by
  themselves, the time in a corner. The arrows change tab, **Space** pauses, **Escape** leaves.
- **Width**, in the dashboard's **Settings**: **Full width** (the whole screen) or **A4 page**,
  centred at the width of a landscape page — it reads as it prints.
- **Grid**, in the dashboard's **Settings**: **Packed** (cards move up to fill gaps) or
  **Fixed**: each card stays where you put it, a hidden conditional card leaves its space, and
  the grid's cells are drawn while editing.
- **On a tablet or a phone**, the dashboard adapts, like a Bootstrap grid: the cards widen and
  move to the next line (a third or a half of the width on a tablet, the whole width on a
  phone, where numbers in a stack go two by two), in reading order. The layout you edit and
  save stays the wide screen's. Below 768 px the sidebar opens as a drawer from the menu button;
  on a tablet it starts folded into its rail.
- **Status**, in the dashboard's **Settings**: **Draft**, **In progress** or **Validated**,
  shown as a pill next to the title (“Validated by Marc”), with its author and date on hover.
- **Duplicate**, **Add to favorites**, **Share** (see
  [Sharing](/insights/en/fonctionnalites/partage/)).

## Tabs

In edit mode, a tab's **handle** ⋮⋮ moves it (or Alt + ← / →); its settings icon — or a
double click, or a right click — opens its settings: its name, a **pictogram** and a **colour**
(taken up by its underline), a **description**, its display condition. There you **duplicate** a
tab, its cards with it — each an independent copy —, or delete it.

Hovering a tab shows a **tooltip** with its description and a preview of what it holds: a
picture of the tab as last seen, or else the map of its cards.

### Tabs inside the page

**Add › ⋯ › Tabs** puts a **tab group** anywhere in the grid, at the size you want. Each tab of
the group has its own grid: drag cards into it (the targeted area lights up), or **Add here**
sends the next additions there. A group goes inside another, up to 4 levels and 12 tabs per
group. Its tabs have the same settings as the page's — name, pictogram, colour, description and
**display condition** — and a card's **Move** menu offers the groups' tabs too. Deleting a group
deletes its cards; duplicating it copies them.

### Stacking numbers

A number card (number, trend, progress) dragged onto **the middle** of another shows **Stack
here**: on release, both sit **side by side in one card**. Stack more the same way; a card taken
out of the stack (**Move** menu) lets it close up, and a stack of one card becomes that card
again. Dragged onto the **edge** of a card, a bar shows it: the card goes before or after it in
its row. Held a moment over the **top** or **bottom** of a card, the others move apart to make
room for it above or below.

While editing, the stack’s header offers **Add a title** and a button to **lay it out as a
column** (numbers top to bottom) or **side by side**. The numbers’ handles reorder them within the
stack; dropped **outside the stack** (**Take out of the stack**), a number becomes a card again,
just below it.

In PDF, a group’s tabs unfold one after the other, under their names; a stack keeps its card, its
numbers side by side or in a column, as on screen. A page is squeezed a little rather than left
half empty.

In edit mode too, a **floating pill** at the bottom of the screen adds cards (question, title,
text, filter pane, buttons…); **Undo** and **Redo** (Ctrl + Z, Ctrl + Shift + Z) take back and
redo each change of the draft. A card added is brought into view and glows a moment.

## Views, selections and links

- **Previous / next selection**: the two arrows at the end of the filter band walk through the
  selections made, backward and forward.
- **Saved views**: the **Views** menu keeps the chosen filters and the open tab under a name —
  “Brittany, this month” —, for yourself or for everyone; one can open by default.
- **A link that keeps everything**: the dashboard's address carries the tab and the filters
  that differ from the defaults. **⋯ › Copy the link to this view** copies it; whoever opens it
  sees the same (under their own permissions).
- **Back from a question**: opened from a card's title or menu, a question shows a button that
  brings you back to the dashboard, its tab, its filters and its position.

## Comments and annotations

A bubble in a card's header opens its **comments**: “drop due to the strike on the 12th”.
Everyone who opens the dashboard reads them and answers; each person deletes their own.

Right click on a point of a curve over time › **Annotate this point…**: a **dated marker** — or a
period — with a label and a colour, drawn on the chart. Set on a saved question, it follows it
wherever it shows.

## Versions and mentions

Every save keeps a **version** of the dashboard. **⋯ › Version history** lists them, newest
first: who saved it, when, and what it changed (“Added: Sales by channel”, “Tab “Customers”
removed”, “Switched to A4 page”…). A version you pick shows as it was; **Restore this version**
puts it back — it becomes the latest, nothing is lost.

In a comment or an annotation, **@** followed by a name **mentions** someone in the workspace.
They are told in the application (the bell in the top bar) and by e-mail when a mail server is
configured — only if they can open the dashboard.

## Data cards

A question card's ⋯ menu offers, besides refresh and expand:

- **Export the data** as CSV, Excel or JSON, with the dashboard's filters (100,000 rows at most);
- **View as table**: the figures behind the chart, for a glance;
- **Copy as image**: the card in the clipboard, ready to paste in a message;
- **Alerts…**: be told when the question crosses a threshold (see
  [Subscriptions and alerts](/insights/en/fonctionnalites/abonnements/)).

## Export and send

**⋯ › Export as PDF…** picks the tabs, orientation, paper (A4, A3, Letter), cover page, a title
and a note, then opens the preview. Each page carries the theme's logo and its number at the
foot. **⋯ › Subscriptions…** sends the dashboard at set times: see
[Subscriptions and alerts](/insights/en/fonctionnalites/abonnements/).

To leave a card out of the PDF and the deliveries, turn off **Print the card** in
**⋯ › Card style…**, in edit mode: it then carries a **Not printed** badge. For a group, everything
it holds is left out with it.

## A home page of your own

The **home** page is a dashboard of your own, edited like any other. **Customise** opens the
editor: the same toolbar to add cards, **Ctrl + Z** to step back, headings, texts, questions,
card styles. Nobody else sees it.

Its blocks can be removed and added back from the toolbar:

| Block | What it shows |
|---|---|
| **My favourites** | the starred dashboards and questions — reorder them by dragging, or remove them |
| **Recently viewed** | what you opened last |
| **What's new** | what changed over the last two months |
| **To watch** | your alerts: those that triggered, then those keeping watch |
| **Shortcuts**, **Tables**, **Data sources** | create a question, a SQL query, a dashboard; the largest tables; the state of the sources |

At the top, a strip keeps your **key figures**: **Pin a key figure** picks one from your
questions, or **Pin to home page** in a card's menu. They are computed again on each visit,
under your permissions. All of it on a quiet background — a fine grid and two soft lights, green
and violet.

## Result caching

Trino does not keep results: eodia insights does it for it. A card or question result is kept
for a certain time, and the card then displays “result from …”.

The cache **key** is made of the compiled SQL **and a fingerprint of the person’s permissions**
(their groups and attributes): two people with different permissions never share an entry. SQL
editor queries are never cached, and any permission change clears the cache.

The retention time is decided from the most specific to the most general:

1. the **question**’s (configurable through the API, field `cache_ttl`);
2. the **dashboard**’s (**Settings › Cache**: no cache, 5 minutes, 1 hour,
   24 hours, or the instance’s);
3. the one of the **sources** read (the shortest, if several set one);
4. the **instance**’s, in **Administration › Settings**: a fixed
   duration, or an **adaptive duration**, proportional to the time the query took (a 10-second
   query is kept about 17 minutes, between 1 minute and 24 hours);
5. failing that, `CACHE_TTL` (300 seconds).

Past that time, a result is not thrown away at once: it is kept `CACHE_STALE_TTL` seconds more
(7 days by default, `0` to do without). A dashboard being opened shows it **right away**, the
result’s time at the top of the card, while the query runs again; the card updates as soon as
the fresh data arrives. Like the rest of the cache, it is only shown to people with exactly the
same permissions.

Results are kept in the PostgreSQL catalog, shared by all replicas, with a small in-memory cache
in front. **Clear cache**, in **Administration › Settings**, forces the
next queries to hit the sources again.

### Preloaded dashboards

A dashboard marked **Preloaded** (in its **Settings**) is kept warm by the worker:
every 15 minutes, it runs its cards with the filters’ default values, **under its author’s
permissions**. People who have the same permissions as the author then find their results
already ready; the others trigger their own queries, as usual.

:::tip[An icon before the title]
In edit mode, the button left of a card's title picks its icon — an icon, an emoji or an image — then shown in a small badge before the title, and in the PDF.
:::
