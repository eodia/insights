//! Runs the `demo_content` job once, out of the worker — for `bench/demo-parity.mts`, against a
//! scratch database (`DATABASE_URL`): `cargo run -p eodia-admin --example demo_content -- payload.json`.

#[tokio::main]
async fn main() {
    let path = std::env::args().nth(1).expect("payload.json");
    let payload: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).expect("payload")).expect("JSON");
    let st = eodia_base::AppState::new(eodia_base::config::load()).expect("état");
    match eodia_admin::demo::demo_content(&st, &payload).await {
        Ok(out) => println!("{out}"),
        Err(e) => {
            eprintln!("{} : {}", e.code, e.message);
            std::process::exit(1);
        }
    }
}
