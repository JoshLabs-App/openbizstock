# 日结单验证（2026-12-30）

本地演示 `scripts/daily-close-demo.sh` 的输出存档，全程模拟租户 + 本地
mock OpenBizBooks 接收端，无真实数据、无真实密钥。

流程：建模拟租户与 FB 货品 → 保存 Books 对接配置（密钥只写不回读，
脚本断言响应不含密钥）→ 喂入联跑 Mart slip（订单 OBM-20261229-E2EMB1：
商品 4356 / 配送费 599 / 税 99 / 总计 5054 分）→ 生成日结单
DC-20261230 → 推送 mock Books（回执 mock-books-rcpt-0001）→ 重复推送
返回 duplicate 且不再发 HTTP。

结果：7 项检查全部 PASS（见 transcript.log）。

- `daily-close.json` — 日结单完整记录（行状态 + payload）
- `send-result.json` — 推送响应
- `transcript.log` — 演示全过程日志

自动化测试：`crates/stock-server/tests/daily_close_test.rs`（11 个用例：
金额留存、日结三段汇总、线下单口径、草稿幂等重建、修订单增量、推送
成功/duplicate/失败标记、未配置拒绝、提案门禁、金额篡改整单报错、
密钥不外泄）。
