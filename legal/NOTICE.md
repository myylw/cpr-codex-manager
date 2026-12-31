# 第三方来源

Codex 账号管家，Copyright (c) 2026 myylw。项目新增代码按 MIT 分发，见 LICENSE.txt。以下第三方文件保留各自的许可。

- EvanZ-2001/cprs-plugin-codex-fingerprint v0.7.0（663e02b3c5490a88093e36732e3162ff154bdce7），MIT，见 fingerprint-MIT.txt。沿用 backend/src/detector、backend/data、指纹金样及对应测试，改编会话模板、模型流处理、用量统计、Key 查询、测试会话与打包校验。本项目自行实现排班、检测认领、页面及持久化，不包含上游的重试和通知系统。上游仓库 https://github.com/EvanZ-2001/cprs-plugin-codex-fingerprint/tree/v0.7.0
- haowang02/cpa-plugin-codex-candy-eval（179d6dae48a0f0a735637ea2f373345b91caaca8），指纹规则、上下文以及早期样例。见 cpa-plugin-MIT.txt。
- Ikaleio/dubias（faad7e4c3a79715b81864e075ca0a0aa17c3681a）与历史版本的 dubias、lm-detector，评分与重排、挑战库、90 模型参考数据、序列判定及测试样例。见 lm-detector-MIT.txt。参考数据的固定摘要见 backend/data/provenance.json，历史标识来源和评估数据版本见上游 https://github.com/EvanZ-2001/cprs-plugin-codex-fingerprint/blob/v0.7.0/NOTICE.md
- zyycn/codex-proxy-rs v3.70.0（e110812fe1b6726459ce709ec11e7cb4f59c9643）的 Rust 公开 SDK、CLI 和 plugins/examples/workbench 的构建配置，zyycn/codex-proxy-ui v0.8.0 的 Vue 组件、样式，以及通过上游参考插件适配的 RPC 会话测试辅助。构建配置和测试辅助已改动。使用 Apache-2.0 许可，见 codex-proxy-plugins-Apache-2.0.txt。
- 轻量问题沿用项目所有者提供的 sub2api-account-manager 数字题与叮咚鸡规则。排班实现参考 monkeylxb/rs-account-scheduler 的按版本更新思路。

模型结果由宿主请求，数字指纹的评分在本地操作。项目没有将任一检测结论用作身份认证。
