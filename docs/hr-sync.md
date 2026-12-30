# OpenBizHR 员工同步（Books → Stock）

## 同步方向与主档关系

同步是**单向**的：OpenBizBooks → OpenBizStock，永不反向回写。

- **员工主档在 OpenBizBooks 的人事版块 OpenBizHR**：姓名、岗位、
  联系方式、在职状态等以 Books 为唯一真源，员工只维护一份。
- **Stock 的 `users` 只是系统登录账号**：由 Books 的导出同步生成，
  不是另一份员工主档。不要在 Stock 里另行维护员工资料；员工信息变更
  （改名、调岗、离职）先改 Books，再重新导出同步。
- Stock 侧不保存工资、考勤等人事数据；那些留在 Books。

## 接口

```
POST /api/users/import
Authorization: Bearer <api key>   （需要 Write 权限）
```

请求体两种形式均可：

```json
{ "users": [ /* 导出行，见下 */ ] }
```

或直接传 JSON 数组本身。响应：

```json
{
  "created": 3,
  "skipped": 0,
  "skippedInactive": 1,
  "users": [ /* 导入后该租户的完整用户名单，格式同 GET /api/users */ ]
}
```

每次导入写一条审计记录（`user.import`，含三个计数），每个新建账号另有
常规的 `user.create` 审计。

## 导出 JSON 格式

由 Books 侧的人事—工资桥（hr-payroll）产出，每行一名员工：

```json
[
  { "name": "陈小妹", "role": "收银员", "stockRole": "cashier",
    "email": null, "phone": "416-555-0101", "active": true },
  { "name": "李大强", "role": "店长", "stockRole": "manager",
    "email": "manager@example.com", "phone": null, "active": true }
]
```

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `name` | 是 | 员工姓名；同租户内幂等键（见下）。为空的行跳过，计入 `skipped` |
| `role` | 否 | Books 侧岗位名称（中文原称）；`stockRole` 缺失时原样存入 Stock |
| `stockRole` | 否 | 已映射好的 Stock 角色，优先于 `role` |
| `email` | 否 | 登录账号邮箱，可为 `null` 或缺失 |
| `phone` | 否 | 导出携带，但 Stock `users` 表目前无电话字段，**不落库** |
| `active` | 否 | 缺失视为 `true`；`false` 表示已离职/停用 |

Stock 落库的角色取值顺序：`stockRole` → `role` → 默认 `member`。

## 岗位映射表

映射在**导出侧（Books）完成**，Stock 只存 `stockRole`，不在导入时再做映射：

| Books 岗位 | stockRole |
| --- | --- |
| 店长 | `manager` |
| 收银员 | `cashier` |
| 仓库管理员 | `warehouse` |
| 其他/未映射 | 导出侧不给 `stockRole`，Stock 存 `role` 原称，再缺失为 `member` |

## 幂等语义

- 幂等键 = **租户 + 姓名**。同名用户已存在 → 跳过（计 `skipped`），
  **不覆盖**其既有角色/邮箱；同一批次内重复出现同名行，第二行起同样跳过。
- `active: false` 的行 → 跳过并单独计 `skippedInactive`，不建账号。
  注意：已建账号的员工后来在 Books 离职，本导入**不会删除或停用** Stock
  账号（单向新建同步，不做删除传播）；需停用时在 Stock 侧另行处理。
- 因此同一份导出文件可安全重复导入：第二次导入 `created` 为 0，
  全部计入 `skipped` / `skippedInactive`。
