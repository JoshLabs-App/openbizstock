# 生产模块 v1 共用契约（Stock ↔ Books）

日期：2026-12-30。同一内核生长，不分叉：企业档案决定经营类型，生产能力只对生产型租户出现。

## 1. 企业档案口径

- `config_profile.business_type`：`distribution`（经销，默认）| `production`（生产）| `mixed`（混合）。
- 生产类提议/意图/菜单只在 `production` 或 `mixed` 时出现；经销租户行为与现状完全一致。

## 2. Stock 生产域

- **配方 BOM**：成品 SKU → 原料行（原料 SKU、单位成品用量，Qty milli）。提议类型 `set_bom`，可建可改。
- **工单 WorkOrder**：编号 `WO-{yyyymmdd}-{n}`；字段：成品 SKU、计划数量、完工数量、状态 draft/open/issued/completed/cancelled、原料仓/成品仓（缺省用 SKU 现有仓位口径）。
  - `create_work_order`：按 BOM 算应领料清单，卡面列明。
  - `issue_work_order`：领料出库——原料 on_hand 扣减，生成带工单引用的 movements；实领可与应领不同（多领/少领如实记录，卡面提示差异）。
  - `set_work_order_costs`：人工/制造费用按老板报的金额挂到工单（v1 不做分摊引擎）。
  - `complete_work_order`：成品按完工数量入成品仓；料成本 = Σ 实领数量 × 原料单位成本；工单总成本 = 料 + 人工 + 制造费用；单位成本 = 总成本 / 完工数量，写入成品 SKU 成本基准。
  - `record_scrap`：生产损耗单列记录（SKU、数量、成本、原因），原料/WIP 扣减。
- **单位成本基准**：原料成本取最近一次采购订单行价，无采购价时用 SKU `cost_cents`（update_sku 可设）；成品成本基准由完工结转写入。表 `sku_costs(sku_id, unit_cost_cents, basis)`。
- **在制品**：open/issued 未完工工单的已领料成本汇总可查（接口 + 对话问答）。
- 所有生产动作走既有提议→确认机制；REST 接口与内核函数一一对应。

## 3. 日结契约扩展（向后兼容）

日结 payload 新增可选 `production`（经销租户不出现）：

```json
"production": {
  "completed": [{"work_order_no":"WO-…","finished_sku_code":"…","qty":20,
    "materials_cost_cents":0,"labor_cents":0,"overhead_cents":0,
    "total_cost_cents":0,"unit_cost_cents":0}],
  "scrap": [{"sku_code":"…","qty":2,"cost_cents":0,"reason":"…"}]
}
```

勾稽：每单 `materials + labor + overhead == total`，不符整单报错（沿用日结既有断言风格）。
销售行新增可选 `line_cost_cents`（成品出库成本 = 数量 × 成品成本基准）；非生产来源行为空/缺省，Books 按现状处理。

## 4. Books 衔接（收到 production 段时生成待确认分录，老板确认才入账）

- 完工结转：借 库存商品（产成品）total_cost；贷 原材料 materials_cost；贷 工资 labor；贷 制造费用 overhead。科目按既有 sub_kind 解析口径，解析不到明确报错不猜。
- 损耗：借 报损损耗/生产损耗；贷 原材料 cost。
- 成品销售成本：销售行带 `line_cost_cents` 时，借 销货成本、贷 库存商品。
- 云端 inbound 校验/存储接受可选 production 段，幂等口径不变。

## 5. 对话意图（老板原话示例，须能命中）

- 「给柜体建个配方：一只柜体用夹板 0.8 张、封边条 12 米、铰链 2 个」
- 「开工单，生产柜体 20 个」/「把这张工单的料领了」/「工单完工，入成品仓」
- 「这单人工记 800 块，电费杂费记 200」/「这单废了两张板」/「在制品压了多少钱」
