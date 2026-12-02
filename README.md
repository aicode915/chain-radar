# chain-radar

基于 Rust 与 [`alloy`](https://github.com/alloy-rs/alloy) 构建的轻量级以太坊链上监控与大额转账雷达 CLI 工具。

## 功能特性

- **`balance`**：查询指定地址的 ETH 原生余额与任意 ERC-20 代币余额
- **`scan`**：通过 HTTP JSON-RPC 扫描最近 N 个区块内的大额 `Transfer` 事件
- **`watch`**：通过 WebSocket (`wss://`) 长连接实时订阅链上大额转账事件流
- **Webhook 告警**：支持将命中的大额转账推送到 Discord 等 JSON Webhook

## 快速开始

```bash
# 查看帮助
cargo run -- --help

# 查询地址 ETH 与 USDC 余额
cargo run -- balance 0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045

# 扫描最近 5 个区块中 >= 10,000 USDC 的转账
cargo run -- scan --blocks 5 --min-amount 10000

# 通过 WebSocket 实时监听 >= 50,000 USDC 的转账
cargo run -- watch --min-amount 50000

# 监听并推送到 Webhook
cargo run -- watch --min-amount 50000 --webhook "https://discord.com/api/webhooks/..."
```

## 开发检查

```bash
cargo fmt --check
cargo clippy -- -D warnings
cargo test
```

## 开源协议

MIT
