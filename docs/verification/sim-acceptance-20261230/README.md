# 兴业超市模拟验收（2026-12-30）

以客户自助实测方式验收 OpenBizStock 首页 AI：模拟伦敦兴业超市
（united-supermarket-sim）从零开通，全部配置只经首页 AI 对话完成，
最后由 OpenBizMart 出单表打通真实业务链。

- 对话全记录：[dialogue-transcript.md](dialogue-transcript.md)（由原始日志渲染）
- 原始日志：[transcript.jsonl](transcript.jsonl)（含每句的本地/云端解析结果，已脱敏）
- 验收台代码：仓库 `.sim/`（本地留置，未入库）：extract.js（从 admin.html
  逐字抽取解析函数）、boss.js（对话驱动与 runIntent 忠实移植）、mart-chain.js

结论摘要：修复 8 处缺口后，老板只靠对话即可完成开通、企业档案、46 个真实
商品（含分类/编码/安全库存）、2 家供应商、员工、进货全流程、Mart 对接开通；
终局 Mart 单 OBM-SIM-20261230-001 使叉烧肉 90→15，跌破对话设定的安全库存
20，对话内即出现「库存偏低」提醒。云端解析提示词已在 site/worker.js 源码
同步升级，待部署后云端亦可独立识别新动作（现由本地确定性解析兜底）。
