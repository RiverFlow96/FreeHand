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
        [arg,path,port] if arg=="web-lab-provider"=>{
            let running=freehand_native::start_lab_provider(std::path::PathBuf::from(path),port.parse()?).await?;
            println!("{}",running.address);
            tokio::signal::ctrl_c().await?;
        }
        [arg,port,idle,total,cancel] if matches!(arg.as_str(),"provider-fixture"|"provider-chat-fixture"|"provider-anthropic-fixture") => {
            let port=port.parse::<u16>()?;
            let idle=idle.parse::<u64>()?;
            let total=total.parse::<u64>()?;
            let cancel=cancel.parse::<u64>()?;
            if idle==0||total==0||idle>60_000||total>120_000{return Err("Invalid fixture deadlines".into());}
            let mut raw=Vec::new();
            io::stdin().take(1_000_001).read_to_end(&mut raw)?;
            if raw.len()>1_000_000{return Err("Fixture request exceeds 1 MB".into());}
            let body=serde_json::from_slice(&raw)?;
            let (tx,rx)=tokio::sync::watch::channel(false);
            let cancel_tx=tx.clone();
            if cancel!=0{
                tokio::spawn(async move{tokio::time::sleep(std::time::Duration::from_millis(cancel)).await;let _=cancel_tx.send(true);});
            }
            let bounds=freehand_native::provider::Bounds{idle:std::time::Duration::from_millis(idle),total:std::time::Duration::from_millis(total)};
            let protocol=match arg.as_str(){"provider-chat-fixture"=>freehand_native::provider::Protocol::Chat,"provider-anthropic-fixture"=>freehand_native::provider::Protocol::Anthropic,_=>freehand_native::provider::Protocol::Responses};
            let outcome=freehand_native::provider::call_protocol_fixture(protocol,port,body,bounds,rx).await;
            drop(tx);
            match outcome{
                Ok(result)=>println!("{result}"),
                Err(err)=>{println!("{}",err.value());return Err(err.into());}
            }
        }
        _ => return Err("Usage: freehand-native --version | inspect-history | web-fixture | web-sessions <snapshot-directory> | web-lab <dedicated-directory> | web-lab-provider <dedicated-directory> <port> | provider-fixture | provider-chat-fixture | provider-anthropic-fixture <port> <idle-ms> <total-ms> <cancel-ms>".into()),
    }
    Ok(())
}
