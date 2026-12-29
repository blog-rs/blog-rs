# 博客监控与生命周期告警

业务端口不提供 `/metrics`。默认配置不启动 Prometheus、Pushgateway、Alertmanager、Grafana，也不开启两个应用的指标监听。管理员页面不再读取告警。历史 EOL 记录保留在数据库中，兼容接口只允许读取和确认非 EOL 记录。

## 用 Compose 启用

先按[应用说明](../README.md)准备包含本次修改的镜像与 `.env`。在应用仓库根目录执行以下命令。首次使用时分别生成两个随机值，按站点保存在密钥管理器中。后续启动从同一来源导出，避免每次生成新值。

```sh
export BLOG_METRICS_TOKEN="$(openssl rand -hex 32)"
export BLOG_GRAFANA_ADMIN_PASSWORD="$(openssl rand -hex 24)"
docker compose -f compose.yaml -f compose.monitoring.yaml config --quiet
docker compose -f compose.yaml -f compose.monitoring.yaml up -d --no-build
```

- 用 `admin` 和第一次初始化时的 `BLOG_GRAFANA_ADMIN_PASSWORD` 登录 [Grafana](http://127.0.0.1:3000/)。数据卷创建后更换环境变量不会修改已有管理员密码。可用 `BLOG_GRAFANA_PORT` 更改回环端口。
- `BLOG_METRICS_TOKEN` 同时供后端、网关和 Prometheus 使用。通过环境导出后，Compose 将它挂载到 Prometheus 的 `/run/secrets/blog_metrics_token`。不要把真实值、完整的 `docker compose config` 输出或日志中的凭据提交到仓库。
- [监控叠加配置](../compose.monitoring.yaml)只新增 Grafana 的 IPv4 回环映射。Prometheus 9090、Pushgateway 9091、Alertmanager 9093、后端 9464 和网关 9465 都没有宿主机映射。采集、推送和展示分别使用内部网络。只有后端增加出站网络，以便查询 `endoflife.date`。该网络提供普通网络出口，严格限制目的域名时还要配置出口策略。
- [Grafana 配置](grafana/grafana.ini)关闭使用统计、更新检查、插件预安装、远程头像、新闻和外部快照，禁用匿名访问及自助注册。[数据源](grafana/provisioning/datasources/blog.yml)使用 UID `blog-prometheus`。[仪表盘](grafana/dashboards/blog.json)由文件管理，修改源文件后，文件预配的仪表盘会自动刷新。默认首页有独立缓存，更新首页需重启 Grafana。
- [Alertmanager 配置](alertmanager.yml)默认只接收、分组和保存当前告警，没有邮件或第三方消息接收端。通知链路的验收可在内网对接自己的 webhook。Prometheus 保留最近 15 天的数据，容量上限 2 GB，先达到的限制生效。
- 运行中的堆栈继续使用同一对 `-f` 参数。停用监控时先用这对参数执行 `stop`，然后按需单独启动基础 Compose。保留持久卷可以恢复历史数据。

## 接入已有 Prometheus

| 配置 | 默认值 | 配置要点 |
|---|---|---|
| `BLOG_METRICS_BIND` | 空 | 后端独立监听，例如 `127.0.0.1:9464`。端口必须非零且与业务端口不同 |
| `BLOG_GATEWAY_METRICS_BIND` | 空 | 网关独立监听，例如 `127.0.0.1:9465`，始终要求令牌 |
| `BLOG_METRICS_TOKEN` | 空 | 两端统一用 `Authorization: Bearer <token>`。后端也接受单独的 `X-Metrics-Token` |
| `BLOG_METRICS_ALLOW_UNAUTHENTICATED` | `false` | 只允许后端在回环地址匿名抓取。生产模式还需显式设为 true |
| `BLOG_EOL_PUSHGATEWAY_URL` | 空 | 可选 HTTP(S) 源地址，仅含协议、主机和可选端口。内部示例为 `http://pushgateway:9091` |
| `BLOG_EOL_PUSHGATEWAY_TOKEN` | 空 | 仅供支持 Bearer 的 HTTPS 入口使用，独立于抓取令牌。推送不跟随重定向 |
| `BLOG_MONITORING_SITE` | `blog` | 站点的唯一分组名，1 到 128 个字母、数字、下划线或连字符 |
| `BLOG_EOL_ALERT_DAYS_BEFORE` | `30` | 含到期当日，按 UTC 自然日计算 |
| `BLOG_EOL_RECHECK_INTERVAL_HOURS` | `1` | 正整数，程序启动后定期复查 |

按[抓取配置](prometheus.yml)替换目标地址、令牌文件与 Alertmanager 地址。抓取后端和网关时分别使用 `blog-backend` 和 `blog-gateway`，并带与推送一致的 `blog_site`。示例 Compose 固定为 `blog`，部署多站点请分别修改后端分组和抓取标签。Pushgateway 抓取任务必须设置 `honor_labels: true`，保留 `job="blog-eol"` 和站点名。共享 Prometheus 只加载一次[规则](blog.rules.yml)。

将内部服务部署在受限网络中。跨网络抓取应使用可信的 TLS 入口和凭据保护。Pushgateway 只允许授权应用写入。Prometheus、Alertmanager、Pushgateway 的内网示例不创建独立登录账号，避免将这些地址直接发布到公网。

## 从检查到恢复

1. 后端查询 PostgreSQL 与 Valkey 或 Redis 实际版本并检查生命周期。普通模式在启动后立即运行，严格模式先验证再决定能否启动。详细判定写结构化日志。
2. 每次完成一批检查就更新独立抓取端点，并向配置的 Pushgateway 执行 `PUT /metrics/job/blog-eol/blog_site/<site>`。只传生命周期结果。覆盖整组会清掉旧状态、失效的产品标签和已恢复的告警。
3. 严格检查失败时，最多花 4 秒尝试两次推送，然后按原策略以退出码 3 拒绝启动。运行中的服务在推送失败后每 60 秒重发最新快照，保留检查时间戳。推送故障不会替代依赖的安全判定。若进程已退出且推送也失败，依靠进程日志和独立的存活监控定位问题。
4. Prometheus 从直接抓取和推送中按站点选取最新的完整快照。超过两倍检查间隔加 5 分钟的快照失效，缺失持续 5 分钟触发检查告警。停用站点后，确认分组名再删除 Pushgateway 上该站点的精确分组，防止历史结果长期留存。
5. `blog_dependency_eol_timestamp_seconds` 表示到期日的 UTC 零点。记录规则 `blog_dependency_eol_days_remaining` 按日重算。没有明确日期时返回 `NaN`，以 `blog_dependency_eol_status` 的当前判定为准。只有 `ended`、`unknown` 或 `unavailable` 在适用严格策略时会拒绝启动。

## 值班时看什么

| 现象 | 规则与处理 |
|---|---|
| 即将到期、主流支持结束、已经过期 | 即将到期和主流支持结束为 warning，已过期或严格检查失败为 critical。先查看产品与剩余天数，再查结构化日志中的实际版本 |
| 快照缺失、来源不可用或推送失败 | 核对生命周期数据源出口、缓存、分组、`honor_labels` 和接收端。普通模式无法判定持续 5 分钟才告警 |
| 抓取或依赖失败 | 检查 `up`、令牌、网络和探测耗时。后端每 15 秒独立探测依赖，单项超时 2 秒。目标完全退出服务发现时还需由编排平台监控副本数 |
| 错误或耗时上升 | 5 分钟请求速率至少 0.1 次/秒时，5xx 比例超过 5% 或 P95 超过 1 秒并持续 5 分钟才告警。网关计入传输时间，后端统计到生成响应头 |
| PostgreSQL 繁忙 | 连接池持续 5 分钟占用超过 90% 时核对慢查询和长事务 |
| 认证和防护 | 分开统计登录、二次验证、刷新、权限和安全拒绝。5 分钟内某认证阶段失败 20 次并持续 2 分钟时告警，排除正常刷新失败 |
| 429 | 分开诊断访客和 CI。访客拒绝 30 次或 CI 拒绝 10 次，均按 5 分钟窗口持续 2 分钟触发。网关与后端分开统计。root 的原配额继续生效 |
| 任务或审计异常 | 审计写入失败立即告警。定时发布和清理幂等记录超过 150 秒没有成功，持续 1 分钟触发告警 |
| 监控本身异常 | 检查配置重载、规则执行、错过执行时间、丢失通知、Alertmanager 发现与发送失败。Prometheus 自身停止时需由外部存活探测发现 |

指标标签只使用路由模板、受控分类和状态码等有限集合。不会把文章 slug、账号、IP、请求参数、密码或令牌用作标签。请求、权限等事件类指标可能在首次事件之前没有样本。

## 发送到授权的内网接收端

把下面的接收端替换到 `alertmanager.yml` 的 `receivers`，保留路由使用的 `local` 名称。将完整 webhook 地址作为只读 Secret 挂载到指定路径，并确保接收端能从 Alertmanager 所在的内部网络访问。启用外部接收端前，按部署策略单独配置出口。

```yaml
receivers:
  - name: local
    webhook_configs:
      - url_file: /run/secrets/blog_alert_webhook
        send_resolved: true
```

## 验证

在本目录执行以下命令。检查完整抓取配置时，需先挂载 `/run/secrets/blog_metrics_token`。CI 使用与 Compose 相同的镜像在无网络环境执行检查。

```sh
promtool check config prometheus.yml
promtool check rules blog.rules.yml
promtool test rules tests/rules.test.yml
amtool check-config alertmanager.yml
```

参考 [Prometheus 推送适用场景](https://prometheus.io/docs/practices/pushing/)、[Pushgateway 分组替换](https://github.com/prometheus/pushgateway)、[Alertmanager 通知配置](https://prometheus.io/docs/alerting/latest/configuration/)和 [Grafana 服务配置](https://grafana.com/docs/grafana/latest/setup-grafana/configure-grafana/)。

### 重启和副本切换

Prometheus 的即时查询回看窗口为 90 秒，覆盖常规抓取 6 个周期和 Trivy 抓取 3 个周期，避免重启后长时间沿用已退役副本的最后一次采样。后台任务告警要求样本在最近 60 秒内采集、任务超过 150 秒未成功且持续 1 分钟。抓取目标失联由独立规则判断。调整抓取间隔时请同步评估这些窗口。
