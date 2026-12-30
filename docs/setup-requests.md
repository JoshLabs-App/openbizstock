# 专门配置申请与定制沉淀

- 申请入口：官网表单 + 软件开通双选，POST https://openbizstock.com/api/setup-request，存 Cloudflare KV（openbizstock-setup-requests），key 形如 req:<时间>:<随机>。
- 查看：Muse 用 Cloudflare 连接器列 KV key 读取；新申请在每日检查时汇总给用户。承诺 1 个工作日内真人回复。
- 隐私：只收类型/行业/仓库/商品来源/价格方式/目标/联系方式；只用于配置，不卖不共享，申请人可要求删除（删 KV key）。
- 定制沉淀：每次专门配置完成后，在本目录新增一条记录（行业、需求、配置产出、是否沉淀为行业包/模板），格式：docs/customizations/<日期>-<行业>.md。不编造客户。
