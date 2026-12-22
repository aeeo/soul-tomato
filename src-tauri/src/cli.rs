//! CLI：与 GUI / MCP 共用 `state::App`；stdout 只输出 JSON 或一行人话，日志走 stderr。
//!
//! 退出码：0 成功；2 参数/配置非法；3 状态不可读/版本不支持；4 锁超时。

use crate::config::Config;
use crate::core;
use crate::state::{App, AppError};

pub fn requested() -> bool {
    let Some(command) = std::env::args().nth(1) else {
        return false;
    };
    // 没有参数才是 GUI。任何非 `-` 开头的第一个参数都按 CLI 处理，
    // 这样未知子命令会得到退出码 2，而不是误启动一个 GUI App。
    matches!(command.as_str(), "--help" | "-h" | "--version") || !command.starts_with('-')
}

pub fn run() -> i32 {
    match run_inner() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("[soul-tomato] {err}");
            err.code()
        }
    }
}

fn run_inner() -> Result<i32, AppError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let json = args.iter().any(|arg| arg == "--json");
    match args.first().map(String::as_str) {
        Some("--help") | Some("-h") => {
            println!("{HELP}");
            Ok(0)
        }
        Some("--version") => {
            println!("soul-tomato {}", env!("CARGO_PKG_VERSION"));
            Ok(0)
        }
        Some("status") => {
            let app = App::open()?;
            let state = app.snapshot(true)?;
            print_status(&app, &state, json)
        }
        Some("start") => {
            let app = App::open()?;
            let state = app.start()?;
            print_status(&app, &state, json)
        }
        Some("pause") => {
            let app = App::open()?;
            let state = app.pause()?;
            print_status(&app, &state, json)
        }
        Some("resume") => {
            let app = App::open()?;
            let state = app.resume()?;
            print_status(&app, &state, json)
        }
        Some("skip") => {
            let app = App::open()?;
            let state = app.skip()?;
            print_status(&app, &state, json)
        }
        Some("reset") => {
            let app = App::open()?;
            let state = app.reset()?;
            print_status(&app, &state, json)
        }
        Some("config") => run_config(&args, json),
        Some("open") => {
            let app = App::open()?;
            app.open_app()?;
            if json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&serde_json::json!({
                        "version": 1,
                        "opened": true,
                    }))
                    .unwrap()
                );
            } else {
                println!("已打开 SoulTomato");
            }
            Ok(0)
        }
        Some(other) => Err(AppError::Config(format!(
            "未知子命令 {other}；可用：status / start / pause / resume / skip / reset / config / open"
        ))),
        None => {
            println!("{HELP}");
            Ok(0)
        }
    }
}

fn run_config(args: &[String], json: bool) -> Result<i32, AppError> {
    let app = App::open()?;
    // 配置读写也先幂等结算，保证「到点后的任意命令」都不会卡在 running 00:00。
    let _ = app.snapshot(true)?;
    match args.get(1).map(String::as_str) {
        Some("get") => {
            let (config, warning) = app.config();
            if let Some(warning) = warning {
                eprintln!("[soul-tomato] {warning}");
            }
            print_config(&config, json)
        }
        Some("set") => {
            let (mut config, warning) = app.config();
            if let Some(warning) = warning {
                eprintln!("[soul-tomato] {warning}");
            }
            let mut index = 2;
            while index < args.len() {
                let flag = &args[index];
                if flag == "--json" {
                    index += 1;
                    continue;
                }
                let Some(value) = args.get(index + 1) else {
                    return Err(AppError::Config(format!("{flag} 缺少取值")));
                };
                match flag.as_str() {
                    "--work" => config.work_minutes = parse_minutes(flag, value)?,
                    "--short" => config.short_break_minutes = parse_minutes(flag, value)?,
                    "--long" => config.long_break_minutes = parse_minutes(flag, value)?,
                    "--rounds" => {
                        config.rounds_per_long_break = value
                            .parse()
                            .map_err(|_| AppError::Config(format!("--rounds 需要整数：{value}")))?
                    }
                    "--notify" => {
                        config.notify = match value.as_str() {
                            "on" | "true" | "1" => true,
                            "off" | "false" | "0" => false,
                            _ => {
                                return Err(AppError::Config(format!(
                                    "--notify 只接受 on / off：{value}"
                                )))
                            }
                        }
                    }
                    other => {
                        return Err(AppError::Config(format!(
                        "未知参数 {other}；可用：--work / --short / --long / --rounds / --notify"
                    )))
                    }
                }
                index += 2;
            }
            config.validate().map_err(AppError::Config)?;
            let saved = app.save_config(config)?;
            print_config(&saved, json)
        }
        Some(other) => Err(AppError::Config(format!(
            "config 只支持 get / set：{other}"
        ))),
        None => Err(AppError::Config("config 需要 get 或 set".into())),
    }
}

fn parse_minutes(flag: &str, value: &str) -> Result<u32, AppError> {
    value
        .parse()
        .map_err(|_| AppError::Config(format!("{flag} 需要整数分钟：{value}")))
}

fn print_status(app: &App, state: &core::State, json: bool) -> Result<i32, AppError> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&app.status_json(state)).unwrap()
        );
    } else {
        let (config, _) = app.config();
        println!("{}", core::human_line(state, &config, app.clock()));
    }
    Ok(0)
}

fn print_config(config: &Config, json: bool) -> Result<i32, AppError> {
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&serde_json::json!({
                "version": 1,
                "config": config,
            }))
            .unwrap()
        );
    } else {
        println!(
            "work {} · short {} · long {} · rounds {} · notify {}",
            config.work_minutes,
            config.short_break_minutes,
            config.long_break_minutes,
            config.rounds_per_long_break,
            if config.notify { "on" } else { "off" }
        );
    }
    Ok(0)
}

pub const HELP: &str = "\
soul-tomato — 菜单栏 / 托盘番茄钟

用法：
  soul-tomato status [--json]
  soul-tomato start | pause | resume | skip | reset [--json]
  soul-tomato config get [--json]
  soul-tomato config set [--work 25] [--short 5] [--long 15] [--rounds 4] [--notify on|off] [--json]
  soul-tomato open
  soul-tomato --mcp-list | --mcp-stdio

不带参数启动会打开菜单栏（macOS）或托盘（Windows）界面。";
