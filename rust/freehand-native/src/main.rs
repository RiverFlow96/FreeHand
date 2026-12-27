use std::io::{self, Read};
const MAX: u64 = 64_000_000;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [arg] if arg == "--version" => println!("freehand-native {}", freehand_native::version()),
        [arg] if arg == "inspect-history" => {
            let mut raw = Vec::new();
            io::stdin().take(MAX + 1).read_to_end(&mut raw)?;
            if raw.len() as u64 > MAX {
                return Err("transcript exceeds 64 MB".into());
            }
            let parsed = serde_json::from_slice(&raw)?;
            println!("{}", freehand_native::inspect_history(parsed)?);
        }
        [arg] if arg == "web-fixture" => {
            let running = freehand_native::start_fixture().await?;
            println!("{}", running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,path] if arg=="web-sessions" => {
            let running=freehand_native::start_sessions(std::path::PathBuf::from(path)).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,path] if arg=="web-lab" => {
            let running=freehand_native::start_lab(std::path::PathBuf::from(path)).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        _ => return Err("Usage: freehand-native --version | inspect-history | web-fixture | web-sessions <snapshot-directory> | web-lab <dedicated-directory>".into()),
    }
    Ok(())
}
