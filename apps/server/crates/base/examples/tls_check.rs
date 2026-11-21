#[tokio::main]
async fn main() {
    let client = reqwest::Client::builder().build().expect("client");
    for url in ["https://api.anthropic.com/v1/models", "https://crates.io/api/v1/crates/serde", "https://api.openai.com/v1/models"] {
        match client.get(url).header("user-agent", "eodia-tls-check").send().await {
            Ok(r) => println!("OK  {url} -> HTTP {}", r.status()),
            Err(e) => println!("ERR {url} -> {e:?}"),
        }
    }
}
