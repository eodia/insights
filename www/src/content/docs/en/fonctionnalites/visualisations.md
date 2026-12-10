---
title: Visualizations
description: Twenty-four chart types, palettes everyone can read, highlighting, average, sorting and top N.
---

The **Visualization** panel of a question — or of a dashboard card — chooses the
shape of the result and configures it. The formats and value appearance defined in
[Structure](/insights/en/fonctionnalites/sources/#values) apply automatically.

## Chart types

The picker organizes chart types by purpose. A sparkle marks the **recommended** type for the
result; a type that doesn't suit it is dimmed, and its tooltip explains why.

| Family | Types | For |
|---|---|---|
| **Key figures** | Number, Trend, Progress, Gauge | a figure, its change, its share of a goal |
| **Compare** | Bar, Row, **Radar**, **Polar bar** | categories against each other; the radar compares profiles across 3 to 30 criteria, on a common scale |
| **Trend** | Line, Area, Combo, **Candlestick**, **Bar race**, **Line race**, **Calendar** | tracking over time — and [forecasting](/insights/en/fonctionnalites/previsions/); races replay history period by period |
| **Distribution** | Pie (on several rings), **Treemap**, Funnel, **Flows (Sankey)** | shares, shares of shares, stages, paths |
| **Relationship** | Scatter, **Bubble** | two measures against each other |
| **Detail** | Table, Pivot table, Map | rows, cross-tabulated measures, values by region |

### The pivot table

Dimensions down, others across, one or **several values** in the cells. Each side takes
**several levels** — say region then department down, year then half across: each group carries
its **subtotal** (on its row, or in a “2025 total” column), folds and unfolds with a click on its
chevron, and the corner button folds or unfolds everything. In the settings, the **Data** section
lists the dimensions by level: drag them to reorder the levels or to move them between rows and
columns; each one's menu sorts and filters its values, and the sort applies within each group.
With no dimension across, the table simply groups the rows. Subtotals can be hidden with their
toggle.

With several values, as in Excel, each column splits in two or more: one sub-column per value,
in the order they were picked, up to the totals. Sorting by total follows the first value; the
heat map shades each value on its own scale, between the innermost levels. It takes the
palette's first colour (the theme's, when there is one) or the colour picked under its toggle.
When the header filters leave every value out, the « Tout afficher » (Show all) button removes
them.

### Shares on several levels

A **pie with several dimensions** — say type, reason, sub-reason — becomes rings: the first
level in the center, each next level around it, in shades of its parent slice. Click a slice to
zoom into it; click the center to go back. The **treemap** lays out the same levels as nested
tiles, each as large as its value; click to zoom, and the breadcrumb at the top takes you back.
Three levels at most.

### Calendar

One value per day, laid out on the calendar of the three most recent years: **Points**, a dot that
grows with the value, or **colored squares** with their legend. Weekdays, seasons and gaps show
at a glance. Clicking a day filters the dashboard.

### Time and periods

On a dated line or area, **Continuous time axis** spaces dates by the real time between them: a
missing month leaves a gap instead of being skipped. **Highlighted periods** marks one or more
periods — a promotion, a sale, a strike — with a named band, and on a single line the line
itself takes the period's color.

**Period format** changes how dates read on axes, tooltips and tables: **Full** ("week of Sep
28, 2026"), **Number** ("W40 2026", "09/2026", "Q3 2026") or **Short**, without the year ("W40",
"Sep").

### Races

A **bar race** plays the periods one after another: at each date the bars take their value and
overtake each other, the period is written large in the corner, and a timeline at the bottom
lets you play, pause or jump to a date. A **line race** draws the lines over time, each named at
its tip with its value; **Replay** starts it again.

They need a date (the race moves forward with it), a measure, and competitors: the values of a
second dimension (countries, products) or several measures. Settings: the **Speed** (slow, normal,
fast), how many **Bars shown** (5 to 20), **Accumulate periods** for a race on the running total
rather than each month's value, and **Start the race on open**. A line race also takes the
line's path (straight, smooth, steps), points and values on the marks, like a line chart.

### Bubbles, trends, funnel as columns

- **Bubble**: on two axes — x and y two measures, the size a third, one color per category — or
  **packed**: one bubble per category, as large as its value, showing its share, value or name.
- **Trend**: the figure, its **sparkline** (area, line or bars, green when it goes the right way,
  red otherwise) and its change from the previous period.
- **Picto** of a number or a trend: an icon, an emoji or an image, **large beside the figure** —
  on a tinted tile, in a circle or bare, on the left or the right. Its colour is chosen in the
  same place; otherwise it is the figure's (colour zones included).
- **Progress**: a bar between a **minimum** and a **maximum** (0 and the goal by default), the
  **goal** shown by a marker on the bar, with its label. Its **colour zones**, like a number's or
  a gauge's, colour the bar by its value and show faintly behind it.
- **Card background**: under the colour zones of a number, a progress bar or a gauge, **Also
  colour the card's background** tints the dashboard card with the zone's colour.
- **Funnel as columns**: columns joined by bands showing each step's conversion.
- **Bar fill**: solid, hatched or gradient — for one chart, or for all of them through the
  [theme](/insights/en/fonctionnalites/themes/), along with the bar radius.

## Flows, candlesticks and treemaps

- **Flows (Sankey)**: each dimension is a **step** — up to five, say segment → channel →
  status — and bands join the values of one step to the next, as wide as their value. Hovering a
  value brings out its flows.
- **Candlestick**: a date, then four measures — open, high, low, close. They are recognised by
  their name (*open*, *ouverture*, *high*, *haut*, *low*, *bas*, *close*, *clôture*), otherwise
  taken in that order. A period that went up is green, one that went down red; beyond 60
  periods, a slider at the bottom scrolls through them.
- **Treemap**: rounded tiles, slightly shaded, with their name, value and share of the total in
  the top left corner. With several levels, each group is framed in its colour, its name and
  total in the frame.

## Geographic maps

A **map** places the result's rows on a basemap, in two ways:

- **Shaded areas**: each country, region or department takes a stronger shade the larger its
  measure. The **boundaries** — world countries, French regions, French departments — are guessed
  from the column's values, or chosen in the settings;
- **Points**: one circle per row, larger with the measure, coloured by a category when the result
  has one (2 to 10 values). Points are placed by a **latitude** and a **longitude**, or simply by
  a **city name** or a **postcode**.

Places are recognised without coordinates: "Bretagne", "35", "35 - Ille-et-Vilaine", "FR",
"FRA", "Allemagne", "Germany", "Rennes", "75015", "Paris 15e", "St-Malo"… Pre-2016 French regions
(Alsace, PACA…) map to today's region. For a city sharing its name with a foreign one, a country
column places it. Unrecognised places are flagged on the map, with their list on hover.

**Your own divisions** — regional banks, sales areas, branches — are defined once per space in
**Administration › Customize › Map divisions**, then picked in the "Boundaries" field of any map in the space.
Two ways to draw them: **import a GeoJSON** — a file or pasted text, in WGS 84, naming the
property that gives each zone's name (outlines sharing a name are joined) — or **group
departments** (their outlines are merged, with an instant preview). For zones finer than a
department (towns, sectors, IRIS), use a GeoJSON. **View GeoJSON** shows the division as it is,
to copy or download. The API does the same: `POST /api/v1/map-layers` takes `{ "name", "shape" }`
where `shape` is that GeoJSON (with `name_property` and `code_property` when the properties are
not called `name` and `code`), and `GET /api/v1/map-layers/{id}/geojson` returns it. Data by department, town or postcode falls into its zone by itself and adds up there. A
division grants no rights: it holds only outlines and names, also visible to the share links
that display it.
**Basemap**, chosen per map from thumbnails: **Theme** (the
[theme](/insights/en/fonctionnalites/themes/)'s, otherwise Plain), **Plain** (grey; with a CARTO
key, city and country names can be shown), **Tinted** (in the theme's accent colour),
**OpenStreetMap** (the detailed street map), **Pastel** (the same, softened), **Terrain**
(OpenTopoMap, with contour lines) or **none** (outlines only). All follow light or dark mode. The administrator can enforce their own tile server: see
[`MAP_TILES_URL`](/insights/en/hebergement/variables/#maps).

**Ctrl** + wheel zooms, dragging pans; a click on an area or a point filters the dashboard, as on
a chart.

Outlines come from [Natural Earth](https://www.naturalearthdata.com) (public domain) and
[IGN](https://github.com/gregoiredavid/france-geojson) (Licence Ouverte), French towns from
[geo.api.gouv.fr](https://geo.api.gouv.fr) (Licence Ouverte), world cities from
[GeoNames](https://www.geonames.org) (CC BY 4.0). They ship with the application: no data leaves
to place a location. Overseas departments and regions are not drawn yet.

## Data

The **Data** section of the settings shows the columns the chart draws, each in its **place** —
which depends on the chart type:

| Type | Places |
|---|---|
| Bar, line, area, combo | **Axis**, **Series** |
| Flows (Sankey) | **Step 1** to **Step 5** |
| Candlestick | **Date**; **Open**, **High**, **Low**, **Close** |
| Scatter, bubble | **Horizontal axis**, **Vertical axis**, **Size** |
| Pie | **Slices**, **Ring 2**, **Ring 3**; **Value** |
| Treemap | **Level 1** to **Level 3**; **Value** |

A column moves from one place to another by **drag and drop**, or comes from **Other columns** —
dragged, or with a click that puts it where it most likely belongs: a number among the measures,
anything else among the dimensions.

## Compare to another period

In a chart's settings (questions built with the visual editor), **Compare** adds each measure's
value for:

- **Same period last year**: last year's curve, dashed, beside this year's;
- **Previous period**: the period before, of the same length — a date filter is needed, on the
  question or on the dashboard.

Dates are shifted so that both periods overlap; a table gains a “Last year” column per measure.

## Colors

**Theme** (default): the card takes the palette of its
[theme](/insights/en/fonctionnalites/themes/) and follows its changes — eodia without a theme.
Choosing another palette pins it for that card; going back to **Theme** returns it to the theme.

**Six palettes**, each an ordering of hues: **eodia**, **Vivid**, **Ocean**,
**Earth**, **Soft** and **Gradient** (from light to dark, for ordered categories — 5 at
most). All are **validated in light and dark mode**: two neighboring colors can be told apart,
including by a color-blind person (protanopia, deuteranopia), and each one stays legible on the background.

**Custom** builds your own palette, up to 8 colors in order. It is checked
while you build it, against the same thresholds: neighboring colors confused by a color-blind
person, too close, too pale or too gray. In dark theme, each color is adjusted to stay
legible.

**Color of each item**: each series, slice or bar can take its own color —
from the palette, from the application or any color at all —, and go back to the palette.

**Series order and colour**: when the chart has several series (one per value of a second
dimension, or one per measure), they line up in the result's order, by descending or ascending
total, by label — or by hand, dragging each series to its place. The order applies to stacking
(the first at the bottom), the legend and the tooltip; each series keeps its color when it moves,
and "Other" stays last.

The order of priority: the color chosen for the element, then the value's color in
[Structure](/insights/en/fonctionnalites/sources/#values) ("delivered" in green, "cancelled" in
red, in every chart), then the palette. "Other" stays gray.

## Making a chart speak

| Setting | Effect |
|---|---|
| **Highlight** | the highest, the lowest or the latest value stands out; the others fade |
| **Average line**, **median line** | a reference line, with its value |
| **Goal** | a line at the target value, with its label |
| **Category order** | that of the result, descending, ascending, or **Label**: by name, numbers in order (“5-9” before “10-14”) — for an age pyramid, sizes |
| **Only the top ones** | the N largest categories; the rest in "Other" (which counts neither in the average nor in the highlight) |
| **Extend the trend by** | see [Forecasts](/insights/en/fonctionnalites/previsions/) |

## Shape and labels

- **Stacking**: side by side, stacked or 100%; segments in a stack are separated by a
  thin line, and only the end of the stack is rounded. **Total above stacks**.
- Line **style**: straight, smooth or stepped; **points** depending on their number, always or
  never; **gradient area**.
- **Values on marks**: none, auto — all of them when there are few, otherwise only the extremes
  and the latest — or all, however many.
- Two to four lines are **labeled at the end of their path**.
- **Axes**: linear or logarithmic scale, minimum and maximum, labels horizontal, slanted or
  vertical, axes and grid shown or not.
- **Series and axes**: in a combo chart, each measure is drawn as bars, a line or an area, on
  the left or right axis, each with its own scale and number format (minimum and maximum on the
  right too). A measure of another shape, ten times smaller or larger than the first, moves to
  the right axis by itself. Lines, bars and areas can also place a series on the right.
- **Pie**: donut and its thickness, total in the center, half circle, rose, what each
  slice displays (percentage, value, name…), inside or outside, number of slices before
  "Other".

Choices among four options or fewer are made with one click, on illustrated buttons.

## Clicking a chart

In a dashboard, clicking a bar or a slice filters the dashboard, and **Shift** + click
adds more categories: see [Dashboards](/insights/en/fonctionnalites/tableaux-de-bord/#click-a-chart-to-filter).
In the editor, it offers to filter the question on the value, or to exclude it.

## Zooming

On a chart with axes, **Ctrl** + mouse wheel (or a pinch on a touchpad) zooms along the
categories or dates — on both axes for a scatter —, then dragging moves along. **Reset zoom**, at
the top right, goes back to the whole. The wheel alone still scrolls the page.

## Texts

A chart's **Texts** section: the **font** (one of the themes' fonts, the theme's by default), the
**size** — S, M, L or XL, every text in proportion: axes, labels, legend, totals — and the
**colour** of the texts, for a chart readable from afar or in a brand's colours.

## Right-clicking a table

A right click on a cell opens the table's menu, arranged in groups:

- **View the row**: all its columns, one per line, to read or copy; for a grouped table,
  **View the records** also opens the rows behind that group;
- what the screen offers: filter the dashboard, or the question, on this value;
- **In this table**: show only this value, hide it, clear the search and filters — nothing is
  saved, only the table changes;
- **Copy the value**, **Copy the row** (with its headers, to paste into a spreadsheet);
- **Export** to **CSV** or **Excel** the rows the search and filters keep.

On a card, the table's search sits in the header, between the title and the ⋯ menu.

## Conditional formatting

In a table's settings, **Conditional formatting** colours cells by their value:

- a **rule**: a column, a test (less than, at least, between…; for a text, **equal to**,
  **different from**, **contains**), a colour; it colours the text or **fills the cell**, adds a
  **pictogram** of your choice (an icon, an emoji, an image) before the value, and can colour
  **the whole row**;
- a **colour scale**: red to green (or the reverse, or in blue), from the column's smallest value
  to its largest;
- **bars** in the cells, proportional to the value.

A rule compares the cell with **a value** written down, with **a column** of the same row (actual
against target), or with **a variable** of the question (`{{threshold}}`): on a dashboard, what
counts is the value of the filter tied to that variable — the reader moves the threshold, the
colours follow.

Hovering a column header shows its **description** (entered in Data sources); described columns
are underlined with dots.
