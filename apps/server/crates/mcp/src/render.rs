//! `apps/mcp/src/render.ts` : l'image d'un graphique, pour les clients MCP sans MCP Apps.
//!
//! Le même code que Node : `view/render.ts` (ECharts et la construction des graphiques du web),
//! empaqueté dans `assets/render.js` (`tools/mcp-assets`), exécuté par QuickJS sur un fil dédié ;
//! puis le SVG en PNG par resvg 0.35 — la version de `@resvg/resvg-js` 2.6.2 — avec la police
//! Geist, à l'échelle 2, comme `new Resvg(svg, { fitTo: { mode: 'zoom', value: 2 } })`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{mpsc, Mutex, OnceLock};

use chrono::{Offset, TimeZone};
use resvg::usvg::{self, TreeParsing, TreeTextToPath};
use rquickjs::{CatchResultExt, Context, Function, Persistent, Runtime};
use serde_json::Value;

const RENDER_JS: &str = include_str!("../assets/render.js");
const FONT_BYTES: &[u8] = include_bytes!("../assets/Geist-Regular.ttf");
/// `FONT` of `view/render.ts`.
const FONT: &str = "Geist";

type Reply = tokio::sync::oneshot::Sender<Result<Option<String>, String>>;

/// The QuickJS thread: built on first use, then kept (ECharts takes a while to load).
fn engine() -> &'static Mutex<mpsc::Sender<(String, Reply)>> {
    static ENGINE: OnceLock<Mutex<mpsc::Sender<(String, Reply)>>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(String, Reply)>();
        std::thread::Builder::new()
            .name("eodia-mcp-render".into())
            .stack_size(64 << 20)
            .spawn(move || {
                let engine = Engine::new();
                for (input, reply) in rx {
                    let out = match &engine {
                        Ok(e) => e.render(&input),
                        Err(msg) => Err(msg.clone()),
                    };
                    let _ = reply.send(out);
                }
            })
            .expect("fil de rendu");
        Mutex::new(tx)
    })
}

struct Engine {
    _rt: Runtime,
    ctx: Context,
    render: Persistent<Function<'static>>,
}

impl Engine {
    fn new() -> Result<Self, String> {
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        rt.set_max_stack_size(48 << 20);
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        let zone = iana_time_zone::get_timezone().ok().filter(|z| chrono_tz::Tz::from_str(z).is_ok());
        let render = ctx.with(|ctx| -> Result<_, String> {
            let g = ctx.globals();
            let fail = |e: rquickjs::CaughtError<'_>| e.to_string();
            let zone_for_offset = zone.clone();
            g.set("__eodiaTzOffset", Function::new(ctx.clone(), move |ms: f64| tz_offset(zone_for_offset.as_deref(), ms)))
                .catch(&ctx)
                .map_err(fail)?;
            g.set(
                "__eodiaCollate",
                Function::new(ctx.clone(), |a: String, b: String, numeric: bool, sensitivity: String| collate(&a, &b, numeric, &sensitivity)),
            )
            .catch(&ctx)
            .map_err(fail)?;
            ctx.eval::<(), _>(RENDER_JS).catch(&ctx).map_err(fail)?;
            if let Some(z) = &zone {
                let set = format!("Intl.DateTimeFormat.__setDefaultTimeZone({})", serde_json::to_string(z).unwrap_or_default());
                ctx.eval::<(), _>(set).catch(&ctx).map_err(fail)?;
            }
            let f: Function = ctx
                .eval("(s)=>{const r=EodiaRender.renderSvg(JSON.parse(s));return r==null?null:String(r)}")
                .catch(&ctx)
                .map_err(fail)?;
            Ok(Persistent::save(&ctx, f))
        })?;
        Ok(Self { _rt: rt, ctx, render })
    }

    fn render(&self, input: &str) -> Result<Option<String>, String> {
        self.ctx.with(|ctx| {
            let f = self.render.clone().restore(&ctx).map_err(|e| e.to_string())?;
            f.call::<_, Option<String>>((input,)).catch(&ctx).map_err(|e| match e {
                rquickjs::CaughtError::Exception(x) => x.message().unwrap_or_default(),
                other => other.to_string(),
            })
        })
    }
}

/// `getTimezoneOffset` at `ms` (UTC milliseconds), in the server's time zone, as V8 reads it.
fn tz_offset(zone: Option<&str>, ms: f64) -> f64 {
    if !ms.is_finite() {
        return 0.0;
    }
    let Some(at) = chrono::DateTime::from_timestamp_millis(ms.floor() as i64) else { return 0.0 };
    let seconds = match zone.and_then(|z| chrono_tz::Tz::from_str(z).ok()) {
        Some(tz) => tz.offset_from_utc_datetime(&at.naive_utc()).fix().local_minus_utc(),
        None => chrono::Local.offset_from_utc_datetime(&at.naive_utc()).local_minus_utc(),
    };
    -(seconds as f64) / 60.0
}

/// `Intl.Collator('fr', { numeric, sensitivity }).compare(a, b)`, by ICU4X as V8 by ICU.
fn collate(a: &str, b: &str, numeric: bool, sensitivity: &str) -> i32 {
    use icu_collator::options::{CaseLevel, CollatorOptions, Strength};
    use icu_collator::preferences::CollationNumericOrdering;
    use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
    thread_local! {
        static CACHE: RefCell<HashMap<(bool, String), Option<CollatorBorrowed<'static>>>> = RefCell::new(HashMap::new());
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let collator = cache.entry((numeric, sensitivity.to_string())).or_insert_with(|| {
            let locale: icu_locale_core::Locale = "fr".parse().ok()?;
            let mut prefs = CollatorPreferences::from(&locale);
            if numeric {
                prefs.numeric_ordering = Some(CollationNumericOrdering::True);
            }
            let mut options = CollatorOptions::default();
            let (strength, case) = match sensitivity {
                "base" => (Strength::Primary, false),
                "accent" => (Strength::Secondary, false),
                "case" => (Strength::Primary, true),
                _ => (Strength::Tertiary, false),
            };
            options.strength = Some(strength);
            if case {
                options.case_level = Some(CaseLevel::On);
            }
            Collator::try_new(prefs, options).ok()
        });
        match collator {
            Some(c) => c.compare(a, b) as i32,
            None => a.cmp(b) as i32,
        }
    })
}

/// `renderSvg(input)` of `view/render.ts`: the chart's SVG, or `None` when it is not drawn (a
/// table, a value…).
pub async fn chart_svg(input: &Value) -> Result<Option<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    engine().lock().map_err(|e| e.to_string())?.send((input.to_string(), tx)).map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())?
}

/// The SVG as a PNG, as `@resvg/resvg-js` draws it.
pub fn svg_to_png(svg: &str) -> Result<Vec<u8>, String> {
    let mut db = usvg::fontdb::Database::new();
    db.load_font_data(FONT_BYTES.to_vec());
    db.set_serif_family("Times New Roman");
    db.set_sans_serif_family(FONT);
    db.set_cursive_family("Comic Sans MS");
    db.set_fantasy_family("Impact");
    db.set_monospace_family("Courier New");
    let options = usvg::Options { font_family: FONT.into(), ..usvg::Options::default() };
    let mut tree = usvg::Tree::from_data(svg.as_bytes(), &options).map_err(|e| e.to_string())?;
    tree.convert_text(&db);
    let size = tree.size.to_int_size();
    let scaled = size.scale_by(2.0).ok_or("taille d'image invalide")?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(scaled.width(), scaled.height()).ok_or("taille d'image invalide")?;
    let transform = resvg::tiny_skia::Transform::from_scale(
        scaled.width() as f32 / size.width() as f32,
        scaled.height() as f32 / size.height() as f32,
    );
    resvg::Tree::from_usvg(&tree).render(transform, &mut pixmap.as_mut());
    pixmap.encode_png().map_err(|e| e.to_string())
}

/// `chartPng(input)`: the chart as a PNG, or `None` when it is not drawn or cannot be.
pub async fn chart_png(input: &Value) -> Option<Vec<u8>> {
    let out = match chart_svg(input).await {
        Ok(Some(svg)) => tokio::task::spawn_blocking(move || svg_to_png(&svg).map(Some)).await.unwrap_or_else(|e| Err(e.to_string())),
        other => other.map(|_| None),
    };
    out.unwrap_or_else(|msg| {
        eprintln!("[eodia-mcp] image du graphique impossible : {msg}");
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collation_as_v8() {
        assert_eq!(collate("é", "e", false, "base"), 0);
        assert_eq!(collate("é", "e", false, "accent"), 1);
        assert_eq!(collate("a10", "a9", true, "variant"), 1);
        assert_eq!(collate("a10", "a9", false, "variant"), -1);
        assert_eq!(collate("A", "a", false, "case"), 1);
    }

    #[tokio::test]
    async fn draws_a_bar_chart() {
        let input = serde_json::json!({
            "title": "Ventes par région",
            "visualization": { "type": "bar" },
            "result": {
                "columns": [{ "name": "region", "label": "Région", "type": "string" }, { "name": "n", "label": "Total", "type": "number" }],
                "rows": [["Île-de-France", 12], ["Occitanie", 7]]
            }
        });
        let svg = chart_svg(&input).await.expect("rendu").expect("un graphique");
        assert!(svg.starts_with("<svg"), "{svg}");
        assert!(svg.contains("Île-de-France"));
        let png = svg_to_png(&svg).expect("png");
        assert_eq!(&png[1..4], b"PNG");
        let table = serde_json::json!({ "title": "t", "visualization": { "type": "table" }, "result": { "columns": [], "rows": [] } });
        assert_eq!(chart_svg(&table).await.expect("rendu"), None);
    }
}
