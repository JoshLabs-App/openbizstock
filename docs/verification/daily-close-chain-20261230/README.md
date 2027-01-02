# 全链实测：Mart → Stock → Books 日结入账（2026-12-30）

三件套最后一段的端到端实测，全程真实代码 + 真实 HTTP，无 mock：

- **Mart 段**：联跑样板出单表（订单 OBM-20261229-E2EMB1，商品 4356 / 配送费 599 / 税 99 / 总计 5054 分）POST 到真实 Stock 服务（`target/debug/openbizstock`，全新临时库、模拟租户「北美华人超市（模拟）」）。
- **Stock 段**：接单 completed 并扣库存（FB-3005 80→78、FB-3002 35→34、FB-3001 20→19）；生成日结单 DC-20261230，三段金额与订单口径一致；经 REST 推送，Books 对接密钥只写不回读。
- **Books 段**：推送目标是真实 obb-cloud worker 代码（`workers/obb-cloud/src/index.js`），由本机桥进程以真实 HTTP 暴露，D1 为仓库测试同款本地替身；对接令牌只存 SHA-256 哈希。云端恰好收到 1 次推送；同一 payload 直打云端返回 `duplicate:true` 不重复建单；Stock 重发只报 duplicate、不再发 HTTP。
- **入账段**：企业主经真实 HTTP 登录云端拉取 pending → `apps/web/src/daily-close.mjs` 编排在 sim 账本临时副本上生成待确认入账单 → 对话「确认入账」经内核 `resolve_proposal` 落账 → 余额对账：银行存款 +5054、销售收入 +4955（商品 4356 + 配送 599 并入销售收入，账本无配送收入科目，提案摘要已注明）、销售税应缴 +99；云端状态回写 accepted；按 close_no 可查到分录。

结果：**12/12 PASS**（见 `chain-run.log`；Books 消费段明细见 `consume-output.md`；日结单 payload 见 `daily-close-payload.json`）。

说明：Books 账本为离线本地真源，消费段用仓库验收同款 harness（web 纯逻辑模块 + Rust 内核 CLI 驱动临时账本副本），未动原 sim.sqlite 与任何真实用户数据；云端 D1 为本地替身，worker 处理代码与线上同一份。驱动脚本留档于执行环境 /tmp/chain（run-chain.sh、books-bridge.mjs、books-consume.mjs），可按同结构复跑。
