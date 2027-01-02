//! OpenBizStock single binary.
//!   openbizstock [serve]   REST API + admin UI (PORT, OBS_DB env)
//!   openbizstock mcp       MCP server over stdio (OBS_API_KEY, OBS_DB env)
//!   openbizstock seed      fictional demo data, prints admin API key once
use stock_server::{mcp, seed_into, server};
use stock_app::core::Core;
use stock_store_sqlite::SqliteStore;

fn must<T, E: std::fmt::Debug>(r: Result<T, E>, what: &str) -> T {
    match r {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{what}: {e:?}");
            std::process::exit(1);
        }
    }
}
fn db_path() -> String {
    std::env::var("OBS_DB").unwrap_or_else(|_| "./openbizstock.db".into())
}
fn open_core() -> Core<SqliteStore> {
    Core::new(must(SqliteStore::open(&db_path()), "open database"))
}

#[allow(clippy::unwrap_used)] // demo seed: fail fast on fictional data
fn seed() {
    let core = open_core();
    if let Some(info) = seed_into(&core) {
        println!("{}", serde_json::to_string_pretty(&info).unwrap());
        eprintln!(
            "Demo seeded. Start: OBS_DB={} openbizstock serve",
            db_path()
        );
    }
}

#[tokio::main]
async fn main() {
    let cmd = std::env::args().nth(1).unwrap_or_else(|| "serve".into());
    match cmd.as_str() {
        "seed" => seed(),
        "demo" => {
            // One-command trial: fresh demo database, seed, print the
            // ready-to-open admin link and MCP config, then serve.
            let demo_db =
                std::env::var("OBS_DEMO_DB").unwrap_or_else(|_| "./openbizstock-demo.db".into());
            for suffix in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{demo_db}{suffix}"));
            }
            let core = Core::new(must(SqliteStore::open(&demo_db), "open demo database"));
            let info = seed_into(&core);
            let port: u16 = std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(8787);
            println!("OpenBizStock 演示已启动（虚构演示数据，重置：重新运行 demo）");
            if let Some(info) = &info {
                let key = info["apiKey"].as_str().unwrap_or_default();
                let ai_key = info["aiApiKey"].as_str().unwrap_or_default();
                println!("打开这个链接就能看库存（已带钥匙）: http://localhost:{port}/#key={key}");
                println!("连接你的 Muse：把下面整段复制，发给 Muse，它就连上了，你不用懂原理：");
                println!(
                    "请帮我连接我的 OpenBizStock 库存。连接信息如下，你直接用它连上，连好后告诉我现在库存里有什么:\n{{\"mcpServers\":{{\"openbizstock\":{{\"command\":\"openbizstock\",\"args\":[\"mcp\"],\"env\":{{\"OBS_API_KEY\":\"{ai_key}\",\"OBS_DB\":\"{demo_db}\"}}}}}}}}"
                );
            }
            must(server::serve(core, port).await, "http server");
        }
        "mcp" => {
            let core = open_core();
            let key = must(
                std::env::var("OBS_API_KEY"),
                "OBS_API_KEY env is required for mcp",
            );
            let auth = must(core.authenticate(&key), "invalid OBS_API_KEY");
            must(mcp::serve_stdio(core, auth).await, "mcp server");
        }
        "serve" => {
            let port: u16 = std::env::var("PORT")
                .ok()
                .and_then(|p| p.parse().ok())
                .unwrap_or(8787);
            must(server::serve(open_core(), port).await, "http server");
        }
        other => {
            eprintln!("unknown command: {other}\nusage: openbizstock [serve|mcp|seed|demo]");
            std::process::exit(2);
        }
    }
}
