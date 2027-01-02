# OpenBizStock 架构说明

> 本文件是 OpenBizStock 的架构单一说明源。README 的 Architecture 一节是摘要，以本文件为准。
> 产品定位：独立、开源（AGPL-3.0）的通用 AI 进销存中间层；CabinetX 是第一个行业版客户，行业逻辑只进行业包，通用内核不带行业字段。

## 一、工作区与依赖方向

Rust 工作区，五个 crate，依赖只许向下，`scripts/check-deps.sh` 在 CI 强制守护：

| crate | 职责 | 允许依赖 |
|---|---|---|
| `stock-domain` | 纯领域：强类型（`Money` 整数分、`Qty` 整数千分之一单位，浮点不进账本）、订单状态机枚举、库存三桶、预测统计纯函数（`forecast.rs`） | 无（零外部业务依赖） |
| `stock-app` | 应用内核 `Core`：租户/用户/权限、商品与 SKU、仓库、只追加流水、订单全流程、价格表、提议与确认、收款与欠款、审计、CSV 导入导出；定义 `Store` 存储 trait（按事务） | `stock-domain` |
| `stock-store-sqlite` | `Store` 的 SQLite 实现：单写连接 + `BEGIN IMMEDIATE`、WAL + 外键 + `busy_timeout=5000` + `synchronous=FULL`，读走只读连接池，有界写入队列（超限回可重试错误，不无限排队） | `stock-app`、`stock-domain` |
| `stock-pack-cabinet` | 橱柜行业包（同进程插件）：门型/尺寸校验、设计拆单成 SKU 行、经销商价计算；只产订单草稿，不写流水、不绕确认 | `stock-domain`、`stock-app` |
| `stock-server` | 交付层：Axum REST API、管理台页面（`assets/admin.html`）、MCP（rmcp，stdio）、CLI（`serve` / `mcp` / `seed` / `demo`）；Android 壳内嵌同一二进制 | 全部 |

禁令（CI 与代码审查共同守护）：`stock-domain` 不碰 IO 与框架；行业包不碰存储层；`stock-app` 不依赖 server 与行业包；全仓 `forbid(unsafe)`，clippy 拒绝 `unwrap` / `expect` / `panic` / 通配枚举臂 / 持锁 await（见根 `Cargo.toml` 的 workspace lints）。

## 二、账本内核（不可改的语义）

- **流水只追加**：库存变动只写 movement 记录，冲正用反向记录，禁止改、删历史行；当前库存永远由流水推导。
- **库存三桶**：在库（on_hand）、已被订单留住（reserved）、在途（in_transit）；可承诺量 = 在库 − 已留住 + 在途（口径以 `stock-app` 实现与测试为准）。
- **订单状态机**：`draft → confirmed → shipped / received → completed`，可 `cancelled`；转换在内核穷举匹配，没有任意设置状态的接口。
- **价格快照**：下单时把成交价钉进订单行，后改价目表不影响历史单。
- **提议 + 人工确认**：AI、MCP、导入机器人默认只有「读 + 提议」权限；提议带内容哈希、过期时间、数据版本与幂等键，未确认永不落账；确认只走管理台真人操作，不进 MCP。同一个令牌不能既提议又确认。
- **权限五级**：读 / 提议 / 确认 / 写 / 管理（`Scope` 枚举）。令牌绑定租户 + 用户 + 权限范围，租户永远不从请求参数取。
- **多租户隔离**：一切数据按租户隔离，跨租户访问一律拒绝；官方云初期一租户一个 SQLite 文件。

## 三、接入面

- **REST API** 是真相接口：租户、用户、API 钥匙、往来单位、商品/SKU、仓库与库位、价格表、库存查询/调整/冲正、流水、预警、订单（建单/改行/确认/发货/收货/取消）、提议（列表/新建/批准/驳回）、单位换算、收款、欠款、提醒、审计、规则包、账本联动状态；另有橱柜包路由（可承诺量、经销商价、目录/经销商同步、建单）与 OpenBizMart 入店订单对接面（`/inbound/orders`，店铺凭证鉴权）。
- **MCP**（stdio，rmcp 薄适配，与 REST 共用同一套内核逻辑）恰好六个工具：只读 `search_items`、`get_availability`、`get_order`、`list_proposals`；提议 `propose_order`、`propose_stock_adjustment`。确认不在 MCP 内。
- **管理台**：单页 `admin.html` 随二进制交付，聊天主页为第一入口（AI 助理汇报、提议卡确认），工具页为今天/商品/订单/出入库/更多五格。
- **Android 壳**：内嵌 aarch64 Rust 服务二进制，绑定 127.0.0.1，WebView 载管理台；桌面为同一二进制直接运行。

## 四、配置与规则包（生成式架构的落点）

- **企业配置档案**是租户级结构化事实源（国家/地区、币种、税种、税率与核实标记、语言、业态、仓库数、定价方式等），经 `/api/config-profile` 读写、全程审计、随导出包携带；价目表币种等由档案生成。
- **国家规则包**是可扩展数据（版本、生效日、来源），不是事实源：税率等关键数字必须有官方/权威来源证据才可写死；分省/分档不同的税率一律标「待确认」，不编造。规则包升级走「查最新政策 → 差异提议卡 → 用户确认 → 版本 +1」，历史单据保留其规则版本快照。
- **开通互斥**：租户未完成开通（无配置档案）时，六类业务提议（下单/调库存/新建客户/新建货品/登记收款/同步账本）在内核一律拒绝，管理台、内置 AI、MCP 三条通道同守。
- 真相优先级固定：账本流水 ＞ 国家规则包 ＞ 企业配置档案 ＞ 个人偏好（AI 档案记忆 `ai_memories`，存客户自己的库，随账号导出/导入，不出客户环境）。

## 五、存储与演进门槛

- 当前存储：SQLite 单文件（自托管与官方云初期）。访问层已按 trait 隔离，迁 Postgres 的触发条件：单租户写入排队持续超限、多实例并发写、或官方云租户规模需要集中备份与审计时。
- 备份：`scripts/backup.sh`（VACUUM INTO 一致性备份）/ `scripts/restore.sh`，细则见 `docs/backup-restore.md`。
- 行业包扩展缝（已预留，不预建）：订单行属性 JSON + 包校验、拆单/BOM 引用、单位换算、订单外部引用、变体矩阵、往来单位类型与层级。明确不预留：完整 WMS、MRP、批次/序列号全流程、多币种财务（属 OpenBizBooks 边界）、通用工作流引擎、插件市场。
- 与兄弟软件的边界：OpenBizBooks 管钱账（会计事实），OpenBizStock 管货账（业务事实）；联动走同步提议 + 确认，不双重记账。员工主档由 OpenBizHR 建档，Stock 的岗位/权限只引用同一员工 ID（见 `docs/hr-sync.md`），不在 Stock 另存一份员工数据。

## 六、发布通道

- **app 通道**：GitHub Release 四平台包（Windows / Mac / Android / Linux）+ 应用内更新通道（官网 `version.json`）。
- **site 通道**：官网 `openbizstock.com`（Cloudflare Worker，`site/` 目录）。
- 发布纪律见 `docs/PUBLISH-STANDARD.md`；已上线修复登记见 `docs/release-fix-registry.json`；发后回归见 `docs/POST-DEPLOY-CHECKS.md` 与 `scripts/post-deploy-check.sh`；检查分层见 `docs/check-system.md`。
