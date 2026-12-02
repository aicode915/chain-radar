use alloy::primitives::utils::{format_ether, format_units, parse_units};
use alloy::primitives::{Address, U256};
use alloy::providers::{Provider, ProviderBuilder, WsConnect};
use alloy::rpc::types::{Filter, Log};
use alloy::sol;
use alloy::sol_types::SolEvent;
use clap::{Parser, Subcommand};
use eyre::{Result, WrapErr};
use futures_util::StreamExt;

const DEFAULT_HTTP_RPC: &str = "https://ethereum-rpc.publicnode.com";
const DEFAULT_WS_RPC: &str = "wss://ethereum-rpc.publicnode.com";
const DEFAULT_USDC: &str = "0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48";

sol! {
    #[sol(rpc)]
    interface IERC20 {
        event Transfer(address indexed from, address indexed to, uint256 value);
        function balanceOf(address account) external view returns (uint256);
    }
}

/// 轻量级以太坊链上监控与大额转账雷达 CLI
#[derive(Parser)]
#[command(name = "chain-radar", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// 查询指定地址的 ETH 与 ERC-20 代币余额
    Balance {
        /// 要查询的以太坊地址
        address: Address,
        /// ERC-20 代币合约地址（默认 USDC）
        #[arg(long, default_value = DEFAULT_USDC)]
        token: Address,
        /// 代币小数精度（USDC/USDT 为 6，多数代币为 18）
        #[arg(long, default_value_t = 6)]
        decimals: u8,
        /// HTTP JSON-RPC 节点地址
        #[arg(long, default_value = DEFAULT_HTTP_RPC)]
        rpc: String,
    },
    /// 扫描最近 N 个区块内的大额 ERC-20 转账事件
    Scan {
        /// ERC-20 代币合约地址（默认 USDC）
        #[arg(long, default_value = DEFAULT_USDC)]
        token: Address,
        /// 代币小数精度
        #[arg(long, default_value_t = 6)]
        decimals: u8,
        /// 向前扫描的区块数量
        #[arg(long, default_value_t = 5)]
        blocks: u64,
        /// 过滤的最小转账金额（按代币单位，例如 10000）
        #[arg(long, default_value = "10000")]
        min_amount: String,
        /// HTTP JSON-RPC 节点地址
        #[arg(long, default_value = DEFAULT_HTTP_RPC)]
        rpc: String,
        /// 可选：Webhook 告警地址（支持 Discord 等 JSON {"content": "..."} 格式）
        #[arg(long)]
        webhook: Option<String>,
    },
    /// 通过 WebSocket 长连接实时订阅链上大额 ERC-20 转账
    Watch {
        /// ERC-20 代币合约地址（默认 USDC）
        #[arg(long, default_value = DEFAULT_USDC)]
        token: Address,
        /// 代币小数精度
        #[arg(long, default_value_t = 6)]
        decimals: u8,
        /// 过滤的最小转账金额（按代币单位，例如 10000）
        #[arg(long, default_value = "10000")]
        min_amount: String,
        /// WebSocket RPC 节点地址（wss://）
        #[arg(long, default_value = DEFAULT_WS_RPC)]
        ws_rpc: String,
        /// 可选：Webhook 告警地址（支持 Discord 等 JSON {"content": "..."} 格式）
        #[arg(long)]
        webhook: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let http_client = reqwest::Client::new();

    match cli.command {
        Commands::Balance {
            address,
            token,
            decimals,
            rpc,
        } => run_balance(address, token, decimals, &rpc).await,
        Commands::Scan {
            token,
            decimals,
            blocks,
            min_amount,
            rpc,
            webhook,
        } => {
            let threshold = parse_token_amount(&min_amount, decimals)?;
            run_scan(
                token,
                decimals,
                blocks,
                threshold,
                &rpc,
                webhook.as_deref(),
                &http_client,
            )
            .await
        }
        Commands::Watch {
            token,
            decimals,
            min_amount,
            ws_rpc,
            webhook,
        } => {
            let threshold = parse_token_amount(&min_amount, decimals)?;
            run_watch(
                token,
                decimals,
                threshold,
                &ws_rpc,
                webhook.as_deref(),
                &http_client,
            )
            .await
        }
    }
}

async fn run_balance(address: Address, token: Address, decimals: u8, rpc: &str) -> Result<()> {
    let rpc_url = rpc.parse().wrap_err("无效的 HTTP RPC 地址")?;
    let provider = ProviderBuilder::new().connect_http(rpc_url);

    let latest_block = provider.get_block_number().await?;
    let eth_wei = provider.get_balance(address).await?;

    let contract = IERC20::new(token, &provider);
    let token_raw = contract.balanceOf(address).call().await?;

    println!("当前最新区块: {latest_block}");
    println!("查询地址: {address}");
    println!("  - ETH 余额:   {} ETH", format_ether(eth_wei));
    println!(
        "  - 代币余额 ({token}): {}",
        format_units(token_raw, decimals)?
    );

    Ok(())
}

async fn run_scan(
    token: Address,
    decimals: u8,
    blocks: u64,
    threshold: U256,
    rpc: &str,
    webhook: Option<&str>,
    http_client: &reqwest::Client,
) -> Result<()> {
    let rpc_url = rpc.parse().wrap_err("无效的 HTTP RPC 地址")?;
    let provider = ProviderBuilder::new().connect_http(rpc_url);

    let latest_block = provider.get_block_number().await?;
    let from_block = latest_block.saturating_sub(blocks.saturating_sub(1));
    println!("正在扫描区块 {from_block} ~ {latest_block} 内的 Transfer 事件 (合约: {token})...\n");

    let filter = build_transfer_filter(token)
        .from_block(from_block)
        .to_block(latest_block);
    let logs = provider.get_logs(&filter).await?;
    println!("共拉取到 {} 条转账日志。", logs.len());

    let mut matched = 0usize;
    for log in &logs {
        if handle_transfer_log(log, threshold, decimals, webhook, http_client).await? {
            matched += 1;
        }
    }

    println!(
        "\n扫描完成：共命中 {matched} 笔 >= {} 的大额转账。",
        format_units(threshold, decimals)?
    );
    Ok(())
}

async fn run_watch(
    token: Address,
    decimals: u8,
    threshold: U256,
    ws_rpc: &str,
    webhook: Option<&str>,
    http_client: &reqwest::Client,
) -> Result<()> {
    let ws = WsConnect::new(ws_rpc);
    let provider = ProviderBuilder::new()
        .connect_ws(ws)
        .await
        .wrap_err("WebSocket 节点连接失败")?;

    let filter = build_transfer_filter(token);
    let sub = provider
        .subscribe_logs(&filter)
        .await
        .wrap_err("订阅链上日志失败")?;
    let mut stream = sub.into_stream();

    println!(
        "已连接 WebSocket ({ws_rpc})，正在实时监听合约 {token} >= {} 的转账（按 Ctrl+C 退出）...",
        format_units(threshold, decimals)?
    );

    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                println!("\n收到退出信号，停止监听。");
                break;
            }
            maybe_log = stream.next() => {
                match maybe_log {
                    Some(log) => {
                        handle_transfer_log(&log, threshold, decimals, webhook, http_client).await?;
                    }
                    None => {
                        println!("WebSocket 数据流已关闭。");
                        break;
                    }
                }
            }
        }
    }

    Ok(())
}

/// 将人类可读的代币数量（如 "10000"）转换为链上最小精度整数
fn parse_token_amount(amount: &str, decimals: u8) -> Result<U256> {
    let parsed: U256 = parse_units(amount, decimals)
        .wrap_err_with(|| format!("无法解析金额 '{amount}'（精度 {decimals}）"))?
        .into();
    Ok(parsed)
}

/// 构造针对指定 ERC-20 合约 Transfer 事件的日志过滤器
fn build_transfer_filter(token: Address) -> Filter {
    Filter::new()
        .address(token)
        .event_signature(IERC20::Transfer::SIGNATURE_HASH)
}

/// 解析单条 Transfer 日志，若满足金额阈值则打印并可选推送 Webhook
async fn handle_transfer_log(
    log: &Log,
    threshold: U256,
    decimals: u8,
    webhook: Option<&str>,
    http_client: &reqwest::Client,
) -> Result<bool> {
    let decoded = log.log_decode::<IERC20::Transfer>()?;
    let transfer = decoded.inner.data;

    if transfer.value < threshold {
        return Ok(false);
    }

    let amount_str = format_units(transfer.value, decimals)?;
    let block_num = log.block_number.unwrap_or_default();
    let tx_hash = log
        .transaction_hash
        .map(|h| format!("{h:#x}"))
        .unwrap_or_else(|| "pending".to_string());

    let alert = format!(
        "[区块 {block_num}] {} -> {} | 金额: {} | Tx: {tx_hash}",
        transfer.from, transfer.to, amount_str
    );
    println!("{alert}");

    if let Some(url) = webhook {
        send_webhook(http_client, url, &alert).await;
    }

    Ok(true)
}

async fn send_webhook(client: &reqwest::Client, url: &str, message: &str) {
    let payload = std::collections::HashMap::from([("content", message)]);
    if let Err(err) = client.post(url).json(&payload).send().await {
        eprintln!("Webhook 推送失败: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloy::primitives::address;

    #[test]
    fn test_parse_token_amount_usdc() {
        let amount = parse_token_amount("10000", 6).expect("valid amount");
        assert_eq!(amount, U256::from(10_000_000_000u64));
    }

    #[test]
    fn test_parse_token_amount_decimal() {
        let amount = parse_token_amount("1.5", 6).expect("valid decimal amount");
        assert_eq!(amount, U256::from(1_500_000u64));
    }

    #[test]
    fn test_build_transfer_filter_sets_address_and_topic0() {
        let usdc = address!("A0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48");
        let filter = build_transfer_filter(usdc);
        assert!(filter.address.matches(&usdc));
        assert!(
            filter.topics[0].matches(&IERC20::Transfer::SIGNATURE_HASH),
            "Topic0 must match ERC-20 Transfer signature"
        );
    }
}
