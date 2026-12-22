//! 本应用的桌面内置 MCP（stdio）。
//!
//! - 只在 macOS / Windows 编译；Android 目标既不编译这个模块，也不链接 rmcp。
//! - `--mcp-stdio` 在创建窗口、启动事件循环、抢占 GUI 单例锁之前分流。
//! - stdout 只输出 MCP 协议；日志一律走 stderr。
//! - 九个工具直接调用 `state::App`，与 GUI / CLI 读同一份 `state.json`。

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::Tool;
use rmcp::schemars::JsonSchema;
use rmcp::{tool, tool_handler, tool_router, ServerHandler, ServiceExt};
use serde::Deserialize;

use crate::config::Config;
use crate::state::{App, AppError};

/// 普通启动不启动 MCP；只有客户端显式用这个参数拉起时才进入 MCP 模式。
pub fn requested() -> bool {
    std::env::args().skip(1).any(|a| a == "--mcp-stdio")
}

/// 仓库开发期由 Node 薄转发入口调用，用来导出唯一一份工具声明。
pub fn list_requested() -> bool {
    std::env::args().skip(1).any(|a| a == "--mcp-list")
}

fn tool_declaration(tools: &[Tool]) -> Vec<serde_json::Value> {
    tools
        .iter()
        .map(|tool| {
            serde_json::json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": tool.input_schema,
            })
        })
        .collect()
}

/// 声明形状与 kit/plugin.mjs 的 `--list` 一致：name / description / inputSchema。
pub fn print_declaration() -> i32 {
    let app = match App::open() {
        Ok(app) => Arc::new(app),
        Err(err) => {
            eprintln!("[mcp] {err}");
            return 1;
        }
    };
    let server = Server::new(app);
    match serde_json::to_string_pretty(&tool_declaration(&server.tool_router.list_all())) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(e) => {
            eprintln!("[mcp] 工具声明序列化失败：{e}");
            1
        }
    }
}

/// 跑 stdio 服务直到客户端关闭 stdin。返回进程退出码。
pub fn run() -> i32 {
    let app = match App::open() {
        Ok(app) => Arc::new(app),
        Err(err) => {
            eprintln!("[mcp] {err}");
            return 1;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("[mcp] 建 tokio runtime 失败：{e}");
            return 1;
        }
    };
    runtime.block_on(async move {
        let service = match Server::new(app).serve(rmcp::transport::stdio()).await {
            Ok(service) => service,
            Err(e) => {
                eprintln!("[mcp] 握手失败：{e}");
                return 1;
            }
        };
        match service.waiting().await {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("[mcp] 服务异常结束：{e}");
                1
            }
        }
    })
}

#[derive(Clone)]
pub struct Server {
    tool_router: ToolRouter<Self>,
    app: Arc<App>,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct EmptyArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct ConfigSetArgs {
    /// 专注时长（分钟，1–180）；省略表示不改
    pub work_minutes: Option<u32>,
    /// 短休时长（分钟，1–180）；省略表示不改
    pub short_break_minutes: Option<u32>,
    /// 长休时长（分钟，1–180）；省略表示不改
    pub long_break_minutes: Option<u32>,
    /// 每几轮进入长休（1–12）；省略表示不改
    pub rounds_per_long_break: Option<u32>,
    /// 完成后是否提醒（macOS 为系统通知，Windows 为应用内提示窗）；省略表示不改
    pub notify: Option<bool>,
}

#[tool_router]
impl Server {
    pub fn new(app: Arc<App>) -> Self {
        Self {
            tool_router: Self::tool_router(),
            app,
        }
    }

    fn status_value(&self, state: &crate::core::State) -> Result<String, String> {
        serde_json::to_string_pretty(&self.app.status_json(state))
            .map_err(|e| format!("序列化状态失败：{e}"))
    }

    fn after_action(&self, state: crate::core::State) -> Result<String, String> {
        self.status_value(&state)
    }

    #[tool(
        name = "soultomato_status",
        description = "读取番茄钟当前状态：阶段、剩余秒数、今日完成数、配置与 GUI 是否运行。只读。"
    )]
    async fn status(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        let state = self.app.snapshot(true).map_err(app_err)?;
        self.status_value(&state)
    }

    #[tool(
        name = "soultomato_start",
        description = "开始一轮专注；暂停中则继续。返回最新状态。"
    )]
    async fn start(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        let state = self.app.start().map_err(app_err)?;
        self.after_action(state)
    }

    #[tool(
        name = "soultomato_pause",
        description = "暂停当前计时并冻结剩余时间；返回最新状态。"
    )]
    async fn pause(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        let state = self.app.pause().map_err(app_err)?;
        self.after_action(state)
    }

    #[tool(
        name = "soultomato_resume",
        description = "从暂停处继续；返回最新状态。"
    )]
    async fn resume(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        let state = self.app.resume().map_err(app_err)?;
        self.after_action(state)
    }

    #[tool(
        name = "soultomato_skip",
        description = "跳过当前阶段：专注跳短休、休息跳回专注；不计入今日完成数。"
    )]
    async fn skip(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        let state = self.app.skip().map_err(app_err)?;
        self.after_action(state)
    }

    #[tool(
        name = "soultomato_reset",
        description = "重置回专注阶段的空闲状态；保留今日完成数。"
    )]
    async fn reset(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        let state = self.app.reset().map_err(app_err)?;
        self.after_action(state)
    }

    #[tool(
        name = "soultomato_config_get",
        description = "读取时长与通知配置；只读。"
    )]
    async fn config_get(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        let _ = self.app.snapshot(true).map_err(app_err)?;
        let (config, warning) = self.app.config();
        if let Some(warning) = warning {
            eprintln!("[mcp] {warning}");
        }
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "config": config,
        }))
        .map_err(|e| e.to_string())
    }

    #[tool(
        name = "soultomato_config_set",
        description = "修改时长/轮数/通知开关；只影响下一段，不热改正在跑的段。返回最新配置。"
    )]
    async fn config_set(
        &self,
        Parameters(args): Parameters<ConfigSetArgs>,
    ) -> Result<String, String> {
        let _ = self.app.snapshot(true).map_err(app_err)?;
        let (mut config, warning) = self.app.config();
        if let Some(warning) = warning {
            eprintln!("[mcp] {warning}");
        }
        apply_overrides(&mut config, args);
        let saved = self.app.save_config(config).map_err(app_err)?;
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "config": saved,
        }))
        .map_err(|e| e.to_string())
    }

    #[tool(
        name = "soultomato_open",
        description = "打开 SoulTomato 应用（macOS 菜单栏 / Windows 托盘；已在运行时唤起设置窗）。"
    )]
    async fn open(&self, Parameters(_): Parameters<EmptyArgs>) -> Result<String, String> {
        self.app.open_app().map_err(app_err)?;
        serde_json::to_string_pretty(&serde_json::json!({
            "version": 1,
            "opened": true,
        }))
        .map_err(|e| e.to_string())
    }
}

fn apply_overrides(config: &mut Config, args: ConfigSetArgs) {
    if let Some(value) = args.work_minutes {
        config.work_minutes = value;
    }
    if let Some(value) = args.short_break_minutes {
        config.short_break_minutes = value;
    }
    if let Some(value) = args.long_break_minutes {
        config.long_break_minutes = value;
    }
    if let Some(value) = args.rounds_per_long_break {
        config.rounds_per_long_break = value;
    }
    if let Some(value) = args.notify {
        config.notify = value;
    }
}

fn app_err(err: AppError) -> String {
    err.message()
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for Server {}
