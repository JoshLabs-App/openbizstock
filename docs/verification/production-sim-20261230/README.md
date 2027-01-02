# 生产模块 v1 模拟验收（华枫橱柜厂）— 2026-12-30

真·工厂身份全程首页 AI 对话验收：Stock 侧在全新台子 `.sim-production/`（boss.js 从当前
admin.html 逐字抽 localParse + 生产/日结 runIntent 同款移植，真实 REST API 执行、提议卡
逐张确认），Books 侧在 `~/workspace/openbizbooks-prod-v1/sim-production/`（沿用 books-sim
harness 口径：同一 quick-parse 解析器 + 同一 Rust 内核，全新模拟账 huafeng-factory-sim）。
模拟物全部隔离：Stock 用 `.sim-production/production.db`，Books 用 sim-production/sim.sqlite，
未触碰 `.sim/`、`.sim-factory/` 与 demo 库（经销回归用的是 .sim/sim.db 的只读副本，跑在 /tmp）。

## 结论

主链全通：开通 → 生产档案 → 建品/进货定成本 → BOM → 工单（费用/差异领料/在制品/损耗/完工）
→ 经销销售 → 日结（production 段 + line_cost）→ Books 制造业科目包 → 待确认入账单 →
老板对话确认入账 → 试算平衡。终局对账全部对上（见下表）。
验收逼出 2 个产品 bug，已修复、同句复测通过、单独提交 `853afec`。

## 对话验收清单（老板原话 / 结果）

开通（ob 问答机）：地区「加拿大，我在安大略省密西沙加市」一次成；税「我们这边是 HST，13%」
一次成；经营类型首句「我们是工厂，自己生产橱柜，卖给经销商和厨房公司」被追问一次
（同时命中工厂+经销商，歧义澄清，设计内行为），第二句「主要就是工厂，我们自己生产」落定；
行业/仓库数（2 个）/商品来源/定价/目标均一次成。

| # | 老板原话 | 结果 |
|---|---|---|
| 1 | 我们厂叫华枫橱柜厂，英文名 Maple Cabinets Factory | 一次成（档案店名/英文名） |
| 2 | 我们是生产型，自己生产 | 一次成，business_type=production 落库（见卡点 A1） |
| 3 | 把仓库1改名叫原料仓 / 把仓库2改名叫成品仓 | 一次成 ×2 |
| 4 | 新建供应商 华联板材 / 新建经销商 多伦多厨房汇 | 一次成 ×2 |
| 5 | 新建货品夹板，编码 PLY-18，分类 板材，单位 张，售价 50（封边条/铰链/柜体同式） | 一次成 ×4（名称被云端解析加「货品」前缀，见卡点 A2） |
| 6 | 向华联板材订 100 张夹板，入原料仓 → 确认订单 → 货到了，确认收货入库 | 一次成；单额 $5,000（100×$50 牌价）定夹板成本基准。封边条 500 米/$1,000、铰链 200 个/$300 同式一次成 |
| 7 | 夹板/封边条/铰链还有多少 | 一次成：100 / 500 / 200 |
| 8 | 给柜体建个配方：一只柜体用夹板 0.8 张、封边条 12 米、铰链 2 个 | 一次成，BOM 三行落库（DB 直查 0.8 / 12 / 2） |
| 9 | 开工单，生产柜体 20 个 | 一次成，WO-20261230-1，应领 16 张 / 240 米 / 40 个 |
| 10 | 这单人工记 800 块，电费杂费记 200 | 一次成 |
| 11 | 把这张工单的料领了，夹板实领17张 | 一次成；卡面与回执均明示差异「PLY-18 应领 16、实领 17（多领 1）」，按实领记账 |
| 12 | 在制品压了多少钱 | 一次成：共 $2,390.00（料 $1,390 + 人工 $800 + 杂费 $200） |
| 13 | 这单废了两张夹板 | 一次成，损耗 2 张、成本 $100.00，挂工单 |
| 14 | 工单完工 | 一次成（修复后）：总成本 $2,390.00、单位成本 $119.50 写入 CAB-01 成本基准，成品 20 个入**成品仓** |
| 15 | 柜体还有多少 | 修复前答 0（bug，见 C2）；修复后同句复测答 20 ✓ |
| 16 | 给多伦多厨房汇下单 5 件柜体 → 确认订单 → 给多伦多厨房汇发货 → 确认收货 | 一次成；出仓自动选成品仓；$1,500（5×$300）；发货后须「确认收货」单才 completed 进日结（既有口径） |
| 17 | 生成今天的日结单 | 一次成：DC-20261230，商品 $1,500、共 1 单、production 段齐全、销售行 line_cost_cents=59,750 |
| 18 | 把今天的日结送去记账 | 明确失败并说明原因（未对接 Books 时不静默）：`OpenBizBooks is not connected yet`；本轮按既有本地验证方式以 payload 直达 Books 编排（与上一轮全链实测同一消费路径） |
| B1 | Books：我是做工厂生产的 | 一次成（新内核）：制造业科目包 5 科目落账（原材料 1300 / 库存商品 1400 / 产品销售成本 8320 / 制造费用 8340 / 报损损耗 8916） |
| B2 | Books：期初银行余额 20000 / 期初库存 6300 | 一次成 ×2（期初库存进 1400 库存商品，见观察 B-a） |
| B3 | Books：日结 payload → buildDailyCloseProposal 生成待确认入账单 | 一次成，摘要含完工结转/损耗/成品销售成本三段，借贷自平衡 $4,587.50 |
| B4 | Books：确认入账 | 一次成（parseCommand → resolve_daily_close → pickDailyCloseProposal → resolve_proposal approve），分录 posted |

## 卡点清单

- **A1（A 理解/档案口径）**：开通问答的「工厂」只落 `bizType=工厂`，`obProfile()` 不写
  `business_type`，生产模块不会仅凭开通自动放行；须在首页对话补一句「我们是生产型，
  自己生产」才落 production。本轮按剧本在对话内完成，但开通问答与生产门禁口径不一致，
  建议后续让 obProfile 在 bizType=工厂时同步写 business_type=production。
- **A2（A 理解）**：云端解析把「新建货品夹板」建成了「货品夹板」（封边条、柜体同），
  铰链却没加前缀——同一批建品命名不一致。编码/分类/价格全对，findSku 包含匹配可达，
  不阻塞流程，但货品名带「货品」前缀不干净。
- **B-a（B 功能观察）**：Books「期初库存」一句话只能进「库存商品」科目，无法一句话拆
  原材料/产成品两笔；本账期初 $6,300 全进 1400，日结完工结转贷记 1300 原材料后，
  原材料出现 −$1,490 负余额（分录本身按契约无误，负余额源于期初口径）。真实工厂期初
  需分科目另行录入，或后续给期初库存加拆分口径。
- **B-b（B 功能观察）**：Stock 日结对非线上（对话）销售单不拆 HST 税额（payload notes
  已明示「无配送费与税额拆分，税额以 Mart 线上订单实收税额为准」），故本单 Books 侧
  销售税应缴为 0。属既有日结口径，非生产模块引入；经销商含税开票场景需另行确认口径。
- **C1（C 代码，已修复）**：完工成品落错仓。`default_warehouse_for_sku_inner` 对从未入过库
  的成品 SKU 在各仓 0 库存并列时取第一个仓（原料仓），完工卡却写「入成品仓」——文案与
  落库不符（run1 证据：CAB-01 20 个落在原料仓）。修复：无正库存落位时按管理台同款
  「分类→仓类」口径选仓（成品类优先成品/finished 名仓，其余有分类的优先原料/raw 名仓）。
  同句复测：完工 20 个入成品仓，原料仍在原料仓 ✓。
- **C2（C 代码，已修复）**：对话查库存只取 SKU 的第一行库存。双仓落位正确后，
  「柜体还有多少」答 0（首行是原料仓的 0 行）。修复：admin.html query_stock 改为跨仓
  汇总 on_hand/reserved/committable。同句复测答 20 ✓，售出后答 15 ✓。
- **环境（非产品）**：Books 本地等价树的预置 obb/simrpc 二进制（15:30–15:37 UTC 构建）
  落后于源码（industry_pack.rs 19:49 UTC），旧二进制下制造业科目包种不出来
  （accountsSeeded []）；从源码重编（5m18s，须带 LIBRARY_PATH 指向 sim lib 的
  libsqlite3.so，并把 books-sim 树的验收专用 simrpc.rs 拷入 src/bin——该文件自带
  「仅模拟验收用，不随产品提交」声明）后全通。另：prod 树 simrpc.rs 缺失本身即
  两棵树文件清单差异，记录备查。

修复提交：openbizstock `853afec`（core.rs + admin.html，仅此两处产品改动，未推送）。

## 终局对账（直查数据库，不信界面自报）

### Stock（production.db，movements 净额 + work_orders/sku_costs/scrap_records 表）

| 项 | 期望 | DB 实查 | ✓ |
|---|---|---|---|
| 夹板 PLY-18 | 100 − 实领 17 − 损耗 2 = 81（应领 16 + 差异 +1，另损耗 2） | 原料仓 81 | ✓ |
| 封边条 EDGE-1 | 500 − 240 = 260 | 原料仓 260 | ✓ |
| 铰链 HINGE-2 | 200 − 40 = 160 | 原料仓 160 | ✓ |
| 柜体 CAB-01 | +20 − 售 5 = 15，且在成品仓 | 成品仓 15 | ✓ |
| 在制品 | 工单 completed 后归零 | WIP 接口 $0；WO 状态 completed | ✓ |
| 工单总成本 | 料 139,000 + 人工 80,000 + 费用 20,000 = 239,000¢ | total_cost_cents 239,000 | ✓ |
| 单位成本 | 239,000 / 20 = 11,950¢；×20 = 总成本 | unit_cost_cents 11,950，sku_costs basis=work_order:WO-20261230-1 | ✓ |
| 损耗 | 2 张 × 5,000¢ = 10,000¢ | scrap_records 2000 milli / 10,000¢ / 生产损耗 | ✓ |
| 成本基准（原料） | 最近采购行价 | API 直查：PLY 5,000¢ / EDGE 200¢ / HINGE 150¢，source=purchase | ✓ |
| 日结 production 段 | completed 勾稽 139,000+80,000+20,000=239,000；scrap 10,000 | payload 一致（daily-close-payload.json） | ✓ |
| 销售行成本 | 5 × 11,950 = 59,750¢ | line_cost_cents 59,750 | ✓ |

### Books（sim.sqlite，accounts + transaction_lines 直查）

| 科目 | 变动 | 期末（¢） | 对位 |
|---|---|---|---|
| 1000 银行存款 | 期初 2,000,000 + 日结收款 150,000 | 2,150,000 | ✓ |
| 4000 销售收入 | 贷 150,000 | 150,000 | = Stock 商品额 ✓ |
| 1400 库存商品 | 期初 630,000 + 完工借 239,000 − 出库贷 59,750 | 809,250 | ✓ |
| 1300 原材料 | 贷 完工领料 139,000 + 损耗 10,000 | −149,000 | 金额对位 ✓（负余额成因见 B-a） |
| 9060 工资 | 贷 80,000（契约 §4 贷工资） | −80,000 | ✓ |
| 8340 制造费用 | 贷 20,000 | −20,000 | ✓ |
| 8916 报损损耗 | 借 10,000 | 10,000 | = Stock 损耗成本 ✓ |
| 8320 产品销售成本 | 借 59,750 | 59,750 | = line_cost_cents ✓ |
| 3000 期初权益 | 2,000,000 + 630,000 | 2,630,000 | ✓ |

完工结转分录：借 库存商品 239,000 = 贷 原材料 139,000 + 贷 工资 80,000 + 贷 制造费用
20,000 ✓。三张分录（期初银行/期初库存/日结入账）在 transaction_lines 逐张借贷相等
（630,000 / 2,000,000 / 458,750）；试算平衡借贷双方均为 3,029,000¢，差 0 ✓。

## 经销型回归

- `cargo test --workspace`（openbizstock，含修复后代码）：**55 passed / 0 failed**
  （分套：core 17 / correctness 14 / daily_close 11 / inbound_mart 5 / production 3 /
  lib unittests 5；production_test 含生产全链 + 经销租户拒绝且日结形状不变）。
- 既有超市模拟租户（.sim/sim.db 只读副本，/tmp 起服务）：对话提生产意图被明确拒绝——
  查在制品答「本店是经销型，未开通生产」；给真实货品建配方在提议层被回绝
  「起草没成功：本店是经销型，未开通生产」；其当日日结 payload **无 production 键**，
  形状与改版前一致（distribution-regression-transcript.jsonl）。
- Books 侧旧链路：prod 树 `apps/web/test/daily-close.test.mjs` 13/13 通过；
  `workers/obb-cloud/test/inbound-daily-close.test.mjs` 6/6 通过。

## 证据文件

- `stock-dialogue-transcript.md` — Stock 全程对话（开通 + 全部轮次、解析、提议卡、回执）
- `stock-final-dump.json` — Stock 终局 API 全量转储（库存/工单/日结/成本基准/BOM）
- `daily-close-payload.json` — 送 Books 的日结单原文
- `books-dialogue-transcript.md` — Books harness 转录（行业包/期初/日结/确认全程）
- `distribution-regression-transcript.jsonl` — 经销租户回归转录
- `run1-dump-before-fix.json` — C1 修复前第一轮转储（成品落原料仓的证据）
- 台子本体：openbizstock `.sim-production/`（boss.js/extracted.js/production.db/transcript.jsonl，
  run1/ 为修复前第一轮）；Books 台子在 `~/workspace/openbizbooks-prod-v1/sim-production/`
  （harness.mjs/drive.mjs/sim.sqlite/transcript.md）。验收用服务（8902/8903）已停。
