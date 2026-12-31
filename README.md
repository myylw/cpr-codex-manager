# Codex 账号管家

为 [Codex Proxy RS](https://github.com/zyycn/codex-proxy-rs) 的 OpenAI OAuth 账号安排轮休，并独立记录每个账号的模型巡检结果。

插件 ID 为 `myylw.codex-manager`。首版使用 CPR 3.70.0 的公开 SDK 和官方打包器，协议为 RPC 9。作者清单声明兼容范围为 `>=3.70.0, <4.0.0`，安装还需满足宿主的协议检查。

## 安装和试用

1. 根据 **运行 CPR 的服务器或容器** 选择包。Linux 常见的 Intel 或 AMD 服务器使用 `x86_64-unknown-linux-gnu`，ARM64 服务器使用 `aarch64-unknown-linux-gnu`，Apple Silicon 原生运行使用 `aarch64-apple-darwin`。Linux 包面向 glibc，Alpine 的 musl 环境需要另行适配。
2. 在 [插件管理](https://github.com/zyycn/codex-proxy-rs/blob/v3.70.0/docs/plugins.md#安装) 中选择上传包，上传平台对应的 `.tar.gz`。核对 SHA-256 和发布者。CPR 的 trustedProcess 插件具有完整信任，只安装可信来源的包。
3. 打开「Codex 账号管家」。**默认关闭轮休和自动巡检**。先选择账号范围和轮休策略，查看未来 24 小时。可以模拟新增账号或临时移出一个账号，退出模拟才能保存。预览不发起模型调用。
4. 确认计划后开启轮休并保存。需要巡检时，单独设置执行 Key、上游模型 ID 和检测方法。手动检测需先保存设置，页面会在发送前显示请求数。自动巡检开启并保存后，符合条件的账号可能在下一轮维护就产生用量。

## 轮休

| 策略 | 每号每天休息目标 | 3 个账号时同时值班 |
| --- | --- | --- |
| 多号优先 | 4 小时 | 2～3 个 |
| 平衡（推荐） | 8 小时 | 2 个 |
| 休息优先 | 12 小时 | 1～2 个 |

每号休息可调至 0～16 小时。「至少值班」可自动计算或手动指定。举例来说，3 个账号全天保留 2 个值班，每号最多只能休息 8 小时。选择 12 小时目标后，若扩展到 4 个账号，稳定周期可以恢复到每号 12 小时。

- 排班按连续 24 小时滚动，界面按浏览器本地时间显示。名单稳定时，休息窗口按账号顺序均匀错开。自动最低值班人数为 `max(1, floor(N × (24 − H) / 24))`。按分钟计算每号可排上限 `floor(1440 × max(0, N − K) / N)`。单账号保留值班，空名单不限制请求。
- 全部账号和分组模式在宿主维护时更新成员。固定名单按 ID 匹配，空选择不扩大范围。目录读取不完整时保留原快照。账号变化时优先保留进行中的休息和原有等待顺序，变更当天累计时长可能与稳定值不同。每轮维护完成后宿主通常再等 30 秒。页面没有草稿时每分钟刷新。
- 休息仅限制新会话。已绑定、固定和严格跟随的账号仍可续接。插件只使用本次宿主提供的候选，保留范围外账号。若当班候选都不可立即使用，优先保留一个最早结束休息的可用候选补位。最终选号、并发和额度由宿主执行。读取计划超时或失败时委托原生调度。
- 轮休不修改账号开关、权重和原生班次。原生排班也会限制候选，建议避免同一批账号叠加两套排班。5 小时与周额度上限在账号的 **额度面板 → 额度桶设置 → 调度上限** 配置，见[宿主额度桶说明](https://github.com/zyycn/codex-proxy-rs/blob/v3.70.0/docs/api.md#额度桶与预热)。

## 模型巡检

- 自动巡检每次从已选方法中轮流取一道题，支持数字题（糖果）、叮咚鸡、递推取余、排列计数、因数个数及集合容斥。数字题要求仅输出整数，叮咚鸡按是否包含“大狗叫”判定。结果用于观察变化，不代表对模型身份或能力的确证。
- 完整数字指纹仅手动运行，一次最多 3 个独立请求。使用固定挑战库和本地评分数据。参考库未覆盖、样本不足或首位概率小于 80% 时，标作证据不足。该库合并 gpt-6-astra 与 gpt-6.1-sol。
- 每号跨模型和题型共享滚动 60 分钟冷却。自动间隔可调 1～168 小时，每轮维护最多错峰发起 3 个账号的检测。长任务和大名单会拉长实际间隔。休息时跳过，不补跑、不重试。巡检结果不会改变账号启停、权重或轮休。
- 使用宿主的 Key ID、权限预检和指定账号流式调用。手动和自动巡检认领前核对宿主状态，跳过停用、原生休班、班次达限、额度暂停、耗尽、限流或异常的账号。CPR 的列表状态也会把单模型限流汇总为限流，此时巡检保守跳过该账号。宿主负责模型、预算及并发准入。巡检沿用指定账号的出站代理，代理被禁用时 CPR 使用部署默认出口。每道题生成新会话与缓存键，`store:false`，不带上题内容或业务对话。超时、取消和不完整的回答会结束该次检测。
- 插件把配置、排班及账号检测摘要写入宿主私有状态，按版本认领和更新。「巡检记录」默认显示 24H，也可以切换到 2d、7d、14d、30d，每格分别为 1、2、6、12、24 小时。格子优先展示请求失败、偏差、证据不足，点开后可选该时段每次检测。按滚动 30 天过滤，写入时裁剪，宿主维护时每轮最多复查 24 个存量账号，即使两项功能都关闭也会清理。账号从完整 OAuth 目录消失后，在下次成功维护时删除历史并移出固定名单。停用或移出所选范围时仍保留 30 天内的记录。无完整回答、密钥、原始数字序列或推理内容入库。宿主自身的日志和计费政策独立适用。
- 首版支持目录中至多 500 个 OpenAI OAuth 账号，分组选项显示组名和已启用账号数，名称不可用时显示分组 ID。历史每页 10 个账号。估算请求数按授权名单、计划值班时长和间隔折算，实际消耗以宿主为准。

0.1.3 首次从旧版升级时，CPR 会将版本 1 的私有状态迁移到版本 2，压缩存量记录。老版本无法读取新格式。升级前如有回退需求，请先备份宿主数据。

## 开发和打包

使用 Rust 1.99.1、Node.js 24 或更高、pnpm、Python 3.11 或更高。前端使用 Vue 3、TypeScript、@codex-proxy/ui 及宿主管理桥 v2，不能直接双击打开构建后的 HTML。

```bash
pnpm --dir frontend install --frozen-lockfile
pnpm --dir frontend lint
pnpm --dir frontend build
cargo fmt --manifest-path backend/Cargo.toml --check
cargo clippy --manifest-path backend/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path backend/Cargo.toml --locked
```

在目标平台运行下列命令。脚本默认使用当前平台，可显式传入已配置交叉编译工具链的目标 triple。

```bash
rev=$(python3 scripts/verify-package.py --sdk-rev)
cargo install --locked --git https://github.com/zyycn/codex-proxy-rs.git --rev "$rev" codex-proxy-plugin-cli
bash scripts/package
```

根目录 `plugin.json` 是作者清单，平台信息、协议版本和文件摘要由 [cpr-plugin package](https://github.com/zyycn/codex-proxy-rs/tree/v3.70.0/backend/apps/plugin-cli) 生成。安装包及校验文件输出到 `dist/`。GitHub Actions 按三个原生平台构建，推送与清单版本相符的 `v*` 标签后创建草稿 Release，需要审核并发布才能从 GitHub 安装。

核心代码见 [排班计算](backend/src/policy.rs)、[巡检认领](backend/src/inspection.rs)、[模型调用](backend/src/model.rs)、[管理接口](backend/src/management.rs) 与 [模拟宿主测试](backend/tests/manager.rs)。指纹库、会话及第三方许可见 [NOTICE](legal/NOTICE.md)。项目自有代码采用 [MIT](LICENSE) 许可。
