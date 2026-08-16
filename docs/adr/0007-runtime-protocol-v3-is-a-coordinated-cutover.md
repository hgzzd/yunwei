# 运行时协议 v3 采用同步破坏性切换

Pointer Session、独立 `InPlaceActionDirective`、气泡 prepare/show/presented 确认和运动计划相对时间会改变既有载荷语义，因此运行时协议从 v2 同步切换到 v3，Rust 生产者、TypeScript 消费者与共享 JSON 夹具必须在同一变更中升级。生产运行时不保留 v2 行为或位置回退权威路径；旧版本、未知枚举、非法字段组合和旧序号均安全忽略，并通过严格的完整 v3 快照恢复。所有跨进程截止时间使用 Rust 权威相对时长或剩余时长，不直接比较 Rust、浏览器和系统墙上时钟；原生窗口效果结果保留为 Rust 内部事件。
