## 开通问答（obParse/obQueue 原样驱动）
- 问[region] 老板：加拿大，我在安大略省密西沙加市 → {"value": "加拿大"}
- 问[tax] 老板：我们这边是 HST，13% → {"value": "HST 13%", "taxName": "HST", "taxRate": 13}
- 问[bizType] 老板：我们是工厂，自己生产橱柜，卖给经销商和厨房公司 → {"clarify": "听起来您既是工厂、又是经销商。开通先按主要的一种配置，请告诉我主要的是哪一种？"}
- 问[bizType] 老板：主要就是工厂，我们自己生产 → {"value": "工厂"}
- 问[industry] 老板：我们是做橱柜的 → {"value": "橱柜"}
- 问[warehouses] 老板：两个仓，一个放原料，一个放成品 → {"value": "2 个", "count": 2}
- 问[goods] 老板：商品我自己手动建，原料和成品都要建 → {"value": "手动建几个"}
- 问[pricing] 老板：经销商按倍率价，不同经销商折扣不一样 → {"value": "经销商倍率"}
- 问[goal] 老板：最怕原料断货停工，库存数要准，原料快没了要提前提醒我补货 → {"value": "备货不积压"}
- 结果：{"tenantName": "橱柜工厂", "warehouses": 2, "profilePosted": true}

### 老板：我们厂叫华枫橱柜厂，英文名 Maple Cabinets Factory
- 本地解析：{"action": "update_profile", "patch": {"storeName": "华枫橱柜厂", "storeNameEn": "Maple Cabinets Factory"}}
- AI：已更新企业档案：店名 = 华枫橱柜厂；英文店名 = Maple Cabinets Factory。

### 老板：我们是生产型，自己生产
- 本地解析：{"action": "update_profile", "patch": {"business_type": "production"}}
- AI：已更新企业档案：经营类型 = production。

### 老板：把仓库1改名叫原料仓
- 本地解析：{"action": "rename_warehouse", "ref": "仓库1", "name": "原料仓"}
- 提议卡[update_warehouse]：把仓库「仓库1」改名为「原料仓」 → 已确认生效
- AI：已生效。

### 老板：把仓库2改名叫成品仓
- 本地解析：{"action": "rename_warehouse", "ref": "仓库2", "name": "成品仓"}
- 提议卡[update_warehouse]：把仓库「仓库2」改名为「成品仓」 → 已确认生效
- AI：已生效。

### 老板：新建供应商 华联板材
- 本地解析：{"action": "create_partner", "role": "supplier", "name": "华联板材"}
- 云端解析：{"action": "create_partner", "name": "华联板材", "role": "supplier", "phone": null, "email": null}
- 提议卡[create_partner]：新建供应商「华联板材」 → 已确认生效
- AI：已生效。

### 老板：新建经销商 多伦多厨房汇
- 本地解析：{"action": "create_partner", "role": "dealer", "name": "多伦多厨房汇"}
- 云端解析：{"action": "create_partner", "name": "多伦多厨房汇", "role": "dealer", "phone": null, "email": null}
- 提议卡[create_partner]：新建经销商「多伦多厨房汇」 → 已确认生效
- AI：已生效。

### 老板：新建货品夹板，编码 PLY-18，分类 板材，单位 张，售价 50
- 本地解析：{"action": "create_item", "name": "夹板", "code": "PLY-18", "category": "板材", "reorderPoint": null, "unit": "张", "price": 50, "openingQty": null}
- 云端解析：{"action": "create_item", "name": "货品夹板", "code": "PLY-18", "price": 50, "openingQty": null}
- 提议卡[create_item]：新建货品「货品夹板」，售价 $50.00 → 已确认生效
- AI：已生效。

### 老板：新建货品封边条，编码 EDGE-1，分类 封边，单位 米，售价 2
- 本地解析：{"action": "create_item", "name": "封边条", "code": "EDGE-1", "category": "封边", "reorderPoint": null, "unit": "米", "price": 2, "openingQty": null}
- 云端解析：{"action": "create_item", "name": "货品封边条", "code": "EDGE-1", "price": 2, "openingQty": null}
- 提议卡[create_item]：新建货品「货品封边条」，售价 $2.00 → 已确认生效
- AI：已生效。

### 老板：新建货品铰链，编码 HINGE-2，分类 五金，单位 个，售价 1.5
- 本地解析：{"action": "create_item", "name": "铰链", "code": "HINGE-2", "category": "五金", "reorderPoint": null, "unit": "个", "price": 1.5, "openingQty": null}
- 云端解析：{"action": "create_item", "name": "铰链", "code": "HINGE-2", "price": 1.5, "openingQty": null}
- 提议卡[create_item]：新建货品「铰链」，售价 $1.50 → 已确认生效
- AI：已生效。

### 老板：新建货品柜体，编码 CAB-01，分类 成品柜体，单位 个，售价 300
- 本地解析：{"action": "create_item", "name": "柜体", "code": "CAB-01", "category": "成品柜体", "reorderPoint": null, "unit": "个", "price": 300, "openingQty": null}
- 云端解析：{"action": "create_item", "name": "货品柜体", "code": "CAB-01", "price": 300, "openingQty": null}
- 提议卡[create_item]：新建货品「货品柜体」，售价 $300.00 → 已确认生效
- AI：已生效。

### 老板：向华联板材订 100 张夹板，入原料仓
- 本地解析：{"action": "create_purchase", "partner": "华联板材", "qty": 100, "item": "夹板", "lines": [{"qty": 100, "item": "夹板"}], "unparsed": [], "warehouse": "原料仓"}
- 提议卡[create_order]：新建进货单：华联板材，货品夹板 × 100（共 1 行，草稿，确认订单后留住库存）（入「原料仓」） → 已确认生效
- AI：已生效。

### 老板：确认订单
- 本地解析：{"action": "confirm_order"}
- 提议卡[confirm_order]：确认订单：华联板材 0e8b419d，共 0 行，应付/应收 $5,000.00 → 已确认生效
- AI：已生效。

### 老板：货到了，确认收货入库
- 本地解析：{"action": "receive_order"}
- 提议卡[receive_order]：确认收货入库：华联板材 0e8b419d，共 0 行，应付/应收 $5,000.00 → 已确认生效
- AI：已生效。

### 老板：向华联板材订 500 米封边条，入原料仓
- 本地解析：{"action": "create_purchase", "partner": "华联板材", "qty": 500, "item": "封边条", "lines": [{"qty": 500, "item": "封边条"}], "unparsed": [], "warehouse": "原料仓"}
- 提议卡[create_order]：新建进货单：华联板材，货品封边条 × 500（共 1 行，草稿，确认订单后留住库存）（入「原料仓」） → 已确认生效
- AI：已生效。

### 老板：确认订单
- 本地解析：{"action": "confirm_order"}
- 提议卡[confirm_order]：确认订单：华联板材 d3f6d3a2，共 0 行，应付/应收 $1,000.00 → 已确认生效
- AI：已生效。

### 老板：货到了，确认收货入库
- 本地解析：{"action": "receive_order"}
- 提议卡[receive_order]：确认收货入库：华联板材 d3f6d3a2，共 0 行，应付/应收 $1,000.00 → 已确认生效
- AI：已生效。

### 老板：向华联板材订 200 个铰链，入原料仓
- 本地解析：{"action": "create_purchase", "partner": "华联板材", "qty": 200, "item": "铰链", "lines": [{"qty": 200, "item": "铰链"}], "unparsed": [], "warehouse": "原料仓"}
- 提议卡[create_order]：新建进货单：华联板材，铰链 × 200（共 1 行，草稿，确认订单后留住库存）（入「原料仓」） → 已确认生效
- AI：已生效。

### 老板：确认订单
- 本地解析：{"action": "confirm_order"}
- 提议卡[confirm_order]：确认订单：华联板材 ddbd9690，共 0 行，应付/应收 $300.00 → 已确认生效
- AI：已生效。

### 老板：货到了，确认收货入库
- 本地解析：{"action": "receive_order"}
- 提议卡[receive_order]：确认收货入库：华联板材 ddbd9690，共 0 行，应付/应收 $300.00 → 已确认生效
- AI：已生效。

### 老板：夹板还有多少
- 本地解析：{"action": "query_stock", "item": "夹板还有多少"}
- 云端解析：{"action": "query_stock", "item": "PLY-18"}
- AI：货品夹板（PLY-18）：在库 100，已被订单预留 0，可承诺 100。

### 老板：封边条还有多少
- 本地解析：{"action": "query_stock", "item": "封边条还有多少"}
- 云端解析：{"action": "query_stock", "item": "EDGE-1"}
- AI：货品封边条（EDGE-1）：在库 500，已被订单预留 0，可承诺 500。

### 老板：铰链还有多少
- 本地解析：{"action": "query_stock", "item": "铰链还有多少"}
- 云端解析：{"action": "query_stock", "item": "HINGE-2"}
- AI：铰链（HINGE-2）：在库 200，已被订单预留 0，可承诺 200。

### 老板：给柜体建个配方：一只柜体用夹板 0.8 张、封边条 12 米、铰链 2 个
- 本地解析：{"action": "set_bom", "finished": "柜体", "lines": [{"item": "夹板", "qty": 0.8}, {"item": "封边条", "qty": 12}, {"item": "铰链", "qty": 2}], "unparsed": []}
- 提议卡[set_bom]：给「货品柜体」建配方（每做 1 个用）：
· 货品夹板 0.8 张
· 货品封边条 12 米
· 铰链 2 个 → 已确认生效
- AI：已生效。

### 老板：开工单，生产柜体 20 个
- 本地解析：{"action": "create_work_order", "item": "柜体", "qty": 20, "workOrderNo": ""}
- 提议卡[create_work_order]：开工单：生产「货品柜体」 20 个
按配方应领：
· EDGE-1 240 米
· HINGE-2 40 个
· PLY-18 16 张 → 已确认生效
- AI：工单已开：WO-20261230-1。领料时说「把这张工单的料领了」即可。

### 老板：这单人工记 800 块，电费杂费记 200
- 本地解析：{"action": "set_work_order_costs", "workOrderNo": "", "labor": 800, "overhead": 200}
- 提议卡[set_work_order_costs]：工单 WO-20261230-1 记费用：人工 $800.00，电费杂费 $200.00 → 已确认生效
- AI：已生效。

### 老板：把这张工单的料领了，夹板实领17张
- 本地解析：{"action": "issue_work_order", "workOrderNo": "", "lines": [{"item": "夹板", "qty": 17}]}
- 提议卡[issue_work_order]：工单 WO-20261230-1 领料出库：
· EDGE-1 应领 240，实领 240
· HINGE-2 应领 40，实领 40
· PLY-18 应领 16，实领 17（多领 1） → 已确认生效
- AI：已领料。注意：实领与应领有差异 — PLY-18 应领 16、实领 17。已按实领数记账。

### 老板：在制品压了多少钱
- 本地解析：{"action": "query_wip"}
- AI：在制品共压了 $2,390.00：
· WO-20261230-1（CAB-01，计划 20）：已领料 $1,390.00，人工 $800.00，杂费 $200.00

### 老板：这单废了两张夹板
- 本地解析：{"action": "record_scrap", "item": "夹板", "qty": 2, "reason": "生产损耗", "workOrderNo": ""}
- 提议卡[record_scrap]：记生产损耗：「货品夹板」 2 张（工单 WO-20261230-1），原因：生产损耗 → 已确认生效
- AI：已生效。

### 老板：工单完工
- 本地解析：{"action": "complete_work_order", "workOrderNo": "", "qty": null}
- 提议卡[complete_work_order]：工单 WO-20261230-1 完工，成品 20 个入成品仓。
成本构成：料 $1,390.00 + 人工 $800.00 + 杂费 $200.00 = $2,390.00，单位成本约 $119.50（完工后写入成品的成本基准） → 已确认生效
- AI：已完工入库。工单总成本 $2,390.00，单位成本 $119.50，已写入「CAB-01」的成本基准。

### 老板：柜体还有多少
- 本地解析：{"action": "query_stock", "item": "柜体还有多少"}
- 云端解析：{"action": "query_stock", "item": "货品柜体"}
- AI：货品柜体（CAB-01）：在库 0，已被订单预留 0，可承诺 0。

### 老板：在制品压了多少钱
- 本地解析：{"action": "query_wip"}
- AI：现在没有未完工的工单，在制品没有占用资金。

### 老板：柜体还有多少
- 本地解析：{"action": "query_stock", "item": "柜体还有多少"}
- 云端解析：{"action": "query_stock", "item": "货品柜体"}
- AI：货品柜体（CAB-01）：在库 20，已被订单预留 0，可承诺 20。

### 老板：给多伦多厨房汇下单 5 件柜体
- 本地解析：{"action": "create_order", "partner": "多伦多厨房汇", "qty": 5, "item": "柜体", "lines": [{"qty": 5, "item": "柜体"}], "unparsed": []}
- 提议卡[create_order]：新建订单：多伦多厨房汇，货品柜体 × 5（共 1 行，草稿，确认订单后留住库存）（按分类从「成品仓」出） → 已确认生效
- AI：已生效。

### 老板：确认订单
- 本地解析：{"action": "confirm_order"}
- 提议卡[confirm_order]：确认订单：多伦多厨房汇 c89f04eb，共 0 行，应付/应收 $1,500.00 → 已确认生效
- AI：已生效。

### 老板：给多伦多厨房汇发货
- 本地解析：{"action": "ship_order", "partner": "多伦多厨房汇"}
- 提议卡[ship_order]：发货出库：多伦多厨房汇 c89f04eb，应收 $1,500.00 → 已确认生效
- AI：已生效。

### 老板：确认收货
- 本地解析：{"action": "receive_order"}
- 提议卡[receive_order]：确认收货入库：多伦多厨房汇 c89f04eb，共 0 行，应付/应收 $1,500.00 → 已确认生效
- AI：已生效。

### 老板：柜体还有多少
- 本地解析：{"action": "query_stock", "item": "柜体还有多少"}
- 云端解析：{"action": "query_stock", "item": "货品柜体"}
- AI：货品柜体（CAB-01）：在库 15，已被订单预留 0，可承诺 15。

### 老板：生成今天的日结单
- 本地解析：{"action": "daily_close_build", "day": "today"}
- AI：日结单 DC-20261230（2026-12-30）：
· 商品 $1,500.00，配送费 $0.00，税额 $0.00，合计 $1,500.00
· 共 1 单（线上 0 单，其它 1 单）
· 租户未配置时区，按 UTC 口径汇总当日已完成销售订单。
· 其中 1 单为非线上订单，无配送费与税额拆分，税额以 Mart 线上订单实收税额为准。
确认无误后，说「把今天的日结送去记账」即可推送到 OpenBizBooks。

### 老板：把今天的日结送去记账
- 本地解析：{"action": "daily_close_send", "day": "today"}
- 提议卡[send_daily_close]：把日结单送去 OpenBizBooks 记账：
日结单 DC-20261230（2026-12-30）：
· 商品 $1,500.00，配送费 $0.00，税额 $0.00，合计 $1,500.00
· 共 1 单（线上 0 单，其它 1 单）
· 租户未配置时区，按 UTC 口径汇总当日已完成销售订单。
· 其中 1 单为非线上订单，无配送费与税额拆分，税额以 Mart 线上订单实收税额为准。 → 未确认
- AI：没生效：OpenBizBooks is not connected yet: save its endpoint and key first