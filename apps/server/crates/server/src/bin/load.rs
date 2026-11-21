//! Générateur de charge du banc d'essai (`bench/bench.mjs`) : multi-thread, keep-alive, pour que
//! le client ne soit pas le goulot quand on mesure le débit des serveurs.
//! `load <METHOD> <URL> <n> <concurrence> [corps|-] [en-tête: valeur]...` → JSON `{p50,p95,rps,errors}` (ms).

use axum::body::Body;
use hyper_util::client::legacy::{connect::HttpConnector, Client};
use hyper_util::rt::TokioExecutor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        eprintln!("usage: load <METHOD> <URL> <n> <concurrence> [corps|-] [en-tête: valeur]...");
        std::process::exit(2);
    }
    let method: axum::http::Method = args[1].parse().expect("méthode");
    let url: axum::http::Uri = args[2].parse().expect("url");
    let n: usize = args[3].parse().expect("n");
    let c: usize = args[4].parse().expect("concurrence");
    let body = args.get(5).filter(|b| b.as_str() != "-").cloned().unwrap_or_default();
    let headers: Vec<(String, String)> = args
        .iter()
        .skip(6)
        .filter_map(|h| h.split_once(':').map(|(k, v)| (k.trim().to_string(), v.trim().to_string())))
        .collect();
    let mut connector = HttpConnector::new();
    connector.set_nodelay(true);
    let client: Client<HttpConnector, Body> = Client::builder(TokioExecutor::new()).build(connector);
    let next = Arc::new(AtomicUsize::new(0));
    let errors = Arc::new(AtomicUsize::new(0));
    let started = Instant::now();
    let workers: Vec<_> = (0..c)
        .map(|_| {
            let (client, next, errors, method, url, body, headers) =
                (client.clone(), next.clone(), errors.clone(), method.clone(), url.clone(), body.clone(), headers.clone());
            tokio::spawn(async move {
                let mut times = Vec::new();
                while next.fetch_add(1, Ordering::Relaxed) < n {
                    let mut req = axum::http::Request::builder().method(method.clone()).uri(url.clone());
                    for (k, v) in &headers {
                        req = req.header(k, v);
                    }
                    let req = req.body(Body::from(body.clone())).unwrap();
                    let t = Instant::now();
                    match client.request(req).await {
                        Ok(res) => {
                            let ok = res.status().as_u16() < 400;
                            let _ = http_body_util::BodyExt::collect(res.into_body()).await;
                            if !ok {
                                errors.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Err(_) => {
                            errors.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                }
                times
            })
        })
        .collect();
    let mut times = Vec::new();
    for w in workers {
        times.extend(w.await.unwrap());
    }
    let total = started.elapsed().as_secs_f64();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| times.get(((p / 100.0) * times.len() as f64) as usize).or(times.last()).copied().unwrap_or(0.0);
    println!(
        "{{\"p50\":{:.2},\"p95\":{:.2},\"rps\":{:.1},\"errors\":{}}}",
        pct(50.0),
        pct(95.0),
        times.len() as f64 / total,
        errors.load(Ordering::Relaxed)
    );
}
