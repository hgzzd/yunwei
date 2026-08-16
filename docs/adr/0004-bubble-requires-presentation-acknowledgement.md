# 气泡呈现需要就绪确认

独立 `bubble` 窗口采用 prepare/show/commit/presented/accepted 两端确认：窗口 ready 后先在隐藏状态准备内容，Rust 收到 prepared 后在锁外定位并确认原生 `show()` 成功，再授权 commit；TypeScript 仅在 commit 后的可见首帧回报严格匹配 ID、序号与 epoch 的 `BubblePresented`，Rust 接受后才开始可见时长并提交人格冷却与去重历史。任一步失败或超时都隐藏窗口、释放占用且不算说过；教程与人格共用呈现状态机但标明不同来源，教程永不写入人格冷却。恢复只处理仍有效的当前交付状态，不回放历史。
