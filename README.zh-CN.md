# OpenBizStock

[English](README.md) · [简体中文](README.zh-CN.md)

## 为 AI 设计的进销存，为机器人接管做好准备

传统系统是为人操作设计的，根本没有 AI。OpenBizStock 从第一天起就为 AI 设计：AI 录单、对账、查货、备货，人只做确认。现在省人员费用从 10% 开始，并为机器人时代做好准备。

**软件全公开，库存全私密。** 代码完全开源，库存账本留在你自己的服务器上。你的 AI 可以查库存、提议建单——但任何一笔账入账之前，都必须由人确认。

> 状态：v0.1 开发中。下文列出的内核功能今天已经能跑；预测备货目前只是骨架与路线图，不是已交付功能。

## 为什么做 OpenBizStock

1. **MCP-first，为 AI 代理而生。** 内置 Model Context Protocol（MCP）服务器，AI 助手（Claude、ChatGPT 或任何 MCP 客户端）可以直接查库存、查订单、看预警、*提议*建单。发给 AI 的 API key 只有「读 + 提议」权限：AI 永远不能自己把账记进去，每一次写意图都先变成提议，由人批准或拒绝。
2. **append-only 库存流水账。** 库存从不原地修改。每一次变化都是一条流水记录——在库、占用、在途三本账分开——纠错用带原因的冲销记录。当前库存、可承诺量都是流水的投影，随时可重建、可审计：流水账回答「货是怎么变的」，审计日志回答「谁批准了什么」。
3. **自托管，数据不出门。** 一个 Rust 单二进制、一个 SQLite 文件——把一个文件拷到你的服务器上就能跑，或者一条 Docker 命令。不需要装任何语言运行时，不需要云账号，数据不离开你的公司。随时可全量导出。

老旧进销存是在给文员设计的软件上外挂一个聊天框。OpenBizStock 反过来：账本、提议确认通道和 MCP 接口本身就是产品，界面只是众多客户端之一。这也正是未来仓库机器人需要的东西——可信的账本、库位、可承诺量答案、入账前确认的协议。今天把账和接口做对，机器人时代不用换系统。（远期愿景：机器人接管物理层后，人员费用节省可达 90%。这是愿景，不是承诺——今天从 10% 开始。）

## v0.1 已实现

- **多租户**——租户、用户、角色、分级 API key（哈希存储、可吊销），跨租户访问一律拒绝。
- **append-only 库存流水账**——在库 / 占用 / 在途三桶、可用量与可承诺量、冲销纠错、完整流水历史。
- **订单流程**——采购、销售、退货、调拨、盘点五类单据，草稿 → 确认 → 部分发货/收货 → 完成 / 取消全流程，带幂等键；价格在确认时钉死为快照，之后改价目表不影响旧单。
- **提议 → 确认**——AI 代理、数据导入、伙伴门户走同一条通道：先提议，人确认，才入账。未确认的提议不产生任何账目。
- **橱柜行业包（演示闭环）**——第一个行业包：目录/经销商同步、配置型订单草稿（门型、尺寸等橱柜字段只进包、不进内核），最终落成一张对着真实库存确认的订单。
- **MCP 服务器**——stdio 六个工具：`search_items`、`get_availability`、`get_order`、`list_proposals`（读）与 `propose_order`、`propose_stock_adjustment`（提议）。确认不进 MCP，只在管理台由人完成。
- **CSV 导入导出**——商品、库存、伙伴可 CSV 进出；支持全量导出（迁移或备份）。
- **预警**——缺货、低库存（补货点）、超储、呆滞料检测。
- **价目表**——按伙伴解析价格，下单时快照到订单行。
- **REST API + 最小管理台**、审计日志、SQLite 存储与备份恢复工具（见 [docs/backup-restore.md](docs/backup-restore.md)）。

尚未交付：需求预测与备货建议目前只是骨架，在路线图 v0.3——统计基线 + 回测报告，只出建议、永不自动采购。我们不会宣称没有测过的准确率。

## 快速开始

OpenBizStock 是一个 Rust 单二进制（Axum HTTP 服务、rusqlite/SQLite 存储、MCP 服务器基于官方 `rmcp` SDK）。REST API、管理台、MCP 服务器、演示数据都是同一个可执行文件的子命令——不需要在旁边再装运行时或依赖目录：

```bash
openbizstock serve   # 默认子命令：REST API + 管理台，:8787
openbizstock mcp     # stdio 方式的 MCP 服务器（需要 OBS_API_KEY）
openbizstock seed    # 虚构演示数据；打印一次管理员 API key
```

### 单二进制下载

到官网 https://openbizstock.com/zh/ 点按钮直接下载，不用进仓库：Windows 版 / Mac 版 / 安卓版 / Linux 服务器版，文件名大白话（OpenBizStock-Windows.zip、OpenBizStock-Mac.zip、OpenBizStock-Android.apk、OpenBizStock-Linux.tar.gz）。解压后：

```bash
chmod +x openbizstock
./openbizstock serve   # 数据库 ./openbizstock.db，http://localhost:8787
```

### Docker

```bash
docker run -d --name openbizstock \
  -p 8787:8787 \
  -v openbizstock-data:/data \
  -e OBS_BOOTSTRAP_TOKEN=change-me \
  ghcr.io/joshlabs-app/openbizstock:latest
```
> GHCR 镜像已由 Release 流水线发布。一条命令试用：`./openbizstock demo` 自动装演示数据并打印管理台链接与 MCP 配置。


或从源码构建（镜像里只有二进制本身）：

```bash
git clone https://github.com/JoshLabs-App/openbizstock.git
cd openbizstock
docker compose up -d --build
```

然后打开 <http://localhost:8787> 进入管理台，或用 `curl http://localhost:8787/health` 检查健康状态。

### 源码构建（Rust）

需要 stable 版 Rust 工具链（<https://rustup.rs>）：

```bash
git clone https://github.com/JoshLabs-App/openbizstock.git
cd openbizstock
cargo run --release            # 等同于 `openbizstock serve`
cargo run --release -- seed    # 演示数据
cargo run --release -- mcp     # stdio 方式的 MCP 服务器
```

环境变量：

| 变量 | 默认值 | 说明 |
|---|---|---|
| `PORT` | `8787` | HTTP 端口 |
| `OBS_DB` | `./openbizstock.db`（Docker 内为 `/data/openbizstock.db`） | SQLite 数据库路径 |
| `OBS_BOOTSTRAP_TOKEN` | — | 已有租户后新建租户所需的请求头（`x-bootstrap-token`）；生产环境请在首次运行前设置 |
| `OBS_API_KEY` | — | MCP 服务器使用的 API key |

### 演示数据

灌入一个虚构的橱柜品牌 + 经销商、期初库存和一张订单，立刻能点起来看：

```bash
OBS_DB=./demo.db ./openbizstock seed    # 打印演示管理员 API key（只显示一次，请保存）
OBS_DB=./demo.db ./openbizstock serve
```

演示中的名称、商品、价格全部虚构。数据库已有租户时 seed 会自动跳过，对新文件运行一次是安全的。删掉 `demo.db` 即可重来。

## 接入你的 AI（MCP）

给 AI 助手创建一个只有 `read` + `propose` 权限的 API key，然后把 OpenBizStock 加进你的 MCP 客户端。以 Claude Desktop 为例（`claude_desktop_config.json`）：

```json
{
  "mcpServers": {
    "openbizstock": {
      "command": "openbizstock",
      "args": ["mcp"],
      "env": {
        "OBS_API_KEY": "obs_your_read_propose_key",
        "OBS_DB": "/absolute/path/to/openbizstock.db"
      }
    }
  }
}
```

（如果二进制不在 `PATH` 里，`command` 写它的绝对路径。）然后就可以问：「哪些 SKU 低于补货点？」「BOX-BASE-30 这周能答应 40 件吗？」「给低库存的物料起草一张采购单」——草稿会进入提议队列，等人确认。同一个服务器适用于任何支持 MCP 的客户端。

## 架构：通用内核 / 行业包 / 接入层

```
[行业前端]   CabinetX（橱柜设计与经销商订货）· 未来的其他行业前端
        │ REST / Webhook / MCP
[行业包]     橱柜包先行：门型、尺寸、目录规则、配置型订单草稿。
             包里的字段永远不进内核。
        │ 带扩展属性的订单草稿、价格计算结果
[领域内核]   租户/用户/角色 · 伙伴 · SKU 与单位 · 仓库
             append-only 库存流水账 · 订单状态机 · 价格快照
             提议 → 确认 · 审计日志 · 预警
        │
[接入层]     REST API（真相接口）· MCP 服务器 · CSV · 管理台
             ——共用同一套业务逻辑，禁止分叉
[存储]       SQLite（单文件），收在一层访问接口后面；将来需要再换 Postgres
```

边界判据：*换一个行业这条规则还成立吗？不成立就不进内核。* 橱柜尺寸、门型、目录规则都在橱柜包里；内核只存最终的订单行、扩展属性和成交价快照。其他行业先进来用通用内核，能跑就用；需要行业深度时再做专属行业包——每个包让内核更被验证，而不是更臃肿。

### 家族关系

- **OpenBizBooks**——管钱的账本（开票、应收应付、现金）。
- **OpenBizStock**——管货的账本（库存、订单、可承诺量）。就是本仓库。
- **CabinetX**——橱柜行业前端（目录、设计、经销商订货），OpenBizStock 的第一个行业客户。

目标：老板在 AI 助手里问一句话——「这个经销商欠多少钱、还有多少货没发、这单能不能答应」——助手跨三套系统回答，所有写操作走提议 + 人工确认。

## 路线图

- **v0.1 — 通用内核**（进行中）：多租户、append-only 流水账、订单流程、提议确认、价目表、预警、CSV、REST + MCP、管理台、Docker 自托管、橱柜包演示闭环。
- **v0.2 — CabinetX 接入**（规划中）：与 CabinetX 同步目录/经销商/订单，库存状态带时间戳回显，设计方案拆单进账本。
- **v0.3 — 预测备货**（规划中，目前仅骨架）：导入历史订货/出货数据，统计预测 + 回测报告，备货建议以提议形式给出——先覆盖标准件，定制件明确标注不可预测。

明确不做：生产排程/MRP、收付款与财务总账（那是 OpenBizBooks 的事）、物流配送、POS 收银。

## 许可证与商标

代码采用 [AGPL-3.0](LICENSE)，与 OpenBizBooks 一致：自托管给自己公司用不受限制；若你把修改版作为网络服务对外提供，必须向用户提供其源代码。

**OpenBizStock 名称与标志是项目商标**，不在 AGPL 授权范围内。欢迎 fork——请为你的 fork 改名，不要以 OpenBizStock 的名义发布。

## 参与贡献

欢迎提 Issue、行业包需求和 Pull Request。先看 [CONTRIBUTING.md](CONTRIBUTING.md)——注意内核边界红线（行业字段不进内核），PR 必须带测试。安全问题报告见 [SECURITY.md](SECURITY.md)。
